use crate::Session;
use materialcraft_core::{GraphInstance, Package};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub(crate) fn references(package: &Package) -> impl Iterator<Item = &str> {
    package
        .graphs
        .iter()
        .flat_map(|graph| graph.instances())
        .map(|instance| instance.package.as_str())
        .chain(package.metadata_dependencies())
        .filter(|path| !path.is_empty())
}

pub(crate) fn reachable<'a>(package: &'a Package, sources: &'a BTreeMap<String, Arc<Package>>) -> impl Iterator<Item = &'a str> {
    let mut pending: Vec<_> = references(package).collect();
    let mut visited = BTreeSet::new();
    std::iter::from_fn(move || {
        while let Some(file) = pending.pop() {
            if !visited.insert(file) {
                continue;
            }

            if let Some(source) = sources.get(file) {
                pending.extend(references(source));
            }
            return Some(file);
        }

        None
    })
}

fn reaches(package: &Package, changed: &BTreeSet<String>, sources: &BTreeMap<String, Arc<Package>>) -> bool {
    !changed.is_empty() && reachable(package, sources).any(|file| changed.contains(file))
}

/// The declared interface is shared by every instance of the same source during a refresh.
struct Interface {
    inputs: Vec<materialcraft_core::GraphPort>,
    outputs: Vec<materialcraft_core::GraphPort>,
    input_names: BTreeSet<String>,
    output_names: BTreeSet<String>,
    defaults: BTreeMap<String, materialcraft_core::Value>,
    label: String,
}

impl Interface {
    fn new(graph: &materialcraft_core::Graph) -> Self {
        let (inputs, outputs) = materialcraft_nodes::graph_interface::graph_ports(graph);
        Self {
            input_names: inputs.iter().map(|p| p.identifier.clone()).collect(),
            output_names: outputs.iter().map(|p| p.identifier.clone()).collect(),
            inputs,
            outputs,
            defaults: graph.exposed.iter().map(|p| (p.id.clone(), graph.input_value(&p.id).unwrap_or(&p.default).clone())).collect(),
            label: graph.display_name().into(),
        }
    }
}

fn keep_connected_ports(
    declared: &[materialcraft_core::GraphPort],
    names: &BTreeSet<String>,
    previous: &[materialcraft_core::GraphPort],
    connected: impl Fn(&str) -> bool,
) -> Vec<materialcraft_core::GraphPort> {
    let mut ports = declared.to_vec();
    let mut added = BTreeSet::new();
    ports.extend(previous.iter().filter(|p| !names.contains(&p.identifier) && connected(&p.identifier) && added.insert(&p.identifier)).cloned());
    ports
}

pub(crate) fn interfaces(package: &mut Package, sources: &BTreeMap<String, Arc<Package>>) -> bool {
    let mut declared = BTreeMap::new();
    let mut updates = Vec::new();
    for (graph_index, owner) in package.graphs.iter().enumerate() {
        // Most instances only use current ports. Index wires on demand for removed sockets.
        let incoming = std::cell::OnceCell::<BTreeSet<_>>::new();
        let outgoing = std::cell::OnceCell::<BTreeSet<_>>::new();
        for (node_index, node) in owner.nodes.iter().enumerate() {
            let (file, name) = match &node.instance {
                Some(instance) => (instance.package.as_str(), instance.graph.as_str()),
                None if node.def == "graph_instance"
                    && let Some(materialcraft_core::Value::Text(name)) = node.params.get("graph") =>
                {
                    ("", name.as_str())
                }
                None => continue,
            };
            let interface = match declared.entry((file, name)) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let source = if file.is_empty() { Some(&*package) } else { sources.get(file).map(AsRef::as_ref) };
                    let Some((_, graph)) = source.and_then(|p| p.graph_by_name(name)).filter(|(_, g)| g.function.is_none()) else { continue };
                    entry.insert(Interface::new(graph))
                }
            };
            if node.instance.as_ref().is_some_and(|i| {
                i.inputs == interface.inputs && i.outputs == interface.outputs && i.label == interface.label && i.defaults == interface.defaults
            }) {
                continue;
            }
            let old = node.instance.as_ref();
            let inputs = keep_connected_ports(&interface.inputs, &interface.input_names, old.map_or(&[], |i| i.inputs.as_slice()), |port| {
                incoming.get_or_init(|| owner.connections.iter().map(|wire| (wire.to, wire.to_port.as_str())).collect()).contains(&(node.id, port))
            });
            let outputs = keep_connected_ports(&interface.outputs, &interface.output_names, old.map_or(&[], |i| i.outputs.as_slice()), |port| {
                outgoing.get_or_init(|| owner.connections.iter().map(|wire| (wire.from, wire.from_port.as_str())).collect()).contains(&(node.id, port))
            });
            let instance = GraphInstance {
                package: file.into(),
                graph: name.into(),
                label: interface.label.clone(),
                defaults: interface.defaults.clone(),
                inputs,
                outputs,
            };
            if old != Some(&instance) {
                updates.push((graph_index, node_index, instance));
            }
        }
    }
    let mut changed = !updates.is_empty();
    for (graph, node, instance) in updates {
        if let Some(node) = package.graphs.get_mut(graph).and_then(|graph| graph.nodes.get_mut(node)) {
            node.instance = Some(instance);
        }
    }

    if !package.graphs.iter().flat_map(|g| g.functions()).any(|f| f.nodes.iter().any(|n| n.instance.is_some())) {
        return changed;
    }
    let local = package.clone();
    let mut resolver = materialcraft_nodes::function::InstanceResolver::new(&local, sources);
    for function in package
        .graphs
        .iter_mut()
        .filter(|graph| graph.functions().any(|f| f.nodes.iter().any(|n| n.instance.is_some())))
        .flat_map(|graph| graph.functions_mut())
    {
        if function.nodes.iter().any(|node| node.instance.is_some()) {
            let previous = function.clone();
            resolver.resolve(function);
            changed |= *function != previous;
        }
    }

    changed
}

impl Session {
    /// Refresh source snapshots and invalidate open dependents without merging their undo histories
    pub(crate) fn refresh_links(&mut self) {
        self.refresh_links_from(BTreeSet::new());
    }

    /// Refresh linked interfaces and retain ownership of installed library snapshots.
    pub(crate) fn refresh_links_from(&mut self, mut changed: BTreeSet<String>) {
        // Replaced snapshots belong to the caller, even when their library alias is unchanged
        self.library_sources.retain(|path, owned| self.linked_sources.get(path).is_some_and(|source| Arc::ptr_eq(source, owned)));
        let open_paths: BTreeSet<_> = self.open_packages().into_iter().filter_map(|(_, _, path, _)| path.map(str::to_string)).collect();
        self.library_sources.retain(|path, _| !open_paths.contains(path));

        let mut sources = self.linked_sources.clone();

        let open_graphs: usize = self.open_packages().iter().map(|(_, package, _, _)| package.graphs.len()).sum();
        let mut passes = 0usize;
        loop {
            for (_, package, path, _) in self.open_packages() {
                let Some(path) = path else { continue };
                let same = sources.get(path).is_some_and(|source| {
                    source.graphs == package.graphs
                        && source.resources == package.resources
                        && source.name == package.name
                        && source.description == package.description
                        && source.metadata == package.metadata
                        && source.folder_descriptions == package.folder_descriptions
                });
                if !same {
                    let mut source = package.clone();
                    source.dependencies.clear();
                    sources.insert(path.to_string(), Arc::new(source));
                    changed.insert(path.to_string());
                }
            }

            let previous_sources = sources.clone();

            // Only sources reachable from open work need interface refreshes
            // Cloning every installed graph retains unused compiled functions
            let mut active = open_paths.clone();
            let mut pending: Vec<_> = self.open_packages().into_iter().flat_map(|(_, package, _, _)| references(package).map(str::to_owned)).collect();
            while let Some(path) = pending.pop() {
                if active.insert(path.clone())
                    && let Some(source) = previous_sources.get(&path)
                {
                    pending.extend(references(source).map(str::to_owned));
                }
            }

            let mut updated = false;
            for (path, source) in &previous_sources {
                if !active.contains(path) {
                    continue;
                }

                let mut package = source.as_ref().clone();
                if interfaces(&mut package, &previous_sources) {
                    sources.insert(path.clone(), Arc::new(package));
                    updated = true;
                }
            }

            updated |= interfaces(&mut self.pkg, &sources);
            for document in self.documents.values_mut() {
                updated |= interfaces(&mut document.pkg, &sources);
            }

            passes += 1;

            // Bound cyclic propagation to one pass per reachable definition
            let definitions = active.iter().filter_map(|path| previous_sources.get(path)).fold(open_graphs, |count, p| count.saturating_add(p.graphs.len()));
            if !updated || passes > definitions {
                break;
            }
        }

        if reaches(&self.pkg, &changed, &sources) {
            self.modified = true;
            self.account_revision = self.account_revision.wrapping_add(1);
            self.dirty = true;
            self.cook_epoch = self.cook_epoch.wrapping_add(1);
        }

        self.pkg.dependencies = sources.clone();
        for document in self.documents.values_mut() {
            if reaches(&document.pkg, &changed, &sources) {
                document.modified = true;
            }
            document.pkg.dependencies = sources.clone();
        }

        // Interface refreshes replace Arcs without changing who owns the source
        for (path, owned) in &mut self.library_sources {
            if let Some(source) = sources.get(path) {
                *owned = source.clone();
            }
        }

        self.linked_sources = sources;
    }
}

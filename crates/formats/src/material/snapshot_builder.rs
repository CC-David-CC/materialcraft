//! Copy reachable SBS definitions with local, collision-free identities.
use std::collections::{BTreeMap, BTreeSet};

use materialcraft_core::{Graph, GraphIndex, Package, Value, metadata_resource_path};

use crate::{FormatError, Result};

fn bad(message: impl Into<String>) -> FormatError {
    FormatError::BadPackage(message.into())
}

/// The location of the entry in the source project is independent of its location in the publication.
pub fn snapshot(package: &Package, entry: usize) -> Result<Package> {
    snapshot_with_registry(package, entry, &package.dependencies)
}

/// Copy the entry's reachable assets using the caller's resolved package registry.
pub fn snapshot_with_registry(package: &Package, entry: usize, registry: &BTreeMap<String, std::sync::Arc<Package>>) -> Result<Package> {
    let graph = package.graph(entry).map_err(|e| bad(e.to_string()))?;
    if graph.function.is_some() {
        return Err(bad(format!("select a material graph with connected outputs: `{}`", graph.sbs_path())));
    }
    if graph.exclude_from_publication {
        return Err(bad(format!("material publication is disabled for graph `{}`", graph.sbs_path())));
    }

    copy_source(package, entry, registry, false)
}

/// A template is editable source. Copy every node (including unconnected work)
/// and allow a function or an unpublished helper as the root.
pub fn template_source(package: &Package, entry: usize) -> Result<Package> {
    copy_source(package, entry, &package.dependencies, true)
}

fn copy_source(package: &Package, entry: usize, registry: &BTreeMap<String, std::sync::Arc<Package>>, editing: bool) -> Result<Package> {
    let graph = package.graph(entry).map_err(|e| bad(e.to_string()))?;
    let mut result = Package::new(&graph.name);
    result.format_version.clone_from(&package.format_version);
    let mut builder = SnapshotBuilder { root: package, registry, result, paths: BTreeMap::new(), resources: BTreeMap::new(), editing };
    builder.copy_graphs(entry)?;
    Ok(builder.result)
}

type GraphKey = (String, usize);

struct SnapshotBuilder<'a> {
    editing: bool,
    root: &'a Package,
    registry: &'a BTreeMap<String, std::sync::Arc<Package>>,
    result: Package,
    paths: BTreeMap<GraphKey, String>,
    resources: BTreeMap<(String, String), String>,
}

impl<'a> SnapshotBuilder<'a> {
    fn package(&self, owner: &str) -> Result<&'a Package> {
        if owner.is_empty() {
            return Ok(self.root);
        }

        self.registry.get(owner).map(AsRef::as_ref).ok_or_else(|| bad(format!("missing source package `{owner}`")))
    }

    fn reference(&self, owner: &str, name: &str) -> Result<GraphKey> {
        let (index, _) = self.package(owner)?.graph_by_name(name).ok_or_else(|| bad(format!("missing or ambiguous graph `{name}` in `{owner}`")))?;
        Ok((owner.to_string(), index))
    }

    fn copy_graphs(&mut self, entry: usize) -> Result<()> {
        // Finish each child before localizing its parent's references. Shared definitions are copied once.
        let mut pending = vec![((String::new(), entry), None)];
        let mut active = BTreeSet::new();
        while let Some((key, finishing)) = pending.pop() {
            let (owner, index) = &key;
            if let Some(graph) = finishing {
                self.localize(owner, graph)?;
                active.remove(&key);
                continue;
            }
            if active.contains(&key) {
                let source = self.package(owner)?.graph(*index).map_err(|e| bad(e.to_string()))?;
                return Err(bad(format!("cyclic graph reference at `{}`", source.sbs_path())));
            }
            if self.paths.contains_key(&key) {
                continue;
            }
            let source = self.package(owner)?.graph(*index).map_err(|e| bad(e.to_string()))?;
            let graph = self.reachable(source, self.paths.len())?;
            let mut children = Vec::new();
            for instance in graph.instances() {
                let owner = if instance.package.is_empty() { owner } else { &instance.package };
                children.push(self.reference(owner, &instance.graph)?);
            }
            for node in &graph.nodes {
                if node.def == "graph_instance"
                    && node.instance.is_none()
                    && let Some(Value::Text(target)) = node.params.get("graph")
                {
                    children.push(self.reference(owner, target)?);
                }
            }
            self.paths.insert(key.clone(), graph.sbs_path());
            active.insert(key.clone());
            pending.push((key, Some(graph)));
            pending.extend(children.into_iter().rev().map(|key| (key, None)));
        }
        Ok(())
    }

    fn reachable(&self, source: &Graph, graph_count: usize) -> Result<Graph> {
        let mut graph = source.clone();
        if self.editing {
            graph.template = Default::default();
        } else if graph.function.is_none() {
            let outputs: Vec<_> = graph.nodes.iter().filter(|node| node.def == "output").map(|node| node.id).collect();
            let index = GraphIndex::new(&graph);
            if graph_count == 0 && !outputs.iter().any(|id| !index.incoming(*id).is_empty()) {
                return Err(bad(format!("select a material graph with connected outputs: `{}`", graph.sbs_path())));
            }

            let needed = index.required_nodes(&outputs);
            graph.nodes.retain(|node| needed.contains(&node.id) || matches!(node.def.as_str(), "input_color" | "input_grayscale" | "input_value"));
            graph.connections.retain(|c| needed.contains(&c.from) && needed.contains(&c.to));
            if graph.topo_order().len() != graph.nodes.len() {
                return Err(bad(format!("cycle in graph `{}`", graph.sbs_path())));
            }
        }

        graph.folder = if graph_count == 0 { String::new() } else { format!("Dependencies/g{graph_count}") };
        Ok(graph)
    }

    fn local_path(&self, owner: &str, name: &str) -> Result<String> {
        let key = self.reference(owner, name)?;
        self.paths.get(&key).cloned().ok_or_else(|| bad(format!("missing snapshot graph `{name}`")))
    }

    fn localize_metadata(&mut self, owner: &str, entries: &mut [materialcraft_core::MetadataEntry]) -> Result<()> {
        for entry in entries {
            let Some(path) = metadata_resource_path(entry) else { continue };
            let source = entry.dependency().unwrap_or(owner);
            let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
            if !self.package(source)?.resource(name).is_some_and(|resource| resource.folder == folder) {
                return Err(bad(format!("missing metadata resource `{path}` in `{source}`")));
            }
            let asset = self.resource(source, name)?;
            entry.value = format!("Resources/{asset}");
            entry.package.clear();
        }
        Ok(())
    }

    fn localize(&mut self, owner: &str, mut graph: Graph) -> Result<()> {
        let path = graph.sbs_path();
        if !graph.icon.is_empty() {
            let package = self.package(owner)?;
            crate::validate_graph_icon(package, &graph.icon)?;
            graph.icon = self.resource(owner, &graph.icon)?;
        }
        self.localize_metadata(owner, &mut graph.metadata)?;
        for instance in graph.instances_mut() {
            let package = if instance.package.is_empty() { owner } else { &instance.package };
            instance.graph = self.local_path(package, &instance.graph)?;
            instance.package.clear();
        }
        for node in &mut graph.nodes {
            if node.def == materialcraft_core::MISSING_NODE {
                return Err(bad(format!("unsupported node `{}` in `{path}`", node.label)));
            }

            if node.def == "graph_instance" {
                if let Some(instance) = &node.instance {
                    node.params.insert("graph".into(), Value::Text(instance.graph.clone()));
                } else if let Some(Value::Text(target)) = node.params.get_mut("graph") {
                    *target = self.local_path(owner, target)?;
                } else {
                    return Err(bad(format!("missing graph reference in `{path}`")));
                }
            }

            if let Some(metadata) = &mut node.port_metadata
                && metadata.entries.iter().any(|entry| metadata_resource_path(entry).is_some())
            {
                self.localize_metadata(owner, &mut std::sync::Arc::make_mut(metadata).entries)?;
            }

            match node.def.as_str() {
                "bitmap" | "svg" => {
                    if self.editing && node.params.get("resource").is_none_or(|v| matches!(v, Value::Text(name) if name.is_empty())) {
                        continue;
                    }
                    let Some(Value::Text(name)) = node.params.get_mut("resource").filter(|v| !matches!(v, Value::Text(s) if s.is_empty())) else {
                        return Err(bad(format!("missing resource for {} node {} in `{path}`", node.def, node.id.0)));
                    };

                    *name = self.resource(owner, name)?;
                }
                "text" if !materialcraft_nodes::atomic::uses_builtin_font(node) => {
                    if let Some(Value::Text(name)) = node.params.get_mut("fontdata")
                        && !name.is_empty()
                    {
                        *name = self.resource(owner, name)?;
                    }
                }
                _ => {}
            }
        }
        for name in graph.input_images.values_mut() {
            *name = self.resource(owner, name)?;
        }

        self.result.graphs.push(graph);
        Ok(())
    }

    fn resource(&mut self, owner: &str, name: &str) -> Result<String> {
        let key = (owner.to_string(), name.to_string());
        if let Some(local) = self.resources.get(&key) {
            return Ok(local.clone());
        }

        let mut resource = self.package(owner)?.resource(name).cloned().ok_or_else(|| bad(format!("missing resource `{name}` in `{owner}`")))?;
        if resource.bytes.is_empty() {
            return Err(bad(format!("missing resource bytes for `{name}` ({})", resource.source)));
        }

        let local = format!("asset_{}", self.resources.len() + 1);
        resource.name.clone_from(&local);
        resource.folder = "Resources".into();
        resource.source.clear();
        self.resources.insert(key, local.clone());
        self.result.resources.push(resource);
        Ok(local)
    }
}

pub fn entry_graph(pkg: &Package) -> Result<usize> {
    let mut roots = pkg.graphs.iter().enumerate().filter(|(_, g)| g.folder.is_empty());
    match (roots.next(), roots.next()) {
        (Some((index, graph)), None) if graph.function.is_none() => Ok(index),
        _ => Err(bad("source.sbs must have exactly one root material graph; put helper graphs and functions in a dependency folder")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connect_reference(graph: &mut Graph, target: &str) {
        let instance = graph.add_node("graph_instance", [0.0; 2]);
        graph.node_mut(instance).unwrap().params.insert("graph".into(), Value::Text(target.into()));
        let output = graph.add_node("output", [0.0; 2]);
        graph.connect(instance, "output", output, "input").unwrap();
    }

    #[test]
    fn editable_templates_keep_unset_bitmap_and_svg_nodes() {
        for def in ["bitmap", "svg"] {
            let mut package = Package::new("Template");
            let mut graph = Graph::new("Surface");
            let node = graph.add_node(def, [0.0; 2]);
            graph.node_mut(node).unwrap().params.insert("resource".into(), Value::Text(String::new()));
            let output = graph.add_node("output", [0.0; 2]);
            graph.connect(node, "output", output, "input").unwrap();
            package.graphs.push(graph);

            assert_eq!(template_source(&package, 0).unwrap().graphs[0].node(node).unwrap().def, def);
            assert!(snapshot(&package, 0).is_err());
            package.graphs[0].node_mut(node).unwrap().params.insert("resource".into(), Value::Text("Missing".into()));
            assert!(template_source(&package, 0).is_err());
        }
    }

    #[test]
    fn deep_shared_subtrees_are_copied_once_in_either_order_and_cycles_are_rejected() {
        for depth in [32, 97] {
            for cached_first in [true, false] {
                let mut package = Package::new("Shared subtree");
                let mut root = Graph::new("Root");
                let targets = if cached_first { ["Shared", "Link0"] } else { ["Link0", "Shared"] };
                for target in targets {
                    connect_reference(&mut root, target);
                }

                package.graphs.push(root);
                let link_count = depth - 3;
                for index in 0..link_count {
                    let mut link = Graph::new(&format!("Link{index}"));
                    let target = if index + 1 == link_count { "Shared".into() } else { format!("Link{}", index + 1) };
                    connect_reference(&mut link, &target);
                    package.graphs.push(link);
                }

                let mut shared = Graph::new("Shared");
                connect_reference(&mut shared, "Leaf");
                package.graphs.extend([shared, Graph::new("Leaf")]);

                assert_eq!(snapshot(&package, 0).unwrap().graphs.len(), depth, "cached first: {cached_first}");
                connect_reference(package.graphs.last_mut().unwrap(), "Root");
                assert!(snapshot(&package, 0).unwrap_err().to_string().contains("cyclic"));
            }
        }
    }
}

//! Reuse an editor result only when its entire input chain is unchanged.
use materialcraft_core::{FunctionGraph, Graph, GraphIndex, Node, NodeId, Package, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[cfg(test)]
fn unchanged(old: &Package, new: &Package, graph: usize) -> BTreeSet<NodeId> {
    unchanged_with_inputs(old, new, graph, BTreeSet::new(), BTreeSet::new())
}

pub(crate) fn changed_names<T>(a: &BTreeMap<String, T>, b: &BTreeMap<String, T>, same: impl Fn(&T, &T) -> bool) -> BTreeSet<String> {
    a.iter()
        .filter(|(name, value)| b.get(*name).is_none_or(|other| !same(value, other)))
        .map(|(name, _)| name.clone())
        .chain(b.keys().filter(|name| !a.contains_key(*name)).cloned())
        .collect()
}

pub(crate) fn changed_values(a: &BTreeMap<String, Value>, b: &BTreeMap<String, Value>) -> BTreeSet<String> {
    changed_names(a, b, |left, right| left == right && same_operand_bits(left, right))
}

pub(crate) fn unchanged_with_inputs(old: &Package, new: &Package, graph: usize, mut changed: BTreeSet<String>, images: BTreeSet<String>) -> BTreeSet<NodeId> {
    let (Some(before), Some(after)) = (old.graphs.get(graph), new.graphs.get(graph)) else { return BTreeSet::new() };

    // Shared immutable dependencies need no recursive comparison
    if old.name != new.name
        || old.version != new.version
        || old.format_version != new.format_version
        || old.resources != new.resources
        || old.dependencies.len() != new.dependencies.len()
        || old.graphs.len() != new.graphs.len()
        || old.graphs.iter().zip(&new.graphs).enumerate().any(|(i, (a, b))| {
            i != graph
                && !std::ptr::eq(&**a, &**b)
                && (a != b || !same_values(&a.inputs, &b.inputs) || !same_settings(a, b) || !a.nodes.iter().zip(&b.nodes).all(|(a, b)| same_node(a, b)))
        })
        || !same_settings(before, after)
    {
        return BTreeSet::new();
    }

    let mut reloaded = false;
    for (path, source) in &old.dependencies {
        let Some(other) = new.dependencies.get(path) else { return BTreeSet::new() };
        if Arc::ptr_eq(source, other) || unreferenced_mirror(old, path, source) && unreferenced_mirror(new, path, other) {
            continue;
        }

        if source.name != other.name || source.version != other.version || source.format_version != other.format_version {
            return BTreeSet::new();
        }

        reloaded = true;
    }

    changed.extend(changed_values(&before.inputs, &after.inputs));
    if (!changed.is_empty() || reloaded) && (after.output_size_function.is_some() || after.seed_function.is_some()) {
        return BTreeSet::new();
    }

    // A refreshed library can contain many unrelated graphs. Compare only reachable sources
    let environment = ["$time", "$uvtile", "$normalformat"].iter().any(|name| changed.contains(*name));
    let mut digests = crate::graph_digests::GraphDigests::default();
    let mut linked = |registry: &Package, node: &Node| {
        let (source, index, _) = crate::graph_instance::resolve(registry, registry, node)?;
        let digest = digests.get(registry, source, index);
        (!environment || digests.independent_of_context(registry, source, index)).then_some(digest)
    };
    let Some((previous, _)) = indexed(before) else { return BTreeSet::new() };
    let Some((current, order)) = indexed(after) else { return BTreeSet::new() };
    let mut clean = BTreeSet::new();
    for id in order {
        let (Some(a), Some(b)) = (previous.node(id), current.node(id)) else { continue };
        if !images.is_empty() && b.def.starts_with("input_") && images.contains(&crate::identifier(b)) {
            continue;
        }

        if affected(b, &changed, reloaded) {
            continue;
        }

        if (environment || reloaded) && b.def == "graph_instance" && linked(old, a).zip(linked(new, b)).is_none_or(|(l, r)| l != r) {
            continue;
        }

        let inputs = current.incoming(id);
        if same_node(a, b) && previous.incoming(id) == inputs && inputs.iter().all(|edge| clean.contains(&edge.from)) {
            clean.insert(id);
        }
    }
    clean
}

pub(crate) fn affected(node: &Node, changed: &BTreeSet<String>, reloaded: bool) -> bool {
    (!changed.is_empty()
        && (node.bindings.values().any(|name| changed.contains(name)) || node.def == "input_value" && changed.contains(&crate::identifier(node))))
        || (reloaded || !changed.is_empty()) && affected_functions(node, changed, reloaded)
}

// Follow linked calls once, including functions attached to individual pattern nodes
// A reload can replace the body of a previously resolved call
fn affected_functions(node: &Node, changed: &BTreeSet<String>, reloaded: bool) -> bool {
    let mut pending: Vec<_> = node.base.functions.values().chain(node.functions.values()).collect();
    for value in node.params.values() {
        match value {
            Value::Function(graph) => pending.push(graph),
            Value::PatternGraph(pattern) => {
                for parameter in pattern.nodes.iter().flat_map(|node| node.parameters.values()) {
                    if let Value::Function(graph) = parameter {
                        pending.push(graph);
                    }
                }
            }
            _ => {}
        }
    }

    let mut seen = BTreeSet::new();
    while let Some(graph) = pending.pop() {
        for op in &graph.nodes {
            if let Some(name) = crate::cache_key::variable_read(op) {
                if changed.contains(name) {
                    return true;
                }
            } else if op.op.starts_with("get_") || op.op == "isdefined" {
                return true;
            }

            if op.instance.is_some() && (reloaded || !matches!(op.source, Some(Ok(_)))) {
                return true;
            }

            if let Some(Ok(source)) = &op.source
                && seen.insert(Arc::as_ptr(source))
            {
                pending.push(source);
            }
        }
    }
    false
}

// Ignore the editor's refreshed package mirror unless an instance reads it
fn unreferenced_mirror(package: &Package, path: &str, source: &Package) -> bool {
    source.name == package.name
        && source.graphs == package.graphs
        && source.resources == package.resources
        && !std::iter::once(package)
            .chain(package.dependencies.values().map(AsRef::as_ref))
            .flat_map(|p| &p.graphs)
            .flat_map(|g| g.instances())
            .any(|instance| instance.package == path)
}

fn indexed(graph: &Graph) -> Option<(GraphIndex<'_>, Vec<NodeId>)> {
    let index = GraphIndex::new(graph);
    let order = index.topo_order();

    // Cycles and duplicate node IDs both shorten the order
    if order.len() != graph.nodes.len() {
        return None;
    }
    let mut inputs = BTreeSet::new();
    for edge in &graph.connections {
        if index.node(edge.from).is_none() || index.node(edge.to).is_none() || !inputs.insert((edge.to, &edge.to_port)) {
            return None;
        }
    }
    Some((index, order))
}

// Pixel division distinguishes the two signs of zero
pub(crate) fn same_values(a: &BTreeMap<String, Value>, b: &BTreeMap<String, Value>) -> bool {
    a == b && a.values().zip(b.values()).all(|(a, b)| same_operand_bits(a, b))
}

fn same_operand_bits(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Function(a), Value::Function(b)) => same_function_bits(a, b),
        (Value::PatternGraph(a), Value::PatternGraph(b)) => {
            a.nodes.iter().zip(&b.nodes).all(|(a, b)| a.parameters.values().zip(b.parameters.values()).all(|(a, b)| same_operand_bits(a, b)))
        }
        _ => a.as_vec4().map(|v| v.map(f32::to_bits)) == b.as_vec4().map(|v| v.map(f32::to_bits)),
    }
}

fn same_function_bits(a: &FunctionGraph, b: &FunctionGraph) -> bool {
    // Only changed links need a work list. Revisit each shared pair at most once
    let mut root = Some((a, b));
    let mut pending = Vec::new();
    let mut seen = BTreeSet::new();
    while let Some((a, b)) = root.take().or_else(|| pending.pop()) {
        for (left, right) in a.nodes.iter().zip(&b.nodes) {
            if let Some((a, b)) = left.value.as_ref().zip(right.value.as_ref())
                && !same_operand_bits(a, b)
            {
                return false;
            }
            if let Some((a, b)) = left.instance.as_ref().zip(right.instance.as_ref())
                && !a.defaults.values().zip(b.defaults.values()).all(|(a, b)| same_operand_bits(a, b))
            {
                return false;
            }
            if let (Some(Ok(a)), Some(Ok(b))) = (&left.source, &right.source)
                && !Arc::ptr_eq(a, b)
                && seen.insert((Arc::as_ptr(a), Arc::as_ptr(b)))
            {
                pending.push((a.as_ref(), b.as_ref()));
            }
        }
    }
    true
}

fn same_parameters(a: &Node, b: &Node) -> bool {
    if same_values(&a.params, &b.params) {
        return true;
    }

    // Equivalent clamped slider settings and omitted defaults cook the same static filter
    if !matches!(a.def.as_str(), "blur" | "directional_blur" | "sharpen" | "normal" | "hsl" | "emboss" | "levels")
        || !a.bindings.is_empty()
        || !a.functions.is_empty()
    {
        return false;
    }

    let Some(definition) = materialcraft_nodes::find(&a.def) else { return false };
    let resolved = |node: &Node| materialcraft_nodes::resolve_params(definition, &node.params);
    same_values(&resolved(a), &resolved(b))
}

pub(crate) fn same_node(a: &Node, b: &Node) -> bool {
    a.def == b.def
        && a.instance == b.instance
        && a.instance.iter().zip(&b.instance).all(|(a, b)| same_values(&a.defaults, &b.defaults))
        && same_parameters(a, b)
        && a.bindings == b.bindings
        && a.functions == b.functions
        && a.functions.values().zip(b.functions.values()).all(|(a, b)| same_function_bits(a, b))
        && a.input_values == b.input_values
        && a.base == b.base
        && a.base.pixel_size.map(f32::to_bits) == b.base.pixel_size.map(f32::to_bits)
        && a.base.functions.values().zip(b.base.functions.values()).all(|(a, b)| same_function_bits(a, b))
        && a.disabled == b.disabled
}

pub(crate) fn same_settings(a: &Graph, b: &Graph) -> bool {
    a.name == b.name
        && a.folder == b.folder
        && a.function == b.function
        && a.function_type == b.function_type
        && a.size == b.size
        && a.absolute_output_size == b.absolute_output_size
        && a.relative_output_size == b.relative_output_size
        && a.output_size_function == b.output_size_function
        && a.format == b.format
        && a.seed == b.seed
        && a.seed_mode == b.seed_mode
        && a.seed_function == b.seed_function
        && a.pixel_size.map(f32::to_bits) == b.pixel_size.map(f32::to_bits)
        && a.pixel_size_mode == b.pixel_size_mode
        && a.pixel_ratio == b.pixel_ratio
        && a.pixel_ratio_mode == b.pixel_ratio_mode
        && a.tiling == b.tiling
        && a.tiling_mode == b.tiling_mode
        && a.physical_size.map(f32::to_bits) == b.physical_size.map(f32::to_bits)
        && a.exposed == b.exposed
        && a.exposed.iter().zip(&b.exposed).all(|(a, b)| same_operand_bits(&a.default, &b.default))
        && a.function.iter().zip(&b.function).all(|(a, b)| same_function_bits(a, b))
        && a.output_size_function.iter().zip(&b.output_size_function).all(|(a, b)| same_function_bits(a, b))
        && a.seed_function.iter().zip(&b.seed_function).all(|(a, b)| same_function_bits(a, b))
        && a.presets == b.presets
        && a.input_images == b.input_images
        && a.input_images_linear == b.input_images_linear
        && a.input_images_from_file == b.input_images_from_file
        && a.attributes == b.attributes
}

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_core::{Resource, Result};

    fn branches() -> Result<(Package, [NodeId; 4])> {
        let mut package = Package::new("preview");
        let mut graph = Graph::new("main");
        let source = graph.add_node("uniform", [0.0; 2]);
        let other = graph.add_node("uniform", [0.0; 2]);
        let filter = graph.add_node("blur", [0.0; 2]);
        let output = graph.add_node("output", [0.0; 2]);
        graph.connect(source, "output", filter, "input")?;
        graph.connect(filter, "output", output, "input")?;
        package.graphs.push(graph);
        Ok((package, [source, other, filter, output]))
    }

    #[test]
    fn only_changed_input_consumers_and_their_descendants_need_rebuilding() -> Result<()> {
        let (mut old, [source, other, filter, output]) = branches()?;
        old.graphs[0].node_mut(source)?.bindings.insert("color".into(), "tone".into());
        let mut new = old.clone();
        new.graphs[0].inputs.insert("tone".into(), Value::Color([0.125; 4]));

        assert_eq!(unchanged(&old, &new, 0), BTreeSet::from([other]));

        let mut defaults = old.clone();
        let definition = materialcraft_nodes::find("blur").unwrap();
        defaults.graphs[0].node_mut(filter)?.params = materialcraft_nodes::resolve_params(definition, &BTreeMap::new());
        let clean = unchanged(&old, &defaults, 0);

        assert!(clean.contains(&filter) && clean.contains(&output));

        defaults.graphs[0].node_mut(filter)?.params.insert("intensity".into(), Value::Float(0.75));

        assert_eq!(unchanged(&old, &defaults, 0), BTreeSet::from([source, other]));

        Ok(())
    }

    #[test]
    fn changed_arguments_and_textures_leave_unrelated_functions_clean() -> Result<()> {
        let (mut package, [source, other, filter, output]) = branches()?;
        let graph = &mut package.graphs[0];
        graph.node_mut(source)?.def = "input_grayscale".into();
        graph.node_mut(other)?.functions.insert("color".into(), FunctionGraph::input("color", materialcraft_core::ValueType::Float4));
        graph.node_mut(filter)?.functions.insert("intensity".into(), FunctionGraph::input("%strength", materialcraft_core::ValueType::Float));

        let clean = |values, images| unchanged_with_inputs(&package, &package, 0, values, images);

        assert_eq!(clean(BTreeSet::from(["strength".into()]), BTreeSet::new()), BTreeSet::from([source, other]));
        assert_eq!(clean(BTreeSet::from(["color".into()]), BTreeSet::new()), BTreeSet::from([source, filter, output]));
        assert_eq!(clean(BTreeSet::new(), BTreeSet::from(["input".into()])), BTreeSet::from([other]));

        Ok(())
    }

    #[test]
    fn transitive_library_reload_rebuilds_only_the_referencing_branch() -> Result<()> {
        let (mut old, [source, other, _, _]) = branches()?;
        let mut library = Package::new("library");
        let mut inner = Graph::new("inner");
        let paint = inner.add_node("uniform", [0.0; 2]);
        let mut outer = Graph::new("outer");
        let nested = outer.add_node("graph_instance", [0.0; 2]);
        outer.node_mut(nested)?.params.insert("graph".into(), Value::Text("inner".into()));
        library.graphs.extend([inner, outer, Graph::new("unused")]);
        old.dependencies.insert("library".into(), Arc::new(library));
        let entry = old.graphs[0].node_mut(source)?;
        entry.def = "graph_instance".into();
        entry.instance = Some(materialcraft_core::GraphInstance {
            package: "library".into(),
            graph: "outer".into(),
            label: String::new(),
            inputs: vec![],
            outputs: vec![],
            defaults: Default::default(),
        });

        let mut new = old.clone();
        Arc::make_mut(new.dependencies.get_mut("library").unwrap()).graphs[2].seed += 1;

        assert!(unchanged(&old, &new, 0).contains(&source));

        Arc::make_mut(new.dependencies.get_mut("library").unwrap()).graphs[0].node_mut(paint)?.params.insert("color".into(), Value::Color([0.3; 4]));

        assert_eq!(unchanged(&old, &new, 0), BTreeSet::from([other]));

        Ok(())
    }

    #[test]
    fn published_document_snapshot_does_not_invalidate_an_independent_branch() -> Result<()> {
        let (mut old, [source, other, _, _]) = branches()?;
        old.dependencies.insert("current.sbs".into(), Arc::new(old.clone()));
        let mut new = old.clone();
        new.graphs[0].node_mut(source)?.base.seed += 1;
        let mut snapshot = new.clone();
        snapshot.dependencies.clear();
        new.dependencies.insert("current.sbs".into(), Arc::new(snapshot));
        assert_eq!(unchanged(&old, &new, 0), BTreeSet::from([other]));
        Ok(())
    }

    #[test]
    fn edit_invalidates_only_consumers_and_ignores_layout() -> Result<()> {
        let (old, [source, other, _, _]) = branches()?;
        let mut new = old.clone();
        let graph = &mut new.graphs[0];
        graph.node_mut(other)?.label = "Moved".into();
        graph.node_mut(other)?.pos = [10.0; 2];
        graph.node_mut(source)?.base.seed += 1;
        assert_eq!(unchanged(&old, &new, 0), BTreeSet::from([other]));
        Ok(())
    }

    #[test]
    fn replacing_or_removing_a_wire_invalidates_the_destination_and_its_consumers() -> Result<()> {
        let (old, [source, other, filter, _]) = branches()?;
        let mut new = old.clone();
        new.graphs[0].connect(other, "output", filter, "input")?;
        let sources = BTreeSet::from([source, other]);
        assert_eq!(unchanged(&old, &new, 0), sources);
        new.graphs[0].disconnect(filter, "input");
        assert_eq!(unchanged(&old, &new, 0), sources);
        assert_eq!(unchanged(&new, &old, 0), sources);
        Ok(())
    }

    #[test]
    fn cycle_prevents_partial_reuse_even_on_an_independent_branch() -> Result<()> {
        let (old, [_, _, filter, _]) = branches()?;
        let mut new = old.clone();
        new.graphs[0].connections[0].from = filter;
        assert!(unchanged(&old, &new, 0).is_empty());
        Ok(())
    }

    #[test]
    fn changed_graph_context_or_source_package_invalidates_all_branches() -> Result<()> {
        let (mut old, _) = branches()?;
        old.graphs.push(Graph::new("nested"));
        old.dependencies.insert("library".into(), Arc::new(Package::new("library")));
        let mut new = old.clone();
        new.graphs[0].seed += 1;
        assert!(unchanged(&old, &new, 0).is_empty());
        let mut new = old.clone();
        new.graphs[1].size = [5; 2];
        assert!(unchanged(&old, &new, 0).is_empty());
        let mut new = old.clone();
        new.resources.push(Resource::new("image", "image.png", Default::default()));
        assert!(unchanged(&old, &new, 0).is_empty());
        let mut new = old.clone();
        new.dependencies.insert("library".into(), Arc::new(Package::new("replacement")));
        assert!(unchanged(&old, &new, 0).is_empty());
        Ok(())
    }
}

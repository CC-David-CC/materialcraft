//! Search in the graph (the nodes of the open graph whose name, a variable they read, or UID matches) and removing the
//! nodes that feed no output.

use serde_json::{Value as J, json};
use std::collections::{HashMap, HashSet};

use materialcraft_core::{FunctionGraph, Node, NodeId, Value};

use crate::commands::{CommandSpec, bad, has_graph, strp};
use crate::graph_edit::EditableGraph;
use crate::{NodeSearch, Result, SelectionTarget, Session, cmd};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "graph.find",
        "Search in the graph",
        [],
        None,
        "{query, type?: node type id, recursive?: bool, fuzzy?: bool, function?: FunctionGraphTarget, pattern?: owner id} returns matching node ids in the target graph. In a material graph, type input includes all input variants. Searches names, variables and UIDs. Recursive mode includes nested graphs. Fuzzy mode also matches letters in order or a name with a substitution or adjacent transposition. Selects matches in standalone graphs.",
        has_graph,
        find
    )]
}

fn find(session: &mut Session, parameters: &J) -> Result<J> {
    let query = strp(parameters, "query").map(str::trim).unwrap_or_default();
    let kind = strp(parameters, "type").filter(|kind| !kind.is_empty());
    if query.is_empty() && kind.is_none() {
        return Err(bad("graph.find", "a query or a node type is required"));
    }

    let mode = |name| parameters.get(name).and_then(J::as_bool).unwrap_or(false);
    let search = NodeSearch::new(query, mode("recursive"), mode("fuzzy"));
    let target = SelectionTarget::resolve(session, parameters)?;
    let kind_matches = |id: &str| kind.is_none_or(|wanted| wanted == id);
    let ids: Vec<NodeId> = match &target {
        Some(SelectionTarget::Function(function)) => function
            .current(session)?
            .nodes
            .iter()
            .filter(|node| kind_matches(&node.op) && search.matches_function_node(node))
            .map(|node| NodeId(u64::from(node.id)))
            .collect(),
        Some(SelectionTarget::Pattern(owner)) => SelectionTarget::pattern(session, *owner)?
            .nodes
            .iter()
            .filter(|node| kind_matches(node.kind.native_id()) && search.matches_pattern_node(node))
            .map(|node| NodeId(u64::from(node.id)))
            .collect(),
        None => {
            let graph = session.graph()?;
            let found = search.matches(&session.pkg, graph);
            graph.nodes.iter().filter(|node| NodeSearch::matches_material_type(node, kind) && found.contains(&node.id)).map(|node| node.id).collect()
        }
    };

    if target.as_ref().is_none_or(SelectionTarget::standalone) {
        session.selection.clone_from(&ids);
        session.annotation_selection = None;
    }

    Ok(json!({"ids": ids.iter().map(|id| id.0).collect::<Vec<_>>()}))
}

/// The clean-up commands of the graph toolbar: Remove unused nodes (and Tools > Clean), and Reset > Reset all.
pub(crate) fn cleanup_specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "graph.removeUnused",
            "Remove unused nodes",
            [],
            None,
            "{function?: FunctionGraphTarget, pattern?: owner id, functions?: bool} removes nodes outside the target's output or FX-Map root in one undo step. In a material graph, functions also cleans parameter functions. Returns {nodes, functionNodes}.",
            has_graph,
            remove_unused
        ),
        cmd!(
            "graph.resetComputed",
            "Reset all",
            [],
            None,
            "{} drops every computed node image and timing, so the node thumbnails clear and the open graph is computed again; the package does not change",
            has_graph,
            reset_computed
        ),
    ]
}

/// Drops the cooked results and the cache behind them, and asks for a new cook of the open graph.
fn reset_computed(session: &mut Session, _: &J) -> Result<J> {
    session.cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    session.clear_preview_results();
    session.dirty = true;

    // Results a running cook still delivers belong to the old epoch and are dropped
    session.cook_epoch = session.cook_epoch.wrapping_add(1);
    Ok(json!({}))
}

/// The name a Console line gives `node`: its label, else the graph it instances, else its definition's label.
pub(crate) fn node_name(node: &Node) -> String {
    if !node.label.is_empty() {
        return node.label.clone();
    }

    node.instance
        .as_ref()
        .map(|instance| instance.graph.clone())
        .or_else(|| materialcraft_nodes::find(&node.def).map(|definition| definition.label.to_string()))
        .unwrap_or_else(|| node.def.clone())
}

fn remove_unused(session: &mut Session, parameters: &J) -> Result<J> {
    match SelectionTarget::resolve(session, parameters)? {
        Some(SelectionTarget::Function(target)) => {
            let function = target.current(session)?;
            if function.output.is_none() {
                return Err(bad("graph.removeUnused", "the function has no output"));
            }

            let unused = unused_function_nodes(function)?;
            if !unused.is_empty() {
                let mut edited = function.clone();
                edited.nodes.retain(|node| !unused.contains(&node.id));
                session.edit("Remove unused nodes", |session| {
                    target.replace(session, edited)?;
                    if target == crate::FunctionGraphTarget::Graph {
                        session.selection.retain(|id| !u32::try_from(id.0).is_ok_and(|id| unused.contains(&id)));
                    }
                    Ok(())
                })?;
                session.log(format!("Removed {} unused function node(s)", unused.len()));
            }
            return Ok(json!({"nodes": 0, "functionNodes": unused.len()}));
        }

        Some(SelectionTarget::Pattern(owner)) => {
            let pattern = SelectionTarget::pattern(session, owner)?;
            if pattern.root.is_none() {
                return Err(bad("graph.removeUnused", "the FX-Map has no root"));
            }

            let unused = unused_nodes(pattern, pattern.root)?;
            if !unused.is_empty() {
                let mut edited = pattern.clone();
                edited.nodes.retain(|node| !unused.contains(&node.id));
                session.edit("Remove unused nodes", |session| {
                    session.graph_mut()?.node_mut(owner)?.params.insert("pattern".into(), Value::PatternGraph(Box::new(edited)));
                    Ok(())
                })?;
                session.log(format!("Removed {} unused node(s) from FX-Map ({})", unused.len(), owner.0));
            }
            return Ok(json!({"nodes": unused.len(), "functionNodes": 0}));
        }

        None => {}
    }

    let functions = parameters.get("functions").and_then(J::as_bool).unwrap_or(false);
    let graph = session.graph()?;
    let outputs: Vec<NodeId> = graph.nodes.iter().filter(|node| node.def == "output").map(|node| node.id).collect();
    if outputs.is_empty() {
        return Err(bad("graph.removeUnused", "the graph has no output node, so every node would count as unused"));
    }

    let index = materialcraft_core::GraphIndex::new(graph);
    let used = index.required_nodes(&outputs);
    let unused: HashSet<NodeId> = graph.nodes.iter().map(|node| node.id).filter(|id| !used.contains(id)).collect();
    if unused.is_empty() {
        let mut needs_cleanup = false;
        if functions {
            for function in graph.functions() {
                if !unused_function_nodes(function)?.is_empty() {
                    needs_cleanup = true;
                    break;
                }
            }
        }

        if !needs_cleanup {
            return Ok(json!({"nodes": 0, "functionNodes": 0}));
        }
    }

    let graph_name = graph.display_name().to_string();
    let lines: Vec<String> = graph
        .nodes
        .iter()
        .filter(|node| unused.contains(&node.id))
        .map(|node| format!("Removed unused node {} ({}) from {graph_name}", node_name(node), node.id.0))
        .collect();

    let function_nodes = session.edit("Remove unused nodes", |session| {
        let graph = session.graph_mut()?;
        graph.retain_nodes(|id| !unused.contains(&id));

        let mut removed = 0;
        if functions {
            for function in graph.functions_mut() {
                let unused = unused_function_nodes(function)?;
                removed += unused.len();
                function.nodes.retain(|node| !unused.contains(&node.id));
            }
        }

        session.selection.retain(|id| !unused.contains(id));
        if session.view2d.node.is_some_and(|node| unused.contains(&node)) {
            session.view2d.node = None;
        }

        Ok(removed)
    })?;

    for line in lines {
        session.log(line);
    }

    if function_nodes > 0 {
        session.log(format!("Removed {function_nodes} unused function node(s) from the parameter functions of {graph_name}"));
    }

    Ok(json!({"nodes": unused.len(), "functionNodes": function_nodes}))
}

fn unused_function_nodes(function: &FunctionGraph) -> Result<HashSet<u32>> {
    if function.output.is_some() && materialcraft_nodes::function::output_node(function).is_none() {
        return Err(bad("graph.removeUnused", "invalid function output"));
    }

    unused_nodes(function, function.output)
}

/// Follow function inputs or FX-Map children. A Set runs only if reached through an input,
/// even when a Get elsewhere reads the same variable.
fn unused_nodes<G: EditableGraph>(graph: &G, output: Option<u32>) -> Result<HashSet<u32>> {
    let mut remaining: HashMap<_, _> = graph.nodes().iter().map(|node| (G::id(node), node)).collect();
    if remaining.len() != graph.nodes().len() {
        return Err(bad("graph.removeUnused", "duplicate node IDs"));
    }

    let Some(output) = output else { return Ok(HashSet::new()) };
    if !remaining.contains_key(&output) {
        return Err(bad("graph.removeUnused", "missing root node"));
    }

    let mut stack = vec![output];
    while let Some(id) = stack.pop() {
        if let Some(node) = remaining.remove(&id) {
            stack.extend(G::links(node).iter().flatten().copied());
        }
    }

    Ok(remaining.into_keys().collect())
}

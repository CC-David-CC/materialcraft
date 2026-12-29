//! Graph interface edits use the same port nodes as the canvas and Explorer.
use crate::{
    GraphTarget, Result, Session,
    commands::{bad, strp},
};
use materialcraft_core::{Graph, Node, NodeId, Value, ValueType};
use materialcraft_eval::identifier;
use serde_json::{Value as Json, json};
use std::collections::HashSet;

fn material(session: &Session, params: &Json, command: &str) -> Result<GraphTarget> {
    let target = GraphTarget::resolve(session, params)?;
    if target.get(session)?.function.is_some() {
        return Err(bad(command, "a function uses arguments and one result"));
    }

    if let Some(path) = session.file_identity(target.document) {
        crate::file_cmds::check_save_path(path)?;
    }
    Ok(target)
}

// Reusing an unresolved socket or a stored argument would silently redirect it to a different port
fn instance_references(session: &Session, target: GraphTarget, output: bool) -> Result<(bool, HashSet<&str>)> {
    let mut used = false;
    let mut reserved = HashSet::new();
    let source = target.package(session)?;
    let packages = session.open_packages();
    let path = packages.iter().find(|entry| entry.0 == target.document).and_then(|entry| entry.2);
    let identity = session.file_identity(target.document);
    for (document, package, _, _) in packages {
        for graph in &package.graphs {
            let mut instances = HashSet::new();
            for node in graph.nodes.iter().filter(|node| node.def == "graph_instance") {
                let name = match &node.instance {
                    Some(instance) if instance.package.is_empty() && document == target.document => &instance.graph,
                    Some(instance) if !instance.package.is_empty() && [path, identity].contains(&Some(instance.package.as_str())) => &instance.graph,
                    None if document == target.document => {
                        let Some(Value::Text(name)) = node.params.get("graph") else { continue };
                        name
                    }
                    _ => continue,
                };
                if source.graph_by_name(name).is_none_or(|(index, _)| index != target.graph) {
                    continue;
                }

                used = true;
                instances.insert(node.id);
                if !output {
                    reserved.extend(node.params.keys().filter(|key| *key != "graph").map(String::as_str));
                    reserved.extend(node.bindings.keys().chain(node.functions.keys()).chain(node.input_values.keys()).map(String::as_str));
                }
            }
            if !instances.is_empty() {
                for wire in &graph.connections {
                    let (node, port) = if output { (wire.from, &wire.from_port) } else { (wire.to, &wire.to_port) };
                    if instances.contains(&node) {
                        reserved.insert(port.as_str());
                    }
                }
            }
        }
    }
    Ok((used, reserved))
}

fn position(graph: &Graph, output: bool) -> [f32; 2] {
    // Continue the existing input or output column, or start outside the material
    const GAP: f32 = 200.0;
    let side = if output { 1.0 } else { -1.0 };
    let x = graph.nodes.iter().map(|node| side * node.pos[0]).reduce(f32::max).unwrap_or(0.0);
    let mut ports = graph.nodes.iter().filter(|node| node.is_graph_port() && (node.def == "output") == output);
    let Some(first) = ports.next() else { return [side * (x + GAP), 0.0] };
    let y = graph.nodes.iter().filter(|node| (node.pos[0] - first.pos[0]).abs() < GAP).map(|node| node.pos[1]).fold(first.pos[1], f32::max);
    [first.pos[0], y + GAP]
}

pub(super) fn add(session: &mut Session, params: &Json) -> Result<Json> {
    const COMMAND: &str = "graph.port.add";
    let target = material(session, params, COMMAND)?;
    let graph = target.get(session)?;
    let Some(def @ ("input_color" | "input_grayscale" | "input_value" | "output")) = strp(params, "def") else {
        return Err(bad(COMMAND, "select an image input, value input or output"));
    };

    let default = match (def, params.get("type")) {
        ("input_value", None) => Some(Value::Float(1.0)),
        ("input_value", Some(value)) => {
            Some(serde_json::from_value::<ValueType>(value.clone()).map_err(|_| bad(COMMAND, "invalid value type"))?.default_value())
        }
        (_, Some(_)) => return Err(bad(COMMAND, "only a value input accepts a type")),
        _ => None,
    };

    if graph.next_id == u64::MAX || graph.node(NodeId(graph.next_id)).is_ok() {
        return Err(bad(COMMAND, "no node identifier available"));
    }

    let output = def == "output";
    let prefix = if output { "output" } else { "input" };
    let mut names: HashSet<_> = instance_references(session, target, output)?.1.into_iter().map(str::to_owned).collect();
    names.extend(graph.nodes.iter().filter(|node| node.is_graph_port()).map(identifier));
    names.extend(graph.exposed.iter().map(|input| input.id.clone()));
    names.extend(graph.input_images.keys().chain(graph.inputs.keys()).cloned());
    names.extend(graph.input_images_from_file.iter().chain(graph.input_images_linear.iter()).cloned());
    let name = (1..=names.len() + 1)
        .map(|index| format!("{prefix}{index}"))
        .find(|name| !names.contains(name))
        .ok_or_else(|| bad(COMMAND, "no port name available"))?;
    let at = position(graph, output);
    let label = crate::node_cmds::default_port_label(graph, def);
    target.edit(session, "Add graph port", |package| {
        let graph = package.graph_mut(target.graph)?;
        let id = graph.add_node(def, at);
        let node = graph.node_mut(id)?;
        node.label = label;
        node.automatic_output_label = output;
        node.params.insert("identifier".into(), Value::Text(name.clone()));
        if let Some(value) = default {
            node.params.insert("default".into(), value);
        }
        Ok(json!({"id":id, "identifier":name, "document":target.document, "graph":target.graph}))
    })
}

fn image(node: &Node) -> bool {
    matches!(node.def.as_str(), "input_grayscale" | "input_color")
}

fn owns_preview(graph: &Graph, node: &Node, name: &str) -> bool {
    image(node) && !graph.nodes.iter().any(|other| other.id != node.id && image(other) && identifier(other) == name)
}

pub(crate) fn check_value_type(session: &Session, target: GraphTarget, node: &Node, next: ValueType, command: &str) -> Result<()> {
    if node.params.get("default").and_then(ValueType::of).unwrap_or(ValueType::Float) == next {
        return Ok(());
    }

    let graph = target.get(session)?;
    let name = identifier(node);
    if graph.connections.iter().any(|wire| wire.from == node.id) || instance_references(session, target, false)?.1.contains(name.as_str()) {
        return Err(bad(command, format!("Disconnect the wires and reset instance arguments for {name} before changing its type.")));
    }
    if graph.exposed.iter().any(|input| input.id == name && ValueType::of(&input.default) != Some(next)) {
        return Err(bad(command, format!("The exposed input {name} has a different type. Rename the port first.")));
    }

    Ok(())
}

pub(crate) fn rename_port(session: &mut Session, target: GraphTarget, id: NodeId, name: &str) -> Result<Json> {
    const COMMAND: &str = "graph.node.param";
    if name.trim().is_empty() {
        return Err(bad(COMMAND, "Supply a graph port identifier."));
    }

    let graph = target.get(session)?;
    let node = graph.node(id)?;
    let previous = identifier(node);
    if previous == name {
        return Ok(Json::Null);
    }

    let output = node.def == "output";
    let (instanced, reserved) = instance_references(session, target, output)?;
    if reserved.contains(previous.as_str()) {
        return Err(bad(COMMAND, format!("Disconnect or reset {previous} on the graph instances that use it first.")));
    }

    // Standalone export graphs support repeated output names. An instance needs unique socket identifiers
    let duplicate = (!output || instanced)
        && graph.nodes.iter().any(|other| other.id != id && other.is_graph_port() && (other.def == "output") == output && identifier(other) == name);
    let preview = graph.input_images.contains_key(name) || graph.input_images_linear.contains(name) || graph.input_images_from_file.contains(name);

    // A compatible value bridge can intentionally share an exposed input's widget
    let exposed = graph.exposed.iter().find(|input| input.id == name);
    let shared_value = node.def == "input_value"
        && exposed.is_some_and(|input| ValueType::of(&input.default) == Some(node.params.get("default").and_then(ValueType::of).unwrap_or(ValueType::Float)));
    if duplicate || reserved.contains(name) || !output && (preview || !shared_value && (exposed.is_some() || graph.inputs.contains_key(name))) {
        return Err(bad(COMMAND, format!("The identifier {name} is already in use.")));
    }

    let move_preview = owns_preview(graph, node, &previous);
    target.edit_merged(session, &format!("param:{}:{}:identifier", target.graph, id.0), "Set parameter", |package| {
        let graph = package.graph_mut(target.graph)?;
        super::port_visibility::update(graph, id, &previous, Some(name), COMMAND)?;
        let node = graph.node_mut(id)?;
        node.functions.remove("identifier");
        node.bindings.remove("identifier");
        node.params.insert("identifier".into(), Value::Text(name.into()));
        if move_preview {
            if let Some(resource) = graph.input_images.remove(&previous) {
                graph.input_images.insert(name.into(), resource);
            }
            if graph.input_images_linear.remove(&previous) {
                graph.input_images_linear.insert(name.into());
            }
            if graph.input_images_from_file.remove(&previous) {
                graph.input_images_from_file.insert(name.into());
            }
        }
        Ok(Json::Null)
    })
}

pub(super) fn primary(session: &mut Session, params: &Json) -> Result<Json> {
    const COMMAND: &str = "graph.primaryInput";
    let target = material(session, params, COMMAND)?;
    let id: Option<NodeId> = match params.get("id") {
        Some(Json::Null) => None,
        Some(value) if value.as_u64().is_some() => value.as_u64().map(NodeId),
        _ => return Err(bad(COMMAND, "supply an image input node id or null")),
    };
    if let Some(id) = id
        && !image(target.get(session)?.node(id)?)
    {
        return Err(bad(COMMAND, "select a color or grayscale input"));
    }

    if target.get(session)?.primary_input != id {
        target.edit(session, "Primary image input", |package| {
            package.graph_mut(target.graph)?.primary_input = id;
            Ok(())
        })?;
    }
    Ok(json!({"id":id}))
}

pub(super) fn remove(session: &mut Session, params: &Json) -> Result<Json> {
    const COMMAND: &str = "graph.port.remove";
    let target = material(session, params, COMMAND)?;
    let graph = target.get(session)?;
    let id = params.get("id").and_then(Json::as_u64).map(NodeId).ok_or_else(|| bad(COMMAND, "supply a port node id"))?;
    let node = graph.node(id)?;
    if !node.is_graph_port() {
        return Err(bad(COMMAND, "select a graph interface node"));
    }

    let name = identifier(node);
    if graph.connections.iter().any(|wire| wire.to == id || wire.from == id) {
        return Err(bad(COMMAND, format!("Disconnect the wires on {name} before removing it.")));
    }
    if instance_references(session, target, node.def == "output")?.1.contains(name.as_str()) {
        return Err(bad(COMMAND, format!("Disconnect or reset {name} on the graph instances that use it first.")));
    }

    let clear_preview = owns_preview(graph, node, &name);
    target.edit(session, "Remove graph port", |package| {
        let graph = package.graph_mut(target.graph)?;
        super::port_visibility::update(graph, id, &name, None, COMMAND)?;
        graph.remove_nodes(&[id]);
        if clear_preview {
            graph.input_images.remove(&name);
            graph.input_images_linear.remove(&name);
            graph.input_images_from_file.remove(&name);
        }
        Ok(())
    })?;
    if target == GraphTarget::active(session) {
        session.selection.retain(|selected| *selected != id);
        if session.view2d.node == Some(id) {
            session.view2d.node = None;
        }
    } else if let Some(document) = session.documents.get_mut(&target.document)
        && document.graph == target.graph
    {
        document.forget_port(id);
    }
    Ok(json!({"id":id,"identifier":name}))
}

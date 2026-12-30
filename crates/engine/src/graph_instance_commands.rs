use crate::{
    Result, Session, cmd,
    commands::{CommandSpec, bad, has_graph, point, strp, u64p},
};
use materialcraft_core::{Graph, GraphInstance, NodeId, Package};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const COMMAND: &str = "graph.instance.add";

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "graph.instance.reference",
            "Open graph reference",
            [],
            None,
            "{id, function?: FunctionGraphTarget} resolves the source package and graph without changing the document",
            has_graph,
            reference
        ),
        cmd!(
            "graph.instance.add",
            "Add graph instance",
            [],
            None,
            "{document or package, graph, function?: FunctionGraphTarget, at? [x,y], connectFrom? or connectTo?: {node, port, instancePort}} instances a compatible graph; requires an output and rejects cycles",
            has_graph,
            add
        ),
    ]
}

fn reaches(
    package: &Package,
    source_file: &str,
    graph: &str,
    target_file: &str,
    target_graph: &str,
    sources: &std::collections::BTreeMap<String, std::sync::Arc<Package>>,
) -> bool {
    let mut pending = vec![(source_file.to_string(), graph.to_string())];
    let mut visited = BTreeSet::new();
    while let Some((file, name)) = pending.pop() {
        if !visited.insert((file.clone(), name.clone())) {
            continue;
        }

        if file == target_file && name == target_graph {
            return true;
        }

        let source = if file == source_file { Some(package) } else { sources.get(&file).map(AsRef::as_ref) };
        let Some((_, graph)) = source.and_then(|source| source.graph_by_name(&name)) else { continue };
        if file == target_file && graph.sbs_path() == target_graph {
            return true;
        }

        for instance in graph.instances() {
            pending.push((if instance.package.is_empty() { file.clone() } else { instance.package.clone() }, instance.graph.clone()));
        }
        for node in &graph.nodes {
            if node.instance.is_none()
                && node.def == "graph_instance"
                && let Some(materialcraft_core::Value::Text(name)) = node.params.get("graph")
            {
                pending.push((file.clone(), name.clone()));
            }
        }
    }
    false
}

impl Session {
    /// Whether adding this source graph to the active graph would create a dependency cycle.
    /// `path` is absent only for the active, unsaved package.
    pub fn graph_instance_would_cycle(&self, source: &Package, path: Option<&str>, graph: &Graph) -> Result<bool> {
        let unsaved = format!("unsaved:{}", self.document_id);
        let source_file = path.unwrap_or(&unsaved);
        let target_file = self.path.as_deref().unwrap_or(&unsaved);
        Ok(reaches(source, source_file, &graph.sbs_path(), target_file, &self.graph()?.sbs_path(), &self.pkg.dependencies))
    }
}

pub(crate) fn add(session: &mut Session, parameters: &Value) -> Result<Value> {
    if parameters.get("pattern").is_some() {
        return Err(bad(COMMAND, "FX-Map graphs do not accept graph instances"));
    }

    let target: Option<crate::FunctionGraphTarget> = parameters
        .get("function")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|error| bad(COMMAND, error.to_string()))?
        .or_else(|| session.graph().ok()?.function.as_ref().map(|_| crate::FunctionGraphTarget::Graph));
    if let Some(target) = &target {
        target.current(session)?;
    }

    let connect_from = parameters.get("connectFrom");
    let connect_to = parameters.get("connectTo");
    if connect_from.is_some() && connect_to.is_some() {
        return Err(bad(COMMAND, "specify only one connection direction"));
    }

    if target.is_some() && (connect_from.is_some() || connect_to.is_some()) {
        return Err(bad(COMMAND, "wire connections require a material graph"));
    }

    let name = strp(parameters, "graph").ok_or_else(|| bad(COMMAND, "graph is required"))?;
    let packages = session.open_packages();
    let document = u64p(parameters, "document");
    let (source, path) = if let Some(path) = strp(parameters, "package") {
        if !path.starts_with("sbs://") {
            return Err(bad(COMMAND, "library instances require an sbs:// package"));
        }

        (session.pkg.dependencies.get(path).map(AsRef::as_ref).ok_or_else(|| bad(COMMAND, "the library package is missing"))?, Some(path))
    } else {
        let document = document.ok_or_else(|| bad(COMMAND, "document is required"))?;
        let (_, source, path, _) = packages.iter().find(|entry| entry.0 == document).copied().ok_or_else(|| bad(COMMAND, "the source package is not open"))?;
        (source, path)
    };
    let (_, graph) = source.graph_by_name(name).ok_or_else(|| bad(COMMAND, "the source graph no longer exists"))?;
    if graph.function.is_some() != target.is_some() {
        return Err(bad(COMMAND, "Function instances require a Function canvas; main instances require a main graph"));
    }

    let (inputs, outputs) = if target.is_some() {
        materialcraft_nodes::function::graph_ports(graph).map_err(|error| bad(COMMAND, error))?
    } else {
        materialcraft_nodes::graph_interface::graph_ports(graph)
    };
    if outputs.is_empty() {
        return Err(bad(COMMAND, "the source graph needs an output before it can be instanced"));
    }

    for ports in [&inputs, &outputs] {
        if ports.iter().map(|port| &port.identifier).collect::<BTreeSet<_>>().len() != ports.len() {
            return Err(bad(COMMAND, "source connector identifiers must be unique"));
        }
    }

    let file = if document == Some(session.document_id) && parameters.get("package").is_none() {
        ""
    } else {
        path.ok_or_else(|| bad(COMMAND, "save the source SBS file before instancing its graph in another package"))?
    };
    if session.graph_instance_would_cycle(source, path, graph)? {
        return Err(bad(COMMAND, "the instance would create a graph dependency cycle"));
    }

    let instance =
        GraphInstance { label: graph.display_name().into(), defaults: Default::default(), package: file.into(), graph: graph.sbs_path(), inputs, outputs };
    let at = crate::graph_grid::snap_position(
        point(parameters, "at").unwrap_or([0.0; 2]),
        session.snap_grid(parameters.get("snapToGrid").and_then(Value::as_bool).unwrap_or(false)),
    );

    session.edit("Add graph instance", |session| {
        if let Some(target) = target {
            let mut function = target.current(session)?.clone();
            let id = function.next_id();
            function.nodes.push(materialcraft_core::FunctionNode {
                portal: None,
                id,
                missing: None,
                missing_data: String::new(),
                op: "instance".into(),
                type_code: instance.outputs.first().map_or(0, |port| port.type_code),
                inputs: vec![None; instance.inputs.len()],
                value: None,
                pos: at,
                instance: Some(instance),
                source: None,
            });
            target.replace(session, function)?;
            if matches!(target, crate::FunctionGraphTarget::Graph) {
                session.selection = vec![NodeId(u64::from(id))];
            }

            return Ok(json!({"id": id}));
        }

        let graph = session.graph_mut()?;
        let id = graph.add_node("graph_instance", at);
        graph.node_mut(id)?.instance = Some(instance);

        if let Some(connection) = connect_from.or(connect_to) {
            let node = NodeId(u64p(connection, "node").ok_or_else(|| bad(COMMAND, "connection needs a node"))?);
            let port = strp(connection, "port").ok_or_else(|| bad(COMMAND, "connection needs a port"))?;
            let instance_port = strp(connection, "instancePort").ok_or_else(|| bad(COMMAND, "connection needs an instancePort"))?;
            let (from, from_port, to, to_port) = if connect_from.is_some() { (node, port, id, instance_port) } else { (id, instance_port, node, port) };
            crate::connection_commands::validate_connection(session, from, from_port, to, to_port)?;
            session.graph_mut()?.connect(from, from_port, to, to_port)?;
        }

        session.selection = vec![id];
        Ok(json!({"id": id}))
    })
}

fn reference(session: &mut Session, parameters: &Value) -> Result<Value> {
    let command = "graph.instance.reference";
    let id = u64p(parameters, "id").ok_or_else(|| bad(command, "id is required"))?;
    let instance = if let Some(target) = parameters.get("function") {
        let target: crate::FunctionGraphTarget = serde_json::from_value(target.clone()).map_err(|error| bad(command, error.to_string()))?;
        let id = u32::try_from(id).map_err(|_| bad(command, "invalid function node id"))?;
        target.current(session)?.node(id).and_then(|node| node.instance.as_ref())
    } else {
        session.graph()?.node(materialcraft_core::NodeId(id))?.instance.as_ref()
    }
    .ok_or_else(|| bad(command, "the node has no graph reference"))?;
    let source = if instance.package.is_empty() { Some(&session.pkg) } else { session.pkg.dependencies.get(&instance.package).map(AsRef::as_ref) }
        .ok_or_else(|| bad(command, "the source file is unavailable"))?;
    let (graph, _) = source.graph_by_name(&instance.graph).ok_or_else(|| bad(command, "the source graph is missing"))?;
    let document = if instance.package.is_empty() {
        Some(session.document_id)
    } else {
        session.open_packages().into_iter().find(|entry| entry.2 == Some(instance.package.as_str())).map(|entry| entry.0)
    };
    Ok(json!({"graph": graph, "document": document, "path": instance.package}))
}

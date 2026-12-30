use crate::{
    FunctionEdit, FunctionGraphTarget, GraphTarget, PatternEdit, Result, Session, cmd,
    commands::{CommandSpec, always, bad},
};

use materialcraft_core::{NodeId, Value};
use serde_json::{Value as Json, json};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "graph.function.edit",
            "Edit function node",
            [],
            None,
            "{target?: {kind: graph|graphBase|parameter|base|dynamic|pattern, node?, owner?, parameter?}, edit: {action: add|move|connect|value|output, ...}, merge?: false, document?, graph?}",
            always,
            function
        ),
        cmd!(
            "graph.pattern.edit",
            "Edit FX-Map node",
            [],
            None,
            "{id: owner, edit: {action: add|move|connect|disconnect|root|value|selectImage, ...}, merge?: false, document?, graph?}",
            always,
            pattern
        ),
        cmd!("edit.finish", "Finish edit gesture", [], None, "{} ends the current undo group", crate::commands::always, |session, _| {
            session.finish_edit();
            Ok(Json::Null)
        }),
    ]
}

fn function(session: &mut Session, parameters: &Json) -> Result<Json> {
    let owner = GraphTarget::resolve(session, parameters)?;
    let target: FunctionGraphTarget = serde_json::from_value(parameters.get("target").cloned().unwrap_or_else(|| json!({"kind": "graph"})))
        .map_err(|error| bad("graph.function.edit", error.to_string()))?;
    let edit: FunctionEdit =
        serde_json::from_value(parameters.get("edit").cloned().unwrap_or(Json::Null)).map_err(|error| bad("graph.function.edit", error.to_string()))?;
    let current = target.in_graph(owner.get(session)?)?;
    if let FunctionEdit::Value { id, value } = &edit
        && matches!(target, FunctionGraphTarget::GraphBase { .. })
        && let Some(node) = current.node(*id)
    {
        crate::function_output::validate_graph_setting(&node.op, value).map_err(|error| bad("graph.function.edit", error))?;
    }
    if let FunctionEdit::Value { id, value } = &edit
        && current.node(*id).is_some_and(|node| matches!(node.op.as_str(), "samplelum" | "samplecol"))
        && target.owner().is_some()
        && !matches!(value, Value::Int2([0..=255, _]))
    {
        return Err(bad("graph.function.edit", "samplers need an image index between 0 and 255 and a filtering mode"));
    }
    if let FunctionEdit::Add { operation, .. } = &edit
        && !target.available_operations(session).any(|definition| definition.id == operation)
    {
        return Err(bad("graph.function.edit", "this operation is not available in the target function graph"));
    }
    let mut graph = current.clone();
    // Type changes can leave an existing output incomplete; constrain explicit output choices
    if let FunctionEdit::Output { id } = &edit {
        crate::function_output::validate(owner.get(session)?, &target, &graph, *id).map_err(|error| bad("graph.function.edit", error))?;
    }
    let result = edit.apply(&mut graph, session.grid_size).map_err(|error| bad("graph.function.edit", error))?;
    crate::graph_validation::function(&graph).map_err(|error| bad("graph.function.edit", error))?;
    let key = (parameters.get("merge").and_then(Json::as_bool) == Some(true))
        .then(|| edit.merge_key())
        .flatten()
        .map(|key| format!("function:{}:{target:?}:{key}", owner.graph));
    session.edit_package(owner.document, "Edit Function Graph", key.as_deref(), |package| {
        target.replace_in(package.graph_mut(owner.graph)?, graph)?;
        Ok(result)
    })
}

fn pattern(session: &mut Session, parameters: &Json) -> Result<Json> {
    let owner = GraphTarget::resolve(session, parameters)?;
    let id = NodeId(parameters.get("id").and_then(Json::as_u64).ok_or_else(|| bad("graph.pattern.edit", "id is required"))?);
    let node = owner.get(session)?.node(id)?;
    if node.def != "fx_map" {
        return Err(bad("graph.pattern.edit", "the node is not an FX-Map"));
    }
    let value = node.params.get("pattern").or_else(|| materialcraft_nodes::find(&node.def)?.param("pattern").map(|parameter| &parameter.default));
    let Some(Value::PatternGraph(graph)) = value else { return Err(bad("graph.pattern.edit", "missing FX-Map graph")) };
    let mut graph = (**graph).clone();
    let edit: PatternEdit =
        serde_json::from_value(parameters.get("edit").cloned().unwrap_or(Json::Null)).map_err(|error| bad("graph.pattern.edit", error.to_string()))?;
    let result = edit.apply(&mut graph, session.grid_size).map_err(|error| bad("graph.pattern.edit", error))?;
    crate::graph_validation::pattern(&graph).map_err(|error| bad("graph.pattern.edit", error))?;
    let key = (parameters.get("merge").and_then(Json::as_bool) == Some(true))
        .then(|| edit.merge_key())
        .flatten()
        .map(|key| format!("pattern:{}:{}:{key}", owner.graph, id.0));
    session.edit_package(owner.document, "Edit FX-Map graph", key.as_deref(), |package| {
        package.graph_mut(owner.graph)?.node_mut(id)?.params.insert("pattern".into(), Value::PatternGraph(Box::new(graph)));
        Ok(result)
    })
}

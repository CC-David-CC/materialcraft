use crate::commands::{CommandSpec, always, bad};
use crate::{FunctionGraphTarget, GraphTarget, Result, Session, cmd};
use materialcraft_core::FunctionGraph;
use serde_json::{Value as Json, json};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "graph.function.set",
        "Edit Function Graph",
        [],
        None,
        "{function, target?: {kind: graph|graphBase|parameter|base|dynamic|pattern, node?, owner?, parameter?}, document?, graph?} replaces a function graph",
        always,
        set
    )]
}

fn set(session: &mut Session, parameters: &Json) -> Result<Json> {
    let target: FunctionGraphTarget = serde_json::from_value(parameters.get("target").cloned().unwrap_or_else(|| json!({"kind": "graph"})))
        .map_err(|error| bad("graph.function.set", error.to_string()))?;
    let owner = GraphTarget::resolve(session, parameters)?;
    let document = owner.get(session)?;
    target.in_graph(document)?;

    let graph: FunctionGraph =
        serde_json::from_value(parameters.get("function").cloned().unwrap_or(Json::Null)).map_err(|error| bad("graph.function.set", error.to_string()))?;
    crate::graph_validation::function(&graph).map_err(|error| bad("graph.function.set", error))?;
    if matches!(target, FunctionGraphTarget::GraphBase { .. }) {
        crate::function_output::validate_graph_driver(document, &target, &graph).map_err(|error| bad("graph.function.set", error))?;
    }

    owner.edit(session, "Edit Function Graph", |package| {
        target.replace_in(package.graph_mut(owner.graph)?, graph)?;
        Ok(json!({}))
    })
}

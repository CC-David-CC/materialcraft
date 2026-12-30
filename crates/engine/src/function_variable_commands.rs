use crate::{
    FunctionGraphTarget, Result, Session, cmd,
    commands::{CommandSpec, always, bad},
};
use serde_json::{Value as Json, json};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "graph.function.variables",
        "List function variables",
        [],
        None,
        "{id, target?: FunctionGraphTarget, document?, graph?} lists variable suggestions for a Get, Set or Is Defined node in its caller context",
        always,
        variables
    )]
}

fn variables(session: &mut Session, parameters: &Json) -> Result<Json> {
    let command = "graph.function.variables";
    let target: FunctionGraphTarget = serde_json::from_value(parameters.get("target").cloned().unwrap_or_else(|| json!({"kind": "graph"})))
        .map_err(|error| bad(command, error.to_string()))?;
    let id = parameters.get("id").and_then(Json::as_u64).and_then(|id| u32::try_from(id).ok()).ok_or_else(|| bad(command, "id must be a function node id"))?;
    let owner = crate::GraphTarget::resolve(session, parameters)?;
    Ok(json!({"variables": target.variables_in(owner.get(session)?, id)?}))
}

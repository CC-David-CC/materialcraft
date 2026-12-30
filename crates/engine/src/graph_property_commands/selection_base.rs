use crate::{
    GraphTarget, Result, Session,
    commands::{bad, strp, u64p},
};
use materialcraft_core::{BaseParameter, NodeId};
use serde_json::{Value, json};

/// One snapshot for the whole selection. A mixed selection with a driven value
/// must never lose its drivers through an ordinary base-setting edit.
pub(super) fn copy(session: &mut Session, params: &Value) -> Result<Value> {
    const COMMAND: &str = "graph.selection.copyBase";
    let target = GraphTarget::resolve(session, params)?;
    let graph = target.get(session)?;
    let source = NodeId(u64p(params, "id").ok_or_else(|| bad(COMMAND, "choose a source node"))?);
    let parameter = strp(params, "param").and_then(BaseParameter::named).ok_or_else(|| bad(COMMAND, "choose a base parameter"))?;
    let ids: std::collections::BTreeSet<_> = params
        .get("ids")
        .and_then(Value::as_array)
        .ok_or_else(|| bad(COMMAND, "supply the selected node IDs"))?
        .iter()
        .map(|id| id.as_u64().map(NodeId).ok_or_else(|| bad(COMMAND, "invalid node ID")))
        .collect::<Result<_>>()?;
    if ids.len() < 2 || !ids.contains(&source) {
        return Err(bad(COMMAND, "include the source and at least one other node"));
    }
    for &id in &ids {
        let node = graph.node(id)?;
        if matches!(node.def.as_str(), "input_value" | "output" | "dot") || node.base.functions.contains_key(&parameter) {
            return Err(bad(COMMAND, "choose nodes with an editable base value"));
        }
    }
    let base = &graph.node(source)?.base;
    let value = parameter.value(base);
    let mode = parameter.inheritance(base);
    target.edit(session, "Copy selection setting", |package| {
        let graph = package.graph_mut(target.graph)?;
        for &id in ids.iter().filter(|id| **id != source) {
            let base = &mut graph.node_mut(id)?.base;
            parameter.set_value(base, &value).map_err(|reason| bad(COMMAND, reason))?;
            parameter.set_inheritance(base, mode);
        }
        Ok(json!({"ids":ids,"param":parameter.identifier()}))
    })
}

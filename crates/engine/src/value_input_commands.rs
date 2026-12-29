use materialcraft_core::ValueType;
use serde_json::{Value as JsonValue, json};

use crate::commands::{CommandSpec, always, bad, strp};
use crate::{Result, Session, cmd};

const COMMAND: &str = "graph.node.value_input";

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "graph.node.value_input",
        "Edit value input",
        [],
        None,
        "{id, name, type? (Float, Float2, Float3, Float4, Integer, Integer2, Integer3, Integer4, Boolean, String), rename?, remove?, document?, graph?}",
        always,
        edit
    )]
}

fn edit(session: &mut Session, parameters: &JsonValue) -> Result<JsonValue> {
    let (target, id) = crate::node_cmds::targeted_node(session, COMMAND, parameters)?;
    let name = strp(parameters, "name").unwrap_or("").trim().to_string();
    if name.is_empty() || name.len() > 256 || name.starts_with('$') {
        return Err(bad(COMMAND, "use a nonempty input name up to 256 bytes, without a leading $"));
    }

    let remove = parameters.get("remove").and_then(JsonValue::as_bool).unwrap_or(false);
    let graph = target.get(session)?;
    let node = graph.node(id)?;
    let current = node.input_values.get(&name).copied();
    let value_type = if let Some(supplied) = parameters.get("type") {
        ValueType::ALL.into_iter().find(|kind| Some(kind.label()) == supplied.as_str()).ok_or_else(|| bad(COMMAND, "unknown value type"))?
    } else {
        current.unwrap_or(ValueType::Float)
    };
    let next = match parameters.get("rename") {
        Some(value) if !remove && current.is_some() => value.as_str().unwrap_or_default().trim().to_owned(),
        Some(_) => return Err(bad(COMMAND, "rename requires an existing input and cannot be combined with remove")),
        None => name.clone(),
    };
    if next.is_empty() || next.len() > 256 || next.starts_with('$') {
        return Err(bad(COMMAND, "use a nonempty input name up to 256 bytes, without a leading $"));
    }
    let image_index = materialcraft_nodes::image_input_prefix(&node.def)
        .and_then(|prefix| next.strip_prefix(prefix))
        .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit()));
    let rename = next != name;
    if !remove && (rename || current.is_none()) {
        let ports = materialcraft_eval::ports(target.package(session)?, graph, node).0;
        if image_index || ports.iter().any(|port| port.id == next) || node.input_values.contains_key(&next) {
            return Err(bad(COMMAND, "an input already uses that name"));
        }
        if rename
            && (graph.exposed.iter().any(|input| input.id == next)
                || node.functions().flat_map(|graph| &graph.nodes).any(|op| crate::function_variables::variable_name(op) == Some(&next)))
        {
            return Err(bad(COMMAND, "another variable already uses that name"));
        }
    }
    if !remove && !rename && current == Some(value_type) {
        return Ok(json!(null));
    }
    if remove && !node.input_values.contains_key(&name) {
        return Err(bad(COMMAND, "that value input does not exist"));
    }
    if graph.input_of(id, &name).is_some() && (remove || node.input_values.get(&name) != Some(&value_type)) {
        return Err(bad(COMMAND, format!("disconnect `{name}` before removing it or changing its type")));
    }
    if !remove && node.input_values.len() >= 64 && !node.input_values.contains_key(&name) {
        return Err(bad(COMMAND, "a node supports up to 64 value inputs"));
    }

    if current.is_some()
        && (remove || current != Some(value_type))
        && node.functions().flat_map(|graph| &graph.nodes).any(|op| crate::function_variables::variable_name(op) == Some(&name))
    {
        return Err(bad(COMMAND, "remove references in the node's functions before removing the input or changing its type"));
    }

    target.edit(session, "Edit value input", |package| {
        let graph = package.graph_mut(target.graph)?;
        if rename {
            for connection in &mut graph.connections {
                if connection.to == id && connection.to_port == name {
                    connection.to_port.clone_from(&next);
                }
            }
        }
        let node = graph.node_mut(id)?;
        if rename {
            node.input_values.remove(&name);
            for op in node.functions_mut().flat_map(|f| &mut f.nodes) {
                if crate::function_variables::variable_name(op) == Some(&name) {
                    op.value = Some(materialcraft_core::Value::Text(next.clone()));
                }
            }
        }
        if remove {
            node.input_values.remove(&name);
        } else {
            node.input_values.insert(next, value_type);
        }

        Ok(json!(null))
    })
}

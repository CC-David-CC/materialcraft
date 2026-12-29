use crate::commands::{CommandSpec, always, bad};
use crate::{Result, Session, cmd};
use materialcraft_nodes::{MAX_IMAGE_INPUTS, image_input_prefix};
use serde_json::{Value, json};

const COMMAND: &str = "graph.node.image_input";

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "graph.node.image_input",
        "Edit image input",
        [],
        None,
        "{id, index? (0..255), remove?, document?, graph?} add an image slot or remove an unwired slot without renumbering",
        always,
        edit
    )]
}

fn edit(session: &mut Session, parameters: &Value) -> Result<Value> {
    let (target, id) = crate::node_cmds::targeted_node(session, COMMAND, parameters)?;
    let graph = target.get(session)?;
    let node = graph.node(id)?;
    let prefix = image_input_prefix(&node.def).ok_or_else(|| bad(COMMAND, "this node has no numbered image inputs"))?;
    let remove = match parameters.get("remove") {
        None => false,
        Some(value) => value.as_bool().ok_or_else(|| bad(COMMAND, "remove must be a boolean"))?,
    };
    let mut present = [false; MAX_IMAGE_INPUTS];
    for port in materialcraft_eval::ports(target.package(session)?, graph, node).0 {
        if port.value_type.is_none()
            && let Some(index) = port.id.strip_prefix(prefix).and_then(|name| name.parse::<u8>().ok())
        {
            present[usize::from(index)] = true;
        }
    }
    let index = match parameters.get("index") {
        Some(value) => value.as_u64().and_then(|number| u8::try_from(number).ok()).ok_or_else(|| bad(COMMAND, "image index must be between 0 and 255"))?,
        None if remove => return Err(bad(COMMAND, "an image index is required for removal")),
        None => {
            present.iter().position(|visible| !visible).and_then(|index| u8::try_from(index).ok()).ok_or_else(|| bad(COMMAND, "all image slots are in use"))?
        }
    };
    let port = format!("{prefix}{index}");
    if remove && graph.input_of(id, &port).is_some() {
        return Err(bad(COMMAND, format!("disconnect `{port}` before removing the image slot")));
    }
    if remove && !present[usize::from(index)] {
        return Err(bad(COMMAND, format!("image slot `{port}` is missing")));
    }
    if node.input_values.contains_key(&port) {
        return Err(bad(COMMAND, format!("a value input already uses `{port}`")));
    }

    target.edit(session, "Edit image input", |package| {
        package.graph_mut(target.graph)?.node_mut(id)?.image_inputs.insert(index, !remove);
        Ok(json!({"index":index, "port":port}))
    })
}

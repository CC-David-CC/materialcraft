use materialcraft_core::{FunctionGraph, FunctionNode, Value};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum FunctionEdit {
    Add {
        operation: String,
        at: [f32; 2],
        #[serde(default)]
        snap: bool,
    },
    Move {
        ids: Vec<u32>,
        by: [f32; 2],
        #[serde(default)]
        snap: bool,
    },
    Connect {
        from: u32,
        to: u32,
        input: usize,
    },
    Value {
        id: u32,
        value: Value,
    },
    PortalName {
        id: u32,
        name: String,
    },
    PortalInput {
        id: u32,
        source: Option<u32>,
    },
    Output {
        id: u32,
    },
}

impl FunctionEdit {
    pub(crate) fn apply(&self, graph: &mut FunctionGraph, grid: u32) -> Result<Json, String> {
        match self {
            Self::Add { operation, at, snap } => {
                let definition = materialcraft_nodes::function::definition(operation).ok_or("unknown function operation")?;
                let id = graph.next_id();
                graph.nodes.push(FunctionNode {
                    portal: None,
                    missing: None,
                    missing_data: String::new(),
                    instance: None,
                    source: None,
                    id,
                    type_code: 0,
                    op: operation.clone(),
                    inputs: vec![None; definition.inputs.len()],
                    value: materialcraft_nodes::function::default_value(operation),
                    pos: crate::graph_grid::snap_position(*at, snap.then_some(grid)),
                });
                return Ok(json!({"id": id}));
            }
            Self::Move { ids, by, snap } => {
                for id in ids {
                    if graph.node(*id).is_none() {
                        return Err(format!("no function node {id}"));
                    }
                }

                for node in &mut graph.nodes {
                    if ids.contains(&node.id) {
                        node.pos = crate::graph_grid::translate(node.pos, *by, snap.then_some(grid));
                    }
                }
            }
            Self::Connect { from, to, input } => {
                if from == to || graph.node(*from).is_none() {
                    return Err("invalid function source".into());
                }

                let node = graph.nodes.iter_mut().find(|node| node.id == *to).ok_or("missing function destination")?;
                let count = materialcraft_nodes::function::input_identifiers(node).count();
                if *input >= count {
                    return Err("invalid function input".into());
                }

                node.inputs.resize(count, None);
                if let Some(slot) = node.inputs.get_mut(*input) {
                    *slot = Some(*from);
                    if let Some(portal) = node.portal.as_deref_mut() {
                        portal.linked = false;
                    }
                }
            }
            Self::PortalName { id, name } => {
                let node = graph.nodes.iter_mut().find(|n| n.id == *id && n.op == "passthrough").ok_or("select a function Dot")?;
                node.portal.get_or_insert_with(Default::default).name.clone_from(name);
            }
            Self::PortalInput { id, source } => {
                if let Some(source) = source {
                    let valid = graph.node(*source).is_some_and(|n| n.op == "passthrough" && n.portal.as_deref().is_some_and(|p| !p.name.is_empty()));
                    if !valid || *source == *id {
                        return Err("select a named source Dot".into());
                    }

                    let mut seen = std::collections::BTreeSet::new();
                    let mut stack = vec![*source];
                    while let Some(input) = stack.pop() {
                        if input == *id {
                            return Err("a portal cannot create a cycle".into());
                        }

                        if seen.insert(input)
                            && let Some(n) = graph.node(input)
                        {
                            stack.extend(n.inputs.iter().flatten().copied());
                        }
                    }
                }
                let node = graph.nodes.iter_mut().find(|n| n.id == *id && n.op == "passthrough").ok_or("select a function Dot")?;
                if source.is_some() || node.portal.as_deref().is_some_and(|p| p.linked) {
                    node.inputs.resize(1, None);
                    node.inputs[0] = *source;
                    node.portal.get_or_insert_with(Default::default).linked = source.is_some();
                }
            }
            Self::Value { id, value } => {
                let node = graph.nodes.iter_mut().find(|node| node.id == *id).ok_or("missing function node")?;
                if node.value.is_none() || node.missing.is_some() {
                    return Err("the operation has no editable value".into());
                }

                node.value = Some(value.clone());
            }
            Self::Output { id } => {
                let node = graph.node(*id).ok_or("missing output node")?;
                if !materialcraft_nodes::function::can_be_output(&node.op) {
                    return Err("Dot nodes cannot be function outputs".into());
                }

                graph.output = Some(*id);
            }
        }

        Ok(Json::Null)
    }

    pub(crate) fn merge_key(&self) -> Option<String> {
        match self {
            Self::Value { id, .. } => Some(format!("value:{id}")),
            Self::PortalName { id, .. } => Some(format!("portal-name:{id}")),
            _ => None,
        }
    }
}

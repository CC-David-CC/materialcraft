use crate::PatternPort;
use materialcraft_core::{PatternGraph, PatternNodeKind, Value};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum PatternEdit {
    Add {
        kind: PatternNodeKind,
        at: [f32; 2],
        #[serde(default)]
        snap: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connect: Option<PatternPort>,
    },
    Move {
        ids: Vec<u32>,
        by: [f32; 2],
        #[serde(default)]
        snap: bool,
    },
    Connect {
        parent: u32,
        slot: usize,
        child: u32,
    },
    Disconnect {
        node: u32,
        slot: Option<usize>,
    },
    Root {
        id: u32,
    },
    SelectImage {
        id: u32,
        index: u8,
    },
    Value {
        id: u32,
        parameter: String,
        value: Option<Value>,
    },
}

impl PatternEdit {
    pub(crate) fn apply(&self, graph: &mut PatternGraph, grid: u32) -> Result<Json, String> {
        match self {
            Self::Add { kind, at, snap, connect } => {
                let id = graph.add(*kind)?;
                if let Some(node) = graph.nodes.last_mut() {
                    node.position = crate::graph_grid::snap_position(*at, snap.then_some(grid));
                }

                match connect {
                    Some(PatternPort::Input { node }) => connect_slot(graph, id, 0, *node)?,
                    Some(PatternPort::Output { node, slot }) => connect_slot(graph, *node, *slot, id)?,
                    None => {}
                }
                return Ok(json!({"id": id}));
            }

            Self::Move { ids, by, snap } => {
                for id in ids {
                    if !graph.nodes.iter().any(|node| node.id == *id) {
                        return Err(format!("no FX-Map node {id}"));
                    }
                }

                for node in &mut graph.nodes {
                    if ids.contains(&node.id) {
                        node.position = crate::graph_grid::translate(node.position, *by, snap.then_some(grid));
                    }
                }
            }
            Self::Connect { parent, slot, child } => connect_slot(graph, *parent, *slot, *child)?,
            Self::Disconnect { node, slot } => {
                if let Some(slot) = slot {
                    let destination = graph
                        .nodes
                        .iter_mut()
                        .find(|candidate| candidate.id == *node)
                        .and_then(|node| node.children.get_mut(*slot))
                        .ok_or("invalid child slot")?;
                    *destination = None;
                } else {
                    for child in graph.nodes.iter_mut().flat_map(|node| &mut node.children) {
                        if *child == Some(*node) {
                            *child = None;
                        }
                    }
                }
            }
            Self::Root { id } => {
                if !graph.nodes.iter().any(|node| node.id == *id) {
                    return Err("missing root node".into());
                }

                graph.root = Some(*id);
            }
            Self::SelectImage { id, index } => {
                let node = graph.nodes.iter_mut().find(|node| node.id == *id).ok_or("missing FX-Map node")?;
                if node.kind != PatternNodeKind::Quadrant || matches!(node.parameters.get("imageindex"), Some(Value::Function(_))) {
                    return Err("select a quadrant with a literal image input".into());
                }

                // Zero means the embedded index on a packed type. Normalize the type when choosing slot zero explicitly
                if *index == 0 && matches!(node.parameters.get("patterntype"), Some(Value::Function(_))) {
                    return Err("A pattern type function can select its own image slot. Use a literal pattern type before selecting slot zero.".into());
                }
                if *index == 0
                    && node
                        .parameters
                        .get("patterntype")
                        .and_then(Value::as_i32)
                        .is_some_and(|kind| kind != 1 && materialcraft_nodes::pattern::image_pattern(kind))
                {
                    node.parameters.insert("patterntype".into(), Value::Int(1));
                }
                node.parameters.insert("imageindex".into(), Value::Int(i32::from(*index)));
            }
            Self::Value { id, parameter, value } => {
                let node = graph.nodes.iter_mut().find(|node| node.id == *id).ok_or("missing FX-Map node")?;
                let definition = materialcraft_nodes::pattern::definition(node.kind).ok_or("unknown FX-Map node")?;
                if !definition.params.iter().any(|candidate| candidate.id == parameter) {
                    return Err("unknown FX-Map parameter".into());
                }

                if let Some(value) = value {
                    if parameter == "imageindex" && !matches!(value, Value::Function(_) | Value::Int(0..=255)) {
                        return Err("image index must be between 0 and 255".into());
                    }
                    node.parameters.insert(parameter.clone(), value.clone());
                } else {
                    node.parameters.remove(parameter);
                }
            }
        }

        Ok(Json::Null)
    }

    pub(crate) fn merge_key(&self) -> Option<String> {
        match self {
            Self::Value { id, parameter, .. } => Some(format!("value:{id}:{parameter}")),
            _ => None,
        }
    }
}

fn connect_slot(graph: &mut PatternGraph, parent: u32, slot: usize, child: u32) -> Result<(), String> {
    if !graph.nodes.iter().any(|node| node.id == child) {
        return Err("missing child node".into());
    }

    let destination = graph.nodes.iter_mut().find(|node| node.id == parent).and_then(|node| node.children.get_mut(slot)).ok_or("invalid child slot")?;
    *destination = Some(child);
    Ok(())
}

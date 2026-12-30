use crate::aligned_node::{AlignedNode, NODE_CARD_SIDE, node_card_height};
use crate::commands::{CommandSpec, bad, has_graph, strp};
use crate::selection_target::SelectionTarget;
use crate::{Result, Session, cmd};
use materialcraft_core::{GraphIndex, PatternNodeKind, Value};
use serde_json::Value as Json;

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "graph.align",
        "Align nodes",
        [],
        None,
        "{mode: left|right|top|bottom|hcenter|vcenter|hdistribute|vdistribute|grid, ids?: required for Function/FX-Map, pattern?: owner node id, function?: FunctionGraphTarget, graph?: owning graph index, stack?: bool, with an align mode moves the nodes that would overlap once aligned apart}",
        has_graph,
        align
    )]
}

fn align(session: &mut Session, parameters: &Json) -> Result<Json> {
    let mode = strp(parameters, "mode").unwrap_or("left");
    let ids: Vec<u64> = parameters
        .get("ids")
        .and_then(Json::as_array)
        .map(|ids| ids.iter().filter_map(Json::as_u64).collect())
        .unwrap_or_else(|| session.selection.iter().map(|id| id.0).collect());
    let grid = session.grid_size;
    let stack = parameters.get("stack").and_then(Json::as_bool).unwrap_or(false);
    let target = SelectionTarget::resolve(session, parameters)?;
    if target.is_some() && parameters.get("ids").and_then(Json::as_array).is_none() {
        return Err(bad("graph.align", "ids are required for a Function Graph or FX-Map"));
    }

    match target {
        Some(SelectionTarget::Function(target)) => {
            let mut graph = target.current(session)?.clone();
            align_selected(
                graph
                    .nodes
                    .iter_mut()
                    .map(|node| AlignedNode {
                        id: u64::from(node.id),
                        dot: node.op == "passthrough",
                        height: node_card_height(materialcraft_nodes::function::input_identifiers(node).count(), 1),
                        position: &mut node.pos,
                    })
                    .collect(),
                &ids,
                mode,
                grid,
                stack,
            )?;
            crate::graph_validation::function(&graph).map_err(|error| bad("graph.align", error))?;
            session.edit("Align nodes", |session| target.replace(session, graph))?;
        }
        Some(SelectionTarget::Pattern(owner)) => {
            let mut graph = SelectionTarget::pattern(session, owner)?.clone();
            align_selected(
                graph
                    .nodes
                    .iter_mut()
                    .map(|node| AlignedNode {
                        id: u64::from(node.id),
                        dot: node.kind == PatternNodeKind::Dot,
                        height: NODE_CARD_SIDE,
                        position: &mut node.position,
                    })
                    .collect(),
                &ids,
                mode,
                grid,
                stack,
            )?;
            crate::graph_validation::pattern(&graph).map_err(|error| bad("graph.align", error))?;
            session.edit("Align nodes", |session| {
                session.graph_mut()?.node_mut(owner)?.params.insert("pattern".into(), Value::PatternGraph(Box::new(graph)));
                Ok(())
            })?;
        }
        None => {
            // Match the canvas's current instance interfaces and variable input banks
            let mut heights = std::collections::HashMap::new();
            if matches!(mode, "bottom" | "vcenter") || stack && matches!(mode, "left" | "right" | "hcenter") {
                let graph = session.graph()?;
                let index = GraphIndex::new(graph);
                let selected: std::collections::HashSet<_> = ids.iter().copied().collect();
                for node in graph.nodes.iter().filter(|node| selected.contains(&node.id.0)) {
                    let (mut inputs, mut outputs) = materialcraft_eval::ports_with_connections(&session.pkg, node, index.incoming(node.id).iter().copied());
                    if node.def == "graph_instance"
                        && let Some((_, source)) = session.pkg.instance_graph(node)
                    {
                        let values = crate::graph_visibility::GraphVisibility::new(source);
                        values.filter_instance_ports(node, &index, &mut inputs, &mut outputs, |port| {
                            values.instance_port_visible(session, node, port, !session.dirty)
                        });
                    }
                    heights.insert(node.id, node_card_height(inputs.len(), outputs.len()));
                }
            }

            session.edit("Align nodes", |session| {
                align_selected(
                    session
                        .graph_mut()?
                        .nodes
                        .iter_mut()
                        .map(|node| AlignedNode {
                            id: node.id.0,
                            dot: node.def == "dot",
                            height: heights.get(&node.id).copied().unwrap_or(NODE_CARD_SIDE),
                            position: &mut node.pos,
                        })
                        .collect(),
                    &ids,
                    mode,
                    grid,
                    stack,
                )
            })?;
        }
    }

    Ok(Json::Null)
}

fn align_selected(mut nodes: Vec<AlignedNode<'_>>, ids: &[u64], mode: &str, grid: u32, stack: bool) -> Result<()> {
    let present: std::collections::BTreeSet<_> = nodes.iter().map(|node| node.id).collect();
    if let Some(id) = ids.iter().find(|id| !present.contains(id)) {
        return Err(bad("graph.align", format!("no node {id}")));
    }

    let selected: std::collections::BTreeSet<_> = ids.iter().copied().collect();
    nodes.retain(|node| selected.contains(&node.id));
    if mode == "grid" {
        for node in nodes {
            *node.position = crate::graph_grid::snap_position(*node.position, Some(grid));
        }
        return Ok(());
    }

    let axis = align_positions(&mut nodes, mode)?;

    // Stack perpendicular to alignment because distribution already spaces the nodes
    if stack && !mode.ends_with("distribute") {
        crate::aligned_node::stack(&mut nodes, 1 - axis, grid);
    }

    Ok(())
}

/// Aligns or distributes the positions, and returns the axis they moved along.
fn align_positions(nodes: &mut [AlignedNode<'_>], mode: &str) -> Result<usize> {
    let axis = match mode {
        "left" | "right" | "hcenter" | "hdistribute" => 0,
        "top" | "bottom" | "vcenter" | "vdistribute" => 1,
        other => return Err(bad("graph.align", format!("unknown mode `{other}`"))),
    };

    if nodes.len() < 2 {
        return Ok(axis);
    }

    // Align the requested edge without changing the anchors of square cards and dots
    let offset = |height: f32| match mode {
        "bottom" => height - NODE_CARD_SIDE,
        "vcenter" => (height - NODE_CARD_SIDE) * 0.5,
        _ => 0.0,
    };
    let anchor = |node: &AlignedNode<'_>| node.position[axis] + offset(node.height);
    let minimum = nodes.iter().map(anchor).fold(f32::MAX, f32::min);
    let maximum = nodes.iter().map(anchor).fold(f32::MIN, f32::max);
    if mode.ends_with("distribute") {
        nodes.sort_by(|left, right| left.position[axis].total_cmp(&right.position[axis]));
        let step = (maximum - minimum) / (nodes.len() - 1) as f32;
        for (index, node) in nodes.iter_mut().enumerate() {
            node.position[axis] = minimum + step * index as f32;
        }
    } else {
        let value = match mode {
            "left" | "top" => minimum,
            "right" | "bottom" => maximum,
            _ => (minimum + maximum) * 0.5,
        };

        for node in nodes {
            node.position[axis] = value - offset(node.height);
        }
    }

    Ok(axis)
}

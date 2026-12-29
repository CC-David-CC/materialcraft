//! Maps the framework node graph's events onto commands.
//!
//! The graph reports a press, a drag start and a release once, in the pass that applies that input, so a second pass
//! in the frame brings no events and runs nothing again; the menus below are shown every pass, as `Menu::context` asks.

use craft_behavior::kurbo::Point;
use craft_behavior::{EditEvent, Selection, SelectionChange, SelectionModel as _};
use craft_ui::contract::{CollectionEvent, DropAt, DropPayload, LeadSource};
use craft_ui::graph::{NodeEvent, NodeGraphResponse, NodeId as GraphNodeId, PortRef, WireEvent};
use egui::{Pos2, Ui, Vec2, pos2};
use materialcraft_engine::core::NodeId;
use serde_json::json;
use std::collections::HashMap;

use super::editor_target::EditorTarget;
use super::node_search::SearchWire;
use super::{LibraryDrag, NODE_W, WireRef, wire_id};
use crate::MaterialCraftApp;
use crate::explorer::ExplorerTarget;
use crate::graph_drag_payload::GraphDragPayload;

/// The framework selection of the session's `selected` nodes: `NodeId(i)` is the node at position `i` of `nodes`, the
/// one list the pass builds from `graph.nodes`. The last selected node is the selection lead, the first the anchor.
pub(super) fn given_selection(selected: &[NodeId], rows: &HashMap<NodeId, usize>) -> Selection<GraphNodeId> {
    let items: Vec<GraphNodeId> = selected.iter().filter_map(|id| rows.get(id)).map(|&at| GraphNodeId::new(at as u32)).collect();
    let (lead, anchor) = (items.last().copied(), items.first().copied());
    Selection::new(items, lead, anchor)
}

/// Maps the events, calls `annotations::apply`, `context_menu::show`, `wire_actions::wire_menu` and the node search
/// open; `nodes` is the pass's node list the graph's `NodeId`s index.
pub(crate) fn apply(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    response: &NodeGraphResponse<()>,
    nodes: &[NodeId],
    rows: &HashMap<NodeId, usize>,
    drop: super::canvas::PortDrop,
) {
    let node = |id: &GraphNodeId| nodes.get(id.0 as usize).copied();
    let mut port_click = false;
    for event in &response.collection.events {
        match event {
            CollectionEvent::Selection { change, by, .. } => {
                select(app, nodes, rows, change.clone());
                // A click picks one node: plainly (`Set`) or with Ctrl (`Toggle`).
                let clicked = match change {
                    SelectionChange::Set(keys) if keys.len() == 1 => keys.first(),
                    SelectionChange::Toggle(key) => Some(key),
                    _ => None,
                };
                if *by == LeadSource::Pointer
                    && let Some(id) = clicked.and_then(node)
                {
                    clicked_node(app, id);
                }
            }
            CollectionEvent::Picked { key, .. } => {
                if let Some(id) = node(key) {
                    clicked_node(app, id);
                }
            }
            CollectionEvent::Move(edit) => moved(app, edit),
            CollectionEvent::Activate(id) => {
                if let Some(id) = node(id) {
                    activate(app, id);
                }
            }
            CollectionEvent::EmptyActivated { at, .. } => {
                let at = to_graph(app, *at);
                super::search::open(app, EditorTarget::Material, at, None);
            }
            CollectionEvent::ContextMenu(request) => menu_at(app, request.at),
            CollectionEvent::EmptyContextMenu { at, .. } => menu_at(app, *at),
            CollectionEvent::Dropped { at: DropAt::Spot { at, .. }, payload, .. } => dropped(app, *at, payload),
            CollectionEvent::Item(id, event) => {
                port_click |= matches!(event, NodeEvent::Clicked { port: Some(_), .. });
                if let Some(id) = node(id) {
                    item(app, ui.ctx(), nodes, id, event, drop);
                }
            }
            _ => {}
        }
    }
    for event in &response.wires {
        wire(app, *event);
    }
    let platform = craft_ui::runtime::windows::os_of(ui.ctx());
    // Only a click on the canvas can insert a dot. Avoid hit testing the wires on idle frames.
    if !port_click
        && response.wires.is_empty()
        && let Some(pos) = ui.input(|i| {
            i.pointer.interact_pos().filter(|_| {
                i.pointer.primary_clicked()
                    && crate::gesture::Gesture::Dot.matches(
                        &app.ui.prefs,
                        platform,
                        app.pointer_press.graph_input(craft_keymap::Mods::from_egui(&i.modifiers, platform)),
                    )
            })
        })
        && response.collection.response.contains_pointer()
        && !app.graph.hits_port(pos)
        && !app.graph.rects.iter().any(|(_, rect)| rect.contains(pos))
        && !app.graph.frames.iter().chain(&app.graph.comments).chain(&app.graph.pins).any(|(_, rect)| rect.contains(pos))
        && let Some((wire, _)) =
            app.graph.wires.iter().find(|(_, curve)| super::graph_view::crosses(*curve, egui::Rect::from_center_size(pos, Vec2::splat(6.0))))
    {
        insert_dot(app, wire.clone(), to_graph(app, pos));
    }
    super::annotations::apply(app, &response.annotations);

    match app.graph.menu_wire.clone() {
        Some(wire) => {
            let at = app.graph.menu_at;
            super::wire_actions::wire_menu(app, ui, &response.collection.response, &wire, at, &app.graph.selected_wire_refs(), None);
        }
        None => super::context_menu::show(app, ui, response, nodes),
    }
}

/// Applies a selection change to the session's nodes, as the replaced dispatch wrote them (`input.rs:75, :130`).
fn select(app: &mut MaterialCraftApp, nodes: &[NodeId], rows: &HashMap<NodeId, usize>, change: SelectionChange<GraphNodeId>) {
    let mut selection = given_selection(&app.session.selection, rows);
    selection.apply(change);
    app.session.selection = selection.items.iter().filter_map(|id| nodes.get(id.0 as usize).copied()).collect();
    app.graph.inspected_node = super::node_selection::inspected(&app.session.selection, app.graph.inspected_node);
}

/// The node move: its preview offset while it runs, one `graph.node.move` when it commits past half a unit
/// (`input.rs:123-126`), nothing when it is cancelled.
fn moved(app: &mut MaterialCraftApp, edit: &EditEvent<Vec2>) {
    match edit {
        EditEvent::Begin { .. } => app.graph.node_move = Some(Vec2::ZERO),
        EditEvent::Update { value, .. } => app.graph.node_move = Some(*value),
        EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => {
            app.graph.node_move = None;
            if after.length() > 0.5 {
                app.run("graph.node.move", json!({"by": [after.x, after.y], "snapToGrid": app.ui.prefs.snap_to_grid && !app.graph.free_move}));
            }
        }
        EditEvent::Cancel { .. } => app.graph.node_move = None,
        _ => {}
    }
}

/// A click on a node's body shows it in the 2D view; a click on the node already shown, or one that deselected it,
/// keeps the current preview.
fn clicked_node(app: &mut MaterialCraftApp, id: NodeId) {
    if app.session.selection.contains(&id) && app.session.view2d.node != Some(id) {
        preview_first(app, id);
    }
}

fn preview_first(app: &mut MaterialCraftApp, id: NodeId) {
    let slot = if app.session.graph().ok().and_then(|graph| graph.node(id).ok()).is_some_and(|node| node.def == "graph_instance") {
        let Some((slot, _)) = super::visible_node_outputs(app, id).next() else { return };
        slot
    } else {
        0
    };
    app.run("view.2d", json!({"node": id.0, "port": slot}));
}

/// A double click on a node previews its first output; an embedded graph opens only through its own edit action.
fn activate(app: &mut MaterialCraftApp, id: NodeId) {
    if app.session.graph().ok().and_then(|graph| graph.node(id).ok()).is_some_and(|node| node.def != "graph_instance") {
        app.run("view.2d", json!({"node": id.0, "port": 0}));
    }
}

/// The graph point of a menu opened at the screen point `at`, for the rows that add there; a node's or the canvas's
/// menu is no wire's.
fn menu_at(app: &mut MaterialCraftApp, at: Pos2) {
    app.graph.menu_at = to_graph(app, at);
    app.graph.menu_wire = None;
}

/// What a node reported: a wire made, let go or detached, and clicks on its body and its ports.
fn item(app: &mut MaterialCraftApp, ctx: &egui::Context, nodes: &[NodeId], id: NodeId, event: &NodeEvent<()>, drop: super::canvas::PortDrop) {
    match event {
        _ if let Some((from, to, detached)) = drop.resolve(event) => {
            // The graph orders the ends (output first), a reverse wire's included.
            let (Some((from, true)), Some((to, false))) = (port_ref(app, nodes, from), port_ref(app, nodes, to)) else { return };
            let mut params = json!({"from": from.0.0, "fromPort": from.1, "to": to.0.0, "toPort": to.1});
            if !app.graph.branch
                && let Some((node, port)) = detached.and_then(|wire| wire_ref(app, wire))
            {
                params["detach"] = json!({"to": node.0, "toPort": port});
            }
            app.run("graph.connect", params);
        }
        NodeEvent::WireEnded { from, detached, loose: Some(at), refused, .. } => match detached.and_then(|wire| wire_ref(app, wire)) {
            Some(_) if app.graph.branch => {}
            Some((node, port)) => {
                app.run("graph.disconnect", json!({"to": node.0, "toPort": port}));
            }
            None => loose_end(app, nodes, *from, *at, refused.is_some()),
        },
        NodeEvent::Clicked { port: Some(index), mods, .. }
            if crate::gesture::Gesture::Disconnect.matches(&app.ui.prefs, craft_ui::runtime::windows::os_of(ctx), app.pointer_press.graph_input(*mods)) =>
        {
            let Some((port, output)) = port(app, id, *index) else { return };
            let Ok(graph) = app.session.graph() else { return };
            let links: Vec<_> = graph
                .connections
                .iter()
                .filter(|link| if output { link.from == id && link.from_port == port } else { link.to == id && link.to_port == port })
                .map(|link| (link.to, link.to_port.clone()))
                .collect();
            if !links.is_empty() && super::wire_actions::delete_selection(app, "graph.wire.delete", json!({}), &links) {
                app.graph.selected_wires = Selection::default();
            }
        }
        NodeEvent::Clicked { port: None, mods, .. }
            if crate::gesture::Gesture::Preview.matches(&app.ui.prefs, craft_ui::runtime::windows::os_of(ctx), app.pointer_press.graph_input(*mods)) =>
        {
            preview_first(app, id);
        }
        NodeEvent::Clicked { port: Some(index), .. } => {
            let Some((port, true)) = port(app, id, *index) else { return };
            let index = app.session.output_ports(id).iter().position(|output| *output == port).unwrap_or(0);
            app.run("view.2d", json!({"node": id.0, "port": index}));
        }
        _ => {}
    }
}

/// A wire let go where no port took it: from an output, the node search for a node it feeds; from an input (a
/// reverse wire), the search for a node whose output feeds it, unless it was released over a port that `refused` it.
/// Both only inside the canvas and with the preference on.
fn loose_end(app: &mut MaterialCraftApp, nodes: &[NodeId], from: PortRef, at: Pos2, refused: bool) {
    let Some((end, output)) = port_ref(app, nodes, from) else { return };
    let screen = to_screen(app, at);
    if !app.ui.prefs.wire_drop_opens_node_search || !app.graph.view.contains(screen) {
        return;
    }
    let wire = if output {
        SearchWire::From(end)
    } else if !refused {
        SearchWire::To(end)
    } else {
        return;
    };
    super::search::open(app, EditorTarget::Material, at, Some(wire));
}

/// What a wire reported: a double click and a pull insert a reroute dot, a secondary press opens the wire's menu.
fn wire(app: &mut MaterialCraftApp, event: WireEvent) {
    match event {
        WireEvent::DoubleClicked { wire, at, .. } | WireEvent::Pulled { wire, at, .. } => {
            // `graph.wire.insertDot` selects the dot it adds (`wire_cmds.rs:134`), so the pull's move carries it.
            if let Some(wire) = wire_ref(app, wire) {
                insert_dot(app, wire, at);
            }
        }
        WireEvent::ContextMenu { wire, at, .. } => {
            app.graph.menu_wire = wire_ref(app, wire);
            app.graph.menu_at = to_graph(app, at);
        }
        _ => {}
    }
}

fn insert_dot(app: &mut MaterialCraftApp, wire: WireRef, at: Pos2) {
    if app.run("graph.wire.insertDot", json!({"to": wire.0.0, "toPort": wire.1, "at": [at.x, at.y]})).is_some() {
        app.graph.selected_wires = Selection::default();
    }
}

/// A drop from the Explorer or the library at the graph point `at`: the dropped item's card lands with its top
/// centre near the point.
fn dropped(app: &mut MaterialCraftApp, at: Pos2, payload: &DropPayload) {
    let corner = [at.x - NODE_W * 0.5, at.y - 20.0];
    if let Some(graph) = payload.get::<GraphDragPayload>() {
        app.run("graph.instance.add", json!({"document": graph.document, "graph": graph.name, "at": corner}));
    } else if let Some(ExplorerTarget::Resource { document, name }) = payload.get::<ExplorerTarget>() {
        if app.run("graph.resource.add", json!({"document": document, "resource": name, "at": corner})).is_some() {
            app.clear_inspection();
        }
    } else if let Some(entry) = payload.get::<LibraryDrag>() {
        app.run("library.add", json!({"entry": entry.0, "at": corner, "snapToGrid": app.ui.prefs.snap_to_grid}));
    }
}

/// Port `index` of `node` and whether it is an output, from the ports the canvas published this pass, which list
/// each node's inputs and then its outputs: the index scheme of the node's kind. Node 7 with inputs `a`, `b` and
/// output `o` publishes `a`, `b`, `o`, so index 2 is `o`, an output.
fn port(app: &MaterialCraftApp, node: NodeId, index: usize) -> Option<(String, bool)> {
    app.graph.ports.iter().filter(|hit| hit.node == node).nth(index).map(|hit| (hit.port.clone(), hit.output))
}

/// The node and port id `at` names, through the pass's node list, and whether the port is an output.
fn port_ref(app: &MaterialCraftApp, nodes: &[NodeId], at: PortRef) -> Option<(WireRef, bool)> {
    let node = nodes.get(at.node.0 as usize).copied()?;
    port(app, node, at.port).map(|(port, output)| ((node, port), output))
}

/// The wire of id `id` among the wires the canvas published this pass.
fn wire_ref(app: &MaterialCraftApp, id: u64) -> Option<WireRef> {
    app.graph.wires.iter().map(|(wire, _)| wire).find(|wire| wire_id(wire) == id).cloned()
}

/// The graph point under the screen point `at`, through the view the canvas showed this pass.
fn to_graph(app: &MaterialCraftApp, at: Pos2) -> Pos2 {
    let point = app.ui.graph_camera.view(app.graph.view).to_doc(at);
    pos2(point.x as f32, point.y as f32)
}

/// The screen point of the graph point `at`, through the view the canvas showed this pass.
fn to_screen(app: &MaterialCraftApp, at: Pos2) -> Pos2 {
    app.ui.graph_camera.view(app.graph.view).to_screen(Point::new(f64::from(at.x), f64::from(at.y)))
}

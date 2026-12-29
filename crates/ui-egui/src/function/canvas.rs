//! The Function editor's canvas: the framework node graph on an unbounded canvas, and the mapping of its events onto
//! Function edits.

mod overview;
pub(crate) use overview::Overview;

use super::function_editor::{FunctionWire, wires};
use super::library::FunctionLibraryDrag;
use super::node_kind::FunctionKind;
use super::{FunctionEditor, FunctionTarget};
use crate::MaterialCraftApp;
use crate::graph::annotations;
use crate::graph::canvas::{CardPaint, PortDrop, PortHover, card_edge_fade};
use crate::graph::editor_target::EditorTarget;
use crate::graph::node_search::SearchWire;
use crate::graph::search::{self, SearchEditor};
use crate::graph::{GraphView, NODE_W, PortHit, WireRef, wire_id};
use craft_behavior::canvas::CanvasView;
use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_behavior::value::EditEvent;
use craft_behavior::{Selection, SelectionModel as _};
use craft_ui::canvas::{Canvas, ViewTarget, canvas_space};
use craft_ui::contract::{Bind, CollectionEvent, DropAt, DropKind, DropPayload, DropPlace, Props as _, ShowCollection as _, ShowContainer as _};
use craft_ui::graph::{AnnotationEvent, Node, NodeEvent, NodeGraph, NodeId, NodeKind, PortRef, PortSide, Wire, WireEvent, wire_controls};
use craft_ui::runtime::env::with_env;
use egui::{Pos2, Rect, Ui, Vec2, pos2, vec2};
use materialcraft_engine::FunctionEdit;
use materialcraft_engine::core::NodeId as GraphNodeId;
use serde_json::json;
use std::collections::{HashMap, HashSet};

/// How far above a frame a fit reaches, so the frame's title shows.
const FRAME_TITLE: f32 = 32.0;

/// The engine id of Function node `id`, which the published rects and ports carry.
fn graph_id(id: u32) -> GraphNodeId {
    GraphNodeId(u64::from(id))
}

fn doc_rect(rect: Rect) -> DocRect {
    DocRect::new(f64::from(rect.min.x), f64::from(rect.min.y), f64::from(rect.max.x), f64::from(rect.max.y))
}

/// Screen point `at` in graph units.
pub(super) fn to_graph(view: &CanvasView, at: Pos2) -> Pos2 {
    let at = view.to_doc(at);
    pos2(at.x as f32, at.y as f32)
}

/// Graph point `at` on screen.
fn to_screen(view: &CanvasView, at: Pos2) -> Pos2 {
    view.to_screen(Point::new(f64::from(at.x), f64::from(at.y)))
}

/// The editor's selection as the graph's: `NodeId(i)` is `ids[i]`, the last pick is the selection lead.
fn given_selection(selection: &[u32], positions: &HashMap<u32, usize>) -> Selection<NodeId> {
    let items: Vec<NodeId> = selection.iter().filter_map(|id| positions.get(id)).map(|&at| NodeId::new(at as u32)).collect();
    let lead = items.last().copied();
    Selection::new(items, lead, lead)
}

/// The graph's selection as the editor's Function ids.
fn picked(selection: &Selection<NodeId>, ids: &[u32]) -> Vec<u32> {
    selection.items.iter().filter_map(|node| ids.get(node.0 as usize)).copied().collect()
}

/// The canvas of the open Function graph. Every event comes from the input its own pass applied: the framework reports
/// a press, a drag start and a release once, in the pass that took that input, and the given selection is rebuilt
/// from `editor.selection` each pass, so a second pass in a frame applies nothing again.
pub(super) fn canvas(app: &mut MaterialCraftApp, editor: &mut FunctionEditor, ui: &mut Ui, properties: Option<GraphNodeId>) {
    // Share the snapshot so event handlers can edit without a deep copy
    let Some(target) = editor.command_target().filter(|_| editor.graph == app.session.graph) else { return };
    let Ok(document) = app.session.graph().cloned() else { return };
    let Ok(graph) = target.in_graph(&document) else { return };

    let shown_key = crate::graph::shown_key(app, &ui.ctx().clone());
    let snap = app.ui.prefs.snap_to_grid && !app.graph.free_move;
    let snap_grid = app.session.snap_grid(snap);

    // The drawn grid is the one nodes snap to
    let step = f64::from(app.session.grid_size);
    let viewport = ui.available_rect_before_wrap();
    let pixels_per_point = ui.ctx().pixels_per_point();

    // Canvas indices must agree across cards, wires, menus and selection
    let ids: Vec<u32> = graph.nodes.iter().map(|node| node.id).collect();
    let positions: HashMap<u32, usize> = ids.iter().enumerate().rev().map(|(at, id)| (*id, at)).collect();
    let index = |id: u32| positions.get(&id).map(|at| NodeId::new(*at as u32));

    // Remove stale selections before mapping them to canvas indices
    editor.selection.retain(|id| positions.contains_key(id));
    let live: Vec<FunctionWire> = wires(graph).collect();
    let live_ids: Vec<u64> = live.iter().map(|wire| wire_id(&wire.wire)).collect();
    let selection = &mut editor.selected_wires;
    if !selection.items.is_empty() || selection.lead.is_some() || selection.anchor.is_some() {
        let live_set: HashSet<_> = live_ids.iter().copied().collect();
        selection.items.retain(|id| live_set.contains(id));
        let gone = |key: Option<u64>| key.is_some_and(|key| !live_set.contains(&key));
        if gone(selection.lead) || gone(selection.anchor) {
            let items = std::mem::take(&mut selection.items);
            let lead = items.last().copied();
            let anchor = items.first().copied();
            *selection = Selection::new(items, lead, anchor);
        }
    }

    if app.ui.frame_all {
        editor.queued.push(craft_ui::canvas::ViewRequest::Place(craft_ui::canvas::ViewCommands::FitOnScreen));
    }

    app.ui.frame_all = false;

    let selected: HashSet<_> = editor.selection.iter().copied().collect();
    let layers = annotations::layers(app);
    let (backdrops, notes) = (layers.backdrops(), layers.notes());
    let carried = layers.carried().map(|(contents, by)| (contents.function_nodes.iter().copied().collect::<HashSet<_>>(), by));

    // Preview the snapped move only after the drag starts
    let moving = app.graph.drag_offset(ui.ctx(), &editor.view);
    let cards: Vec<FunctionKind<'_>> = graph.nodes.iter().map(|node| FunctionKind::new(node, graph.output == Some(node.id))).collect();
    let rects: Vec<Rect> = graph
        .nodes
        .iter()
        .zip(&cards)
        .map(|(node, card)| {
            let mut pos = node.pos;
            if let Some(by) = moving
                && selected.contains(&node.id)
            {
                pos = materialcraft_engine::graph_grid::translate(pos, by.into(), snap_grid);
            }

            let rect = card.rect(pos);
            match &carried {
                Some((nodes, by)) if nodes.contains(&node.id) => rect.translate(*by),
                _ => rect,
            }
        })
        .collect();
    let graph_wires: Vec<Wire> = live
        .iter()
        .zip(&live_ids)
        .filter_map(|(wire, id)| {
            let from = index(wire.from)?;
            let source = cards.get(from.0 as usize)?;
            Some(Wire::new(*id, PortRef::new(from, source.output_port()), PortRef::new(index(wire.to)?, wire.input)))
        })
        .collect();

    // Include frame titles when fitting the entire graph
    let frames: Vec<Rect> = app
        .graph
        .annotation_target
        .items(&app.session)
        .map(|items| {
            items
                .frames
                .iter()
                .map(|frame| Rect::from_min_size(pos2(frame.rect[0], frame.rect[1] - FRAME_TITLE), vec2(frame.rect[2], frame.rect[3] + FRAME_TITLE)))
                .collect()
        })
        .unwrap_or_default();
    let all = rects.iter().chain(&frames).fold(Rect::NOTHING, |all, rect| all.union(*rect));
    let extent = doc_rect(if all.is_positive() { all } else { Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0)) });
    let chosen =
        rects.iter().zip(&ids).filter(|(_, id)| editor.selection.is_empty() || selected.contains(id)).fold(Rect::NOTHING, |all, (rect, _)| all.union(*rect));
    let chosen = chosen.is_positive().then(|| doc_rect(chosen));
    let layer_bounds = || chosen;

    let given = given_selection(&editor.selection, &positions);
    let queued = std::mem::take(&mut editor.queued);
    let navigation = crate::canvas_navigation::graph_navigation(ui.ctx(), app.ui.prefs.invert_zoom);

    // Information > Display connector name, as in the material graph
    let show_names = app.ui.prefs.display_connector_names;

    // Only capture Tab over the canvas when node search is enabled
    let tab_search = app.ui.prefs.tab_opens_node_search && crate::graph::pointer_over_canvas(app, ui.ctx());
    let source = crate::graph::CanvasNodes(ids.len());
    let annotation = layers.selected;
    let start_view = crate::state::graph_view(editor.view);
    let wire_selection = &mut editor.selected_wires;
    let mut shown = None;

    // Scope graph keys to the focused canvas and its node graph
    let theme = crate::appearance::graph_theme(ui, &app.ui.prefs);
    let _ = craft_ui::layout_components::Stack::new().fill().theme(theme).command_scope(crate::commands::GRAPH_SCOPE).show(ui, |ui, _| {
        shown = Some(with_env(
            ui,
            |scope| {
                scope.values.set(crate::state::graph_zoom(pixels_per_point, viewport));
            },
            |ui| {
                Canvas::new(crate::i18n::tr("Function Graph"))
                    .document(ViewTarget::unbounded(extent).fit_ceiling(1.5 * f64::from(pixels_per_point)))
                    .layer_bounds(&layer_bounds)
                    .queued(&queued)
                    .navigation(navigation)
                    .focus_on_show(shown_key)
                    .keeps_tab(tab_search)
                    .ground(crate::graph::canvas::ground(ui))
                    .view(start_view)
                    .show(ui, |ui, body| {
                        let space = canvas_space(&body.env)?;
                        let kinds: Vec<&dyn NodeKind<()>> = cards.iter().map(|kind| kind as &dyn NodeKind<()>).collect();
                        let env = craft_ui::runtime::env::Env::of(ui);
                        let label_ctx = ui.ctx().clone();
                        let label_style = craft_ui::style::StyleCx::of_env(&label_ctx, &env);
                        crate::graph::CardFace::match_dot_ports(&kinds, &graph_wires, &label_style, |row| &cards[row].face, &[]);
                        let mut hover = PortHover::at_pointer(ui, &space.view, &rects, &kinds, &[]);
                        let title_size = crate::graph::title_size(&label_style, space.view.zoom as f32, false);
                        let mut pending_wires = None;
                        let mut nodes = NodeGraph::new(&rects, &kinds, &graph_wires)
                            .label(crate::i18n::tr("Function nodes"))
                            .command_scope(crate::graph::editor_target::EditorTarget::Function.node_scope())
                            .space(craft_ui::contract::SpaceAction::None)
                            .keeps_tab(tab_search)
                            .allow_empty(true)
                            .selection(Bind::given(given.clone()))
                            .wire_selection(app.graph.bind_wires(ui, wire_selection, &mut pending_wires))
                            .port_labels(craft_ui::graph::PortLabels::Hidden)
                            .backdrops(&backdrops)
                            .notes(&notes)
                            .annotation_selection(Bind::given(annotation))
                            .takes_drop(DropKind::new::<FunctionLibraryDrag>(DropPlace::Spot, |_, _| true))
                            .takes_drop(DropKind::new::<crate::graph_drag_payload::GraphDragPayload>(DropPlace::Spot, |_, _| true))
                            .takes_drop(DropKind::new::<crate::graph::LibraryDrag>(DropPlace::Spot, |_, _| true));
                        nodes = nodes.zoom(crate::state::graph_transform(&space.view));
                        let mut paint = CardPaint::new(crate::appearance::is_graphite(&env));
                        let frame_owns_press = app.graph.frame_owns_press();
                        let fade = card_edge_fade(app, &label_ctx, &env);
                        let stable = notes.is_empty()
                            && backdrops.is_empty()
                            && app.graph.filter.matches().is_none()
                            && moving.is_none()
                            && carried.is_none()
                            && app.graph.same_function_view(&document, &target, crate::state::graph_view(space.view), &rects);
                        if !stable {
                            app.graph.overview = None;
                        }
                        let waking = app.graph.overview.as_mut().and_then(|cache| cache.waking_row(ui, &rects));
                        let mut overview = if stable {
                            Overview::begin(&mut app.graph.overview, ui, space.view, env.tokens.key(), &rects, |at| selected.contains(&ids[at]))
                        } else {
                            None
                        };
                        if let Some(pass) = &mut overview {
                            if let Some(layout) = pass.layout.take() {
                                nodes = nodes.row_layout(layout);
                            }
                            for (at, rect) in pass.skipped() {
                                paint.add(rect, &cards[at]);
                            }
                        }
                        let mut response = nodes.show_items(ui, &source, &mut |key, item| {
                            let kind = &cards[key.0 as usize];
                            paint.add(item.rect, kind);
                            let over = hover.over(key.0 as usize, item.row.pointer_over || waking == Some(key.0 as usize));
                            let edge = fade(u64::from(ids[key.0 as usize]), over, item.row.selected);
                            if over && show_names {
                                hover.card(&space.view, rects[key.0 as usize], kind, &label_style, false);
                            }
                            if let Some(pass) = &mut overview {
                                pass.row(
                                    &label_ctx,
                                    key.0 as usize,
                                    edge.alpha == 0.0 && !over && !item.row.selected && !item.row.lead && !item.row.hovered && !item.row.pointer_over,
                                );
                            }
                            kind.face.prepare(over, item.row.selected, false, title_size, edge);
                            Node::new(*key, kind)
                        });
                        let radius = crate::graph::port_radius(&label_style);
                        let drop = PortDrop::at_release(ui.ctx(), &response, &space.view, &rects, &kinds, radius);
                        if let Some(pass) = &mut overview {
                            pass.flush(&label_ctx, usize::MAX);
                        }
                        paint.finish(ui, space.view.rect, radius, frame_owns_press);
                        if let Some(pass) = overview {
                            pass.finish(&label_ctx, &rects);
                        }
                        crate::graph::node_fade::fade_unmatched(
                            ui,
                            response.collection.response.rect.min.to_vec2(),
                            app.graph.filter.matches(),
                            ids.iter().copied().map(graph_id),
                            &rects,
                            &kinds,
                            &graph_wires,
                        );

                        crate::graph::canvas::grid(ui, body.rect, &space, step, false);
                        let origin = response.collection.response.rect.min.to_vec2();
                        app.graph.pointed_title = annotations::style_text(ui, origin, &backdrops, &notes, layers.selected());
                        app.graph.route_node_input(&mut response, &space.view, snap_grid, &rects, &kinds, &given);
                        app.graph.apply_wire_press(wire_selection, pending_wires);
                        layers.style_frames(app, ui, origin);
                        Some((response, space.view, hover, drop, radius))
                    })
            },
        ));
    });
    let Some(shown) = shown else {
        finish(app, editor);
        return;
    };

    editor.view = crate::state::graph_view(shown.output.view.unwrap_or(start_view));
    let Some(Some((response, view, hover, drop, radius))) = shown.inner else {
        finish(app, editor);
        return;
    };

    let inspected = crate::graph::node_selection::inspected(&editor.selection, editor.inspected_node);
    super::warning_banner::show(app, ui, view.rect, &document, &target, graph, inspected);
    let swept = app.graph.screen_marquee(ui.ctx(), editor.view.zoom, editor.selection.iter().copied().map(graph_id), &mut editor.selected_wires);
    let pick = crate::graph::node_selection::marquee(swept.as_ref(), editor.selection.iter().copied().map(graph_id));
    crate::graph::node_selection::inspect_pick(app, &response.collection.events, &given, pick);
    app.graph.port_radius = radius * view.zoom as f32;
    hover.paint(ui, view.rect);
    let wire_of = |id: u64| live.iter().zip(&live_ids).find(|(_, live)| **live == id).map(|(wire, _)| wire.wire.clone());
    let mut selection = given;
    for event in &response.collection.events {
        match event {
            CollectionEvent::Selection { change, .. } => {
                selection.apply(change.clone());
                editor.selection = picked(&selection, &ids);
            }
            CollectionEvent::Move(edit) => moved(app, editor, edit, snap),
            CollectionEvent::Item(_, event) if let Some((from, to, detached)) = drop.resolve(event) => {
                let (Some(&from), Some(&to_id)) = (ids.get(from.node.0 as usize), ids.get(to.node.0 as usize)) else { continue };

                // The drop target already rejects self-links
                if !app.graph.branch
                    && let Some(wire) = detached.and_then(wire_of)
                {
                    disconnect(app, editor, &[wire]);
                }
                editor.edit(app, FunctionEdit::Connect { from, to: to_id, input: to.port }, false);
            }
            CollectionEvent::Item(key, event) => match event {
                NodeEvent::WireEnded { op: None, from, detached, loose, .. } => {
                    if !app.graph.branch
                        && let Some(wire) = detached.and_then(wire_of)
                    {
                        disconnect(app, editor, &[wire]);
                    }

                    // A refused port ends the drag without opening node search
                    if let Some(at) = loose
                        && app.ui.prefs.wire_drop_opens_node_search
                        && response.collection.response.rect.contains(to_screen(&view, *at))
                        && let (Some(&id), Some(card)) = (ids.get(from.node.0 as usize), cards.get(from.node.0 as usize))
                    {
                        let wire = if from.port == card.output_port() {
                            SearchWire::From((graph_id(id), "output".to_owned()))
                        } else {
                            SearchWire::To((graph_id(id), from.port.to_string()))
                        };
                        search::open(app, EditorTarget::Function, *at, Some(wire));
                    }
                }
                NodeEvent::Clicked { port: Some(port), mods, .. }
                    if crate::gesture::Gesture::Disconnect.matches(
                        &app.ui.prefs,
                        craft_ui::runtime::windows::os_of(ui.ctx()),
                        app.pointer_press.graph_input(*mods),
                    ) =>
                {
                    let (Some(&id), Some(card)) = (ids.get(key.0 as usize), cards.get(key.0 as usize)) else { continue };
                    let output = *port == card.output_port();
                    let links: Vec<_> = live
                        .iter()
                        .filter(|wire| if output { wire.from == id } else { wire.to == id && wire.input == *port })
                        .map(|wire| wire.wire.clone())
                        .collect();
                    if !links.is_empty() {
                        disconnect(app, editor, &links);
                    }
                }
                _ => {}
            },
            CollectionEvent::Dropped { at: DropAt::Spot { at, .. }, payload, .. } => dropped(app, editor, payload, *at, app.ui.prefs.snap_to_grid),
            CollectionEvent::EmptyActivated { at, .. } => {
                editor.menu_at = to_graph(&view, *at);
                search::open(app, EditorTarget::Function, editor.menu_at, None);
            }
            CollectionEvent::EmptyContextMenu { at, .. } => editor.open_menu(&view, *at, None),
            CollectionEvent::ContextMenu(request) => editor.open_menu(&view, request.pointer.unwrap_or(request.at), ids.get(request.key.0 as usize).copied()),
            _ => {}
        }
    }

    for event in &response.wires {
        if let WireEvent::ContextMenu { wire, at, .. } = *event
            && let Some(wire) = wire_of(wire)
        {
            editor.menu_at = to_graph(&view, at);
            editor.menu_anchor = None;
            editor.menu_wire = Some(wire);
        }
    }

    // Keep drawing the link menu after its one-shot opening event
    if let Some(wire) = &editor.menu_wire
        && let Some(target) = editor.command_target()
    {
        let target = materialcraft_engine::SelectionTarget::Function(target);
        crate::graph::wire_actions::wire_menu(app, ui, &response.collection.response, wire, editor.menu_at, &editor.selected_wire_refs(app), Some(&target));
    }

    annotations::apply(app, &response.annotations);
    for event in &response.annotations {
        match event {
            // Picking an annotation clears both node and wire selections
            AnnotationEvent::Selected(Some(_)) => {
                editor.selection.clear();
                editor.selected_wires = Selection::default();
            }
            AnnotationEvent::ContextMenu { at, .. } => editor.open_menu(&view, *at, None),
            _ => {}
        }
    }

    // Publish the painted snapshot even if an event already changed the document
    let camera = crate::state::graph_view(view);
    app.graph.view = response.collection.response.rect;
    (app.graph.frames, app.graph.comments, app.graph.pins) = annotations::screen_rects(&response.annotation_rects);
    app.graph.publish_function(&document, target, camera, rects, |canvas, rects| {
        publish_geometry(canvas, &cards, &positions, &ids, rects, &live, &camera);
    });
    crate::graph::canvas::view_indicators::paint_editor(app, ui, &view, &response, properties, &cards);
    let pins = layers.show_pins(app, ui, &view, false);
    if pins.picked {
        editor.selection.clear();
        editor.selected_wires = Selection::default();
    }
    if let Some(at) = pins.menu {
        editor.open_menu(&view, at, None);
    }
    if let Some((selected, wires)) = swept {
        editor.selection = selected.into_iter().filter_map(|id| u32::try_from(id.0).ok()).collect();
        editor.selected_wires = wires;
    }
    search::show(app, ui, SearchEditor::Function(editor));
    super::context_menu::show(app, editor, ui, &response);
    finish(app, editor);
}

/// A node move: the update previews the offset, the commit moves the selection by it; a press with no drag moves
/// nothing, as the offset stays under half a unit.
fn moved(app: &mut MaterialCraftApp, editor: &mut FunctionEditor, edit: &EditEvent<Vec2>, snap: bool) {
    match edit {
        EditEvent::Update { value, .. } => app.graph.node_move = Some(*value),
        EditEvent::Commit { after: by, .. } | EditEvent::Set { after: by, .. } => {
            app.graph.node_move = None;
            if by.length() > 0.5 && !editor.selection.is_empty() {
                editor.edit(app, FunctionEdit::Move { ids: editor.selection.clone(), by: (*by).into(), snap }, false);
            }
        }
        EditEvent::Cancel { .. } => app.graph.node_move = None,
        _ => {}
    }
}

/// Disconnect the links at one port in one edit.
fn disconnect(app: &mut MaterialCraftApp, editor: &FunctionEditor, wires: &[WireRef]) {
    let target = editor.command_target().map(materialcraft_engine::SelectionTarget::Function);
    let mut selected = Selection::default();
    crate::graph::wire_actions::edit(app, wires, &mut selected, target, "graph.wire.delete");
}

/// A drop from outside the canvas at graph point `at`: a library function or operation, a graph from the Explorer as
/// an instance, or a library entry. The new node is selected.
fn dropped(app: &mut MaterialCraftApp, editor: &mut FunctionEditor, payload: &DropPayload, at: Pos2, snap: bool) {
    let corner = [at.x - NODE_W * 0.5, at.y - 20.0];
    let new_id = |result: &serde_json::Value| result.get("id").and_then(serde_json::Value::as_u64).and_then(|id| u32::try_from(id).ok());
    if let Some(entry) = payload.get::<FunctionLibraryDrag>() {
        super::library::insert(app, editor, entry, corner);
    } else if let Some(dragged) = payload.get::<crate::graph_drag_payload::GraphDragPayload>() {
        let Some(target) = editor.command_target() else { return };
        let parameters = json!({"document": dragged.document, "graph": dragged.name, "function": target, "at": corner, "snapToGrid": snap});
        if let Some(id) = app.run("graph.instance.add", parameters).as_ref().and_then(new_id) {
            editor.selection = vec![id];
            editor.selected_wires = Selection::default();
            editor.inspected_node = Some(id);
        }
    } else if let Some(entry) = payload.get::<crate::graph::LibraryDrag>()
        && let Some(result) = app.run("library.add", json!({"entry": entry.0, "at": [at.x, at.y], "snapToGrid": snap}))
    {
        // A pin or a comment from the library is selected as an annotation, which holds the selection alone.
        editor.selection = if app.session.annotation_selection.is_some() { Vec::new() } else { result.get("result").and_then(new_id).into_iter().collect() };
        editor.selected_wires = Selection::default();
    }
}

/// Stores what the pass drew, in screen points, for `ui.inspect` and scripted input.
fn publish_geometry(
    canvas: &mut GraphView,
    kinds: &[FunctionKind<'_>],
    positions: &HashMap<u32, usize>,
    ids: &[u32],
    rects: &[Rect],
    live: &[FunctionWire],
    view: &CanvasView,
) {
    let port_at = |at: usize, port: usize| rects.get(at).zip(kinds.get(at)).map(|(rect, kind)| rect.min + kind.port_offset(port, rect.size()));
    canvas.rects.clear();
    canvas.rects.extend(ids.iter().zip(rects).map(|(id, rect)| (graph_id(*id), Rect::from_min_max(to_screen(view, rect.min), to_screen(view, rect.max)))));
    if canvas.ports.is_empty() {
        canvas.ports.reserve(kinds.iter().map(|kind| kind.port_count()).sum());
    }
    let mut next = 0;
    for (at, (id, kind)) in ids.iter().zip(kinds).enumerate() {
        let output = kind.output_port();
        for port in 0..kind.port_count() {
            let Some(pos) = port_at(at, port) else { continue };
            let pos = to_screen(view, pos);
            if let Some(hit) = canvas.ports.get_mut(next) {
                hit.pos = pos;
            } else {
                canvas.ports.push(PortHit {
                    node: graph_id(*id),
                    output: port == output,
                    port: if port == output { "output".to_owned() } else { port.to_string() },
                    label: kind.port_name(port),
                    pos,
                    kind: materialcraft_engine::nodes::PortKind::Value,
                });
            }
            next += 1;
        }
    }
    let at_of = |id: u32| positions.get(&id).copied();
    let wires = live.iter().filter_map(|wire| {
        let (from, to) = (at_of(wire.from)?, at_of(wire.to)?);
        let start = port_at(from, kinds.get(from)?.output_port())?;
        let end = port_at(to, wire.input)?;
        Some((&wire.wire, wire_controls(start, PortSide::Right, end, PortSide::Left).map(|point| to_screen(view, point))))
    });
    for (at, (wire, curve)) in wires.enumerate() {
        if let Some(hit) = canvas.wires.get_mut(at) {
            hit.1 = curve;
        } else {
            canvas.wires.push((wire.clone(), curve));
        }
    }
}

/// The end of every pass: the standalone editor's camera and selection are the session's, and the inspected node
/// follows the selection.
fn finish(app: &mut MaterialCraftApp, editor: &mut FunctionEditor) {
    if editor.target == FunctionTarget::Graph {
        app.ui.graph_camera = crate::state::GraphCamera::from_view(&editor.view);
        app.session.selection = editor.selection.iter().map(|id| graph_id(*id)).collect();
    }
    editor.inspected_node = crate::graph::node_selection::inspected(&editor.selection, editor.inspected_node);
}

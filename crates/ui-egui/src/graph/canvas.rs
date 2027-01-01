mod card_paint;
mod grid;
mod port_drop;
mod port_hover;
pub(crate) mod view_indicators;
pub(crate) use card_paint::{CardPaint, card_edge_fade, edge_fade};
pub(crate) use grid::grid;
pub(crate) use port_drop::PortDrop;
pub(crate) use port_hover::PortHover;

use super::annotations::{self, AnnotationLayers};
use super::canvas_events;
use super::canvas_topology::CanvasTopology;
use super::node_colors::NodeColors;
use super::node_kind::MaterialKind;
use super::search::SearchEditor;
use super::{LibraryDrag, PortHit};
use crate::MaterialCraftApp;
use crate::explorer::ExplorerTarget;
use crate::graph_drag_payload::GraphDragPayload;
use crate::i18n::tr;
use crate::state::{GraphCamera, graph_zoom};
use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_behavior::{CanvasView, CursorIcon, CursorPriority, Selection};
use craft_theme::variant::Tone;
use craft_ui::canvas::{Canvas, ViewCommands, ViewRequest, ViewTarget, canvas_space};
use craft_ui::contract::{Bind, DropKind, DropPlace, Props as _, Show as _, ShowCollection as _, ShowContainer as _, SpaceAction};
use craft_ui::display::Text;
use craft_ui::graph::{AnnotationRect, Node, NodeGraph, NodeGraphResponse, NodeKind, NodeTextBounds, PortRef, wire_controls};
use craft_ui::runtime::env::{Env, with_env};
use craft_ui::style::{DataColor, StyleCx, TypeRole, rgba_color};
use egui::{Pos2, Rect, Ui, pos2, vec2};
use egui_phosphor::regular as icon;
use std::collections::HashSet;
use std::sync::Arc;

/// Place a dropped card under the pointer near its top edge in graph units.
pub(crate) fn drop_corner(at: Pos2) -> [f32; 2] {
    const DROP_INSET: f32 = 20.0;

    [at.x - super::NODE_W * 0.5, at.y - DROP_INSET]
}

/// The graph panel: active path, toolbar rows and canvas
pub fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    if ui.rect_contains_pointer(ui.available_rect_before_wrap()) && ui.input(|input| input.pointer.primary_pressed() || input.pointer.secondary_pressed()) {
        app.clear_inspection();
    }

    let platform = craft_ui::runtime::windows::os_of(ui.ctx());
    ui.input(|input| {
        if input.pointer.primary_pressed() || input.pointer.primary_down() {
            use crate::gesture::Gesture;
            let mods = craft_keymap::Mods::from_egui(&input.modifiers, platform);
            let press = app.pointer_press.graph_input(mods);
            let active = |action: Gesture| action.matches(&app.ui.prefs, platform, press);
            app.graph.free_move = active(Gesture::FreeMove);
            app.graph.branch = active(Gesture::Branch) || press.mods == craft_keymap::Mods::SHIFT && !active(Gesture::MoveLink);
            app.graph.frame_only = active(Gesture::FrameOnly);
            app.graph.subtract = active(Gesture::Subtract);
        }
    });
    app.reconcile_editors();
    if !crate::pattern::active(app) {
        app.pattern_editor = None;
        if app.session.graph().is_ok_and(|graph| graph.function.is_some()) {
            let target = crate::function::FunctionTarget::Graph;
            if app.function_editor.as_ref().is_none_or(|editor| editor.target != target) {
                app.function_editor = Some(crate::function::FunctionEditor::standalone(app.session.graph));
            }
        } else if app.function_editor.as_ref().is_some_and(|editor| matches!(editor.target, crate::function::FunctionTarget::Graph)) {
            app.function_editor = None;
        }
    }

    // The title path, tools and creation strip each own their vertical padding
    let gap = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    super::graph_header::show(app, ui);
    crate::annotation::activate(app, crate::annotation::target(app));
    super::toolbar::show(app, ui);
    crate::toolbar::content_divider(ui, ui.available_rect_before_wrap());
    ui.spacing_mut().item_spacing.y = gap;
    super::graph_filter::update(app);

    if app.function_editor.is_some() {
        crate::function::show_graph(app, ui);
    } else if crate::pattern::active(app) {
        crate::pattern::show(app, ui);
    } else {
        canvas(app, ui);
    }

    // Use the active move preview after all three editors have routed their gestures
    let moving = app.graph.node_move.is_some() || app.graph.moving.is_some();
    if moving && app.graph.resizing.is_none() && ui.input(|input| input.pointer.primary_down()) {
        craft_ui::runtime::cursor::request(ui.ctx(), CursorIcon::Grabbing.into(), CursorPriority::Drag);
    }
}

/// The fit cap in points per graph unit: Fit on Screen never magnifies a small graph past it.
const FIT_CAP: f64 = 1.5;
/// The graph units fitting leaves around the nodes.
pub(super) const FIT_PAD: f64 = 40.0;

/// The screen margin the framework leaves around the bounds Fit Layers frames, in points.
const LAYERS_MARGIN: f64 = 20.0;

/// How far above a frame its title reaches, in graph units: the fit keeps the title in view.
const FRAME_TITLE: f32 = 32.0;

/// Keep labels legible until the card itself becomes too small to contain them.
pub(super) fn node_text(zoom: f32) -> NodeTextBounds {
    let card_side = super::node_kind::NODE_W * zoom;
    NodeTextBounds::default().title(7.0_f32.min(card_side), 16.0).footer(5.5_f32.min(card_side), 13.0)
}

/// The pass's nodes, in `graph.nodes` order: the framework graph's `NodeId(i)` is entry `i` of every list here, and
/// none is sorted or filtered apart from the others.
struct NodeList<'a> {
    topology: &'a CanvasTopology,
    /// Each node's card in graph units, moved by the running move preview.
    positions: Vec<Rect>,
    kinds: Vec<MaterialKind<'a>>,
    /// Every node and every frame with its title: what Fit on Screen shows.
    extent: DocRect,
}

/// The material graph's node positions and cook results for this pass.
fn node_list<'a>(
    app: &MaterialCraftApp,
    graph: &materialcraft_engine::core::Graph,
    topology: &'a CanvasTopology,
    layers: &AnnotationLayers,
    moving: Option<egui::Vec2>,
    graphite: bool,
) -> NodeList<'a> {
    let carried = layers.carried().map(|(contents, by)| (contents.nodes.iter().copied().collect::<HashSet<_>>(), by));
    let moving = moving.map(|by| {
        let selected = app.session.selection.iter().copied().collect::<HashSet<_>>();
        let snap = app.session.snap_grid(app.ui.prefs.snap_to_grid && !app.graph.free_move);
        (selected, by, snap)
    });
    let count = topology.ids.len();
    let mut list = NodeList { topology, positions: Vec::with_capacity(count), kinds: Vec::with_capacity(count), extent: DocRect::ZERO };

    let mut bounds = Rect::NOTHING;
    for (node, card) in graph.nodes.iter().zip(&topology.cards) {
        let kind = MaterialKind::new(app, node.id, card, graphite);
        let mut pos = node.pos;
        if let Some((_, by, snap)) = moving.as_ref().filter(|(nodes, ..)| nodes.contains(&node.id)) {
            pos = materialcraft_engine::graph_grid::translate(pos, (*by).into(), *snap);
        }
        let mut rect = kind.rect(pos);
        if let Some((_, by)) = carried.as_ref().filter(|(nodes, _)| nodes.contains(&node.id)) {
            rect = rect.translate(*by);
        }
        bounds = bounds.union(rect);
        list.positions.push(rect);
        list.kinds.push(kind);
    }

    for frame in &graph.frames {
        let [x, y, w, h] = frame.rect;
        bounds = bounds.union(Rect::from_min_size(pos2(x, y - FRAME_TITLE), vec2(w, h + FRAME_TITLE)));
    }
    list.extent = if bounds.is_positive() { doc_rect(bounds) } else { DocRect::ZERO };

    list
}

/// The bounds Fit Layers frames for `layers`: with `FIT_PAD` graph units around them and no screen margin, as Fit on
/// Screen frames the nodes. The framework keeps `LAYERS_MARGIN` points on every side of what it fits, so the padded
/// bounds are narrowed by that margin's share of `room`, the canvas's size in points.
pub(super) fn layers_frame(layers: DocRect, room: egui::Vec2) -> DocRect {
    if layers.area() <= 0.0 {
        return layers;
    }
    let padded = layers.inflate(FIT_PAD, FIT_PAD);
    let share = |side: f32| {
        let side = f64::from(side);
        if side > 2.0 * LAYERS_MARGIN { (side - 2.0 * LAYERS_MARGIN) / side } else { 1.0 }
    };
    DocRect::from_center_size(padded.center(), (padded.width() * share(room.x), padded.height() * share(room.y)))
}

/// A rect in graph units as the canvas's document rect.
fn doc_rect(rect: Rect) -> DocRect {
    DocRect::new(f64::from(rect.min.x), f64::from(rect.min.y), f64::from(rect.max.x), f64::from(rect.max.y))
}

/// The screen point of the graph point `at` through `view`.
fn to_screen(view: &CanvasView, at: Pos2) -> Pos2 {
    view.to_screen(Point::new(f64::from(at.x), f64::from(at.y)))
}

/// The material graph on a `Canvas`: the canvas pans and zooms with no edges, and the framework node graph inside it
/// draws the nodes, wires and annotations and reports the gestures, which `canvas_events` maps onto commands. The
/// body runs twice when the canvas measures first; only the run with a canvas space (the real one) returns the
/// graph's response, so the events, the publish and the queue drop happen once per pass.
fn canvas(app: &mut MaterialCraftApp, ui: &mut Ui) {
    super::view_export::step(app, ui.ctx());
    if app.ui.frame_all || app.graph.framed_graph != Some(app.session.graph) {
        app.ui.frame_all = false;
        app.graph.framed_graph = Some(app.session.graph);
        app.graph.selected_wires = Selection::default();

        // Empty graphs open with the graph origin near the top left
        if app.session.graph().is_ok_and(|graph| graph.nodes.is_empty() && graph.frames.is_empty()) {
            app.ui.graph_camera = GraphCamera::default();
        } else {
            app.graph.request_view(ViewRequest::Place(ViewCommands::FitOnScreen));
        }
    }

    let ctx = ui.ctx().clone();
    let viewport = ui.available_rect_before_wrap();
    let pixels_per_point = ctx.pixels_per_point();
    let layers = annotations::layers(app);
    let mut given = app.ui.graph_camera.view(viewport);
    let moving = app.graph.drag_offset(&ctx, &given);

    // Keep titles readable under the pointer throughout a drag
    let dragging = app.graph.node_move.is_some() || ctx.input(|input| input.pointer.is_decidedly_dragging());
    let graphite = crate::appearance::is_graphite(&Env::of(ui));

    // Hold one snapshot for the whole pass so the kinds can borrow their authored data
    let Ok(graph) = app.session.graph() else { return };
    if app.graph.material_topology.as_ref().is_none_or(|cached| !cached.matches(app, graph)) {
        app.graph.material_topology = Some(Arc::new(CanvasTopology::new(app, graph)));
        app.graph.material_view = None;
    }
    let Some(topology) = app.graph.material_topology.clone() else { return };
    let mut list = node_list(app, graph, &topology, &layers, moving, graphite);

    // A sizing pass does not publish its camera. Preserve the Explorer jump for the visible canvas
    if !craft_ui::runtime::measure::active(&ctx)
        && let Some((target, node)) = app.graph.center_output.take()
        && target == materialcraft_engine::GraphTarget::active(&app.session)
        && let Some(card) = list.topology.rows.get(&node).and_then(|row| list.positions.get(*row))
    {
        given.center = doc_rect(*card).center();
        app.graph.pending_views.clear();
    }

    let (backdrops, notes) = (layers.backdrops(), layers.notes());
    let kinds: Vec<&dyn NodeKind<()>> = list.kinds.iter().map(|kind| kind as &dyn NodeKind<()>).collect();
    let source = super::CanvasNodes(list.topology.ids.len());
    let selection = canvas_events::given_selection(&app.session.selection, &list.topology.rows);
    let mut wire_selection = app.graph.selected_wires.clone();
    let queued = app.graph.pending_views.clone();

    // Keep the top-left point on resize and apply fit padding in graph units
    let framed = if list.extent.area() > 0.0 { list.extent.inflate(FIT_PAD, FIT_PAD) } else { list.extent };

    // Include the laid-out comments and pins in the export extent
    app.graph.extent = framed;
    app.graph.extent_graph = Some(super::view_export::scene(app));
    let target = ViewTarget::unbounded(framed).fit_ceiling(FIT_CAP * f64::from(pixels_per_point)).fit_margin(0.0);

    // Fit Layers uses the whole graph when the selection is empty
    let picked = selection.items.iter().filter_map(|id| list.positions.get(id.0 as usize)).copied().fold(Rect::NOTHING, Rect::union);
    let room = given.rect.size();
    let layer_bounds = || Some(layers_frame(if picked.is_positive() { doc_rect(picked) } else { list.extent }, room));
    let navigation = crate::canvas_navigation::graph_navigation(ui.ctx(), app.ui.prefs.invert_zoom);

    // Respect the Tab-to-search preference only while the pointer is over the canvas
    let tab_search = app.ui.prefs.tab_opens_node_search && crate::graph::pointer_over_canvas(app, ui.ctx());
    let shown_key = super::shown_key(app, &ui.ctx().clone());

    let exporting = app.graph.view_export.is_some();

    let grid_step = f64::from(app.session.grid_size);
    let snap_grid = app.session.snap_grid(app.ui.prefs.snap_to_grid && !app.graph.free_move);

    let mut shown = None;

    // Scope graph shortcuts to the focused canvas and its node graph
    let theme = crate::appearance::graph_theme(ui, &app.ui.prefs);
    let _ = craft_ui::layout_components::Stack::new().fill().theme(theme).command_scope(crate::commands::GRAPH_SCOPE).show(ui, |ui, _| {
        shown = Some(with_env(
            ui,
            |scope| {
                scope.values.set(graph_zoom(pixels_per_point, viewport));
            },
            |ui| {
                Canvas::new(tr("Graph"))
                    .document(target)
                    .layer_bounds(&layer_bounds)
                    .queued(&queued)
                    .navigation(navigation)
                    .focus_on_show(shown_key)
                    .keeps_tab(tab_search)
                    .ground(super::view_export::ground(app).map_or_else(|| ground(ui), DataColor::new))
                    .view(Bind::given(given))
                    .show(ui, |ui, body| {
                        let space = canvas_space(&body.env)?;

                        // An export of the view draws the nodes alone, over its plain grounds
                        if !exporting {
                            grid(ui, body.rect, &space, grid_step, true);
                        }

                        let env = craft_ui::runtime::env::Env::of(ui);
                        let label_ctx = ui.ctx().clone();
                        let label_style = craft_ui::style::StyleCx::of_env(&label_ctx, &env);
                        crate::graph::CardFace::match_dot_ports(&kinds, &list.topology.wires, &label_style, |row| &list.kinds[row].face, &list.kinds);
                        let mut hover =
                            if exporting { PortHover::default() } else { PortHover::at_pointer(ui, &space.view, &list.positions, &kinds, &list.kinds) };
                        let title_size = crate::graph::title_size(&label_style, space.view.zoom as f32, true);
                        let mut pending_wires = None;
                        let mut graph = NodeGraph::new(&list.positions, &kinds, &list.topology.wires)
                            .label(tr("Node graph"))
                            .command_scope(crate::graph::editor_target::EditorTarget::Material.node_scope())
                            .space(SpaceAction::None)
                            .keeps_tab(tab_search)
                            .allow_empty(true)
                            .selection(Bind::given(selection.clone()))
                            .wire_selection(app.graph.bind_wires(ui, &mut wire_selection, &mut pending_wires))
                            .port_labels(craft_ui::graph::PortLabels::Hidden)
                            .backdrops(&backdrops)
                            .notes(&notes)
                            .text_bounds(node_text(space.view.zoom as f32))
                            .annotation_selection(Bind::given(layers.selected()))
                            .takes_drop(DropKind::new(DropPlace::Spot, |_: &GraphDragPayload, _| true))
                            .takes_drop(DropKind::new(DropPlace::Spot, |target: &ExplorerTarget, _| matches!(target, ExplorerTarget::Resource { .. })))
                            .takes_drop(DropKind::new(DropPlace::Spot, |_: &LibraryDrag, _| true));
                        graph = graph.zoom(crate::state::graph_transform(&space.view));
                        let thumbnails = app.thumbs.cards(&ctx);
                        let mut paint = CardPaint::new(graphite);
                        let fade = card_edge_fade(app, &label_ctx, &env);
                        let mut response: NodeGraphResponse<()> = graph.show_items(ui, &source, &mut |id, item| {
                            let at = id.0 as usize;
                            let kind = &list.kinds[at];
                            let failed = kind.failed();
                            let bypassed = list.topology.cards[at].disabled;
                            let over = !exporting && hover.over(at, item.row.pointer_over);
                            paint.add_material(item.rect, kinds[at], dragging || !over, item.row.selected && !bypassed);
                            if over && app.ui.prefs.display_connector_names {
                                hover.card(&space.view, list.positions[at], kinds[at], &label_style, true);
                            }
                            let edge = fade(list.topology.ids[at].0, over, item.row.selected);
                            kind.face.prepare(over, item.row.selected, failed, title_size, edge);
                            kind.dragging.set(dragging);
                            kind.prepare_thumbnail(app, &ctx, &list.topology.thumbnail_graph, list.topology.ids[at], &thumbnails);
                            let node = Node::new(*id, kinds[at]);
                            node.failed(failed).bypassed(bypassed)
                        });

                        let radius = crate::graph::port_radius(&label_style);
                        let drop = PortDrop::at_release(ui.ctx(), &response, &space.view, &list.positions, &kinds, radius);
                        paint.finish(ui, space.view.rect, radius, app.graph.frame_owns_press());

                        // Exports show all nodes at full opacity
                        if !exporting {
                            super::node_fade::fade_unmatched(
                                ui,
                                response.collection.response.rect.min.to_vec2(),
                                app.graph.filter.matches(),
                                list.topology.ids.iter().copied(),
                                &list.positions,
                                &kinds,
                                &list.topology.wires,
                            );
                        }

                        let origin = response.collection.response.rect.min.to_vec2();
                        app.graph.pointed_title = annotations::style_text(ui, origin, &backdrops, &notes, layers.selected(), app.graph.primary_origin);
                        app.graph.route_node_input(&mut response, &space.view, snap_grid, &list.positions, &kinds, &selection);
                        app.graph.apply_wire_press(&mut wire_selection, pending_wires);
                        layers.style_frames(app, ui, origin);
                        Some((response, space.view, hover, drop, radius))
                    })
            },
        ));
    });
    let Some(shown) = shown else { return };

    let canvas_rect = shown.output.response.rect;
    app.ui.graph_camera = GraphCamera::from_view(&shown.output.view.unwrap_or(given));
    app.graph.camera_rect = shown.output.view.map_or(given.rect, |view| view.rect);
    if let Some((response, view, hover, drop, radius)) = shown.inner.flatten() {
        app.graph.pending_views.clear();
        app.graph.port_radius = radius * view.zoom as f32;
        let swept = app.graph.screen_marquee(&ctx, view.zoom, app.session.selection.iter().copied(), &mut wire_selection);
        let pick = super::node_selection::marquee(swept.as_ref(), app.session.selection.iter().copied());
        super::node_selection::inspect_pick(app, &response.collection.events, &selection, pick);
        app.graph.selected_wires = wire_selection;
        publish(app, &mut list, &view, &response.annotation_rects);
        if graphite && app.ui.prefs.display_node_badges && !exporting {
            view_indicators::paint(app, ui, canvas_rect, view.zoom as f32, list.topology, &response);
        } else {
            view_indicators::hide_hint(ui, &response);
        }

        app.graph.inspected_node = super::node_selection::inspected(&app.session.selection, app.graph.inspected_node);
        if let Some((selected, wires)) = swept {
            app.session.selection = selected;
            app.graph.selected_wires = wires;
        } else {
            canvas_events::apply(app, ui, &response, &list.topology.ids, &list.topology.rows, drop);
        }

        app.graph.inspected_node = super::node_selection::inspected(&app.session.selection, app.graph.inspected_node);
        let pins = layers.show_pins(app, ui, &view, true);
        let bounds = response.annotation_rects.iter().fold(pins.extent, |all, part| all.union(part.graph));
        if bounds.is_positive() {
            let annotations = doc_rect(bounds).inflate(FIT_PAD, FIT_PAD);
            app.graph.extent = if app.graph.extent.area() > 0.0 { app.graph.extent.union(annotations) } else { annotations };
        }
        hover.paint(ui, canvas_rect);
    }

    super::view_export::start_pending(app);
    super::search::show(app, ui, SearchEditor::Material);
    if !exporting {
        footer(app, ui, canvas_rect);
    }
}

/// Stores what the canvas showed this pass in screen points, for `ui.inspect`, scripted input and the event mapping:
/// the node cards, each node's ports in its kind's order, the wires' control points and the annotations' rects.
fn publish(app: &mut MaterialCraftApp, list: &mut NodeList<'_>, view: &CanvasView, annotation_rects: &[AnnotationRect]) {
    let graph = &mut app.graph;
    graph.overview = None;
    graph.function_geometry = None;
    let same_topology = graph.material_view.is_some();
    let same_view = graph.material_view.as_ref() == Some(view);
    (graph.frames, graph.comments, graph.pins) = annotations::screen_rects(annotation_rects);
    graph.view = view.rect;
    if same_view && graph.material_positions == list.positions {
        return;
    }

    if !same_topology {
        graph.rects.clear();
        graph.ports.clear();
        graph.wires.clear();
    }

    let moved = |i: usize| !same_view || graph.material_positions[i] != list.positions[i];
    let mut first_port = 0;
    for (i, ((&id, rect), kind)) in list.topology.ids.iter().zip(&list.positions).zip(&list.kinds).enumerate() {
        if moved(i) {
            let screen_rect = Rect::from_two_pos(to_screen(view, rect.min), to_screen(view, rect.max));
            if same_topology {
                graph.rects[i].1 = screen_rect;
            } else {
                graph.rects.push((id, screen_rect));
            }

            for (index, (port, output)) in kind.ports().enumerate() {
                let pos = to_screen(view, rect.min + kind.port_offset(index, rect.size()));
                if same_topology {
                    graph.ports[first_port + index].pos = pos;
                } else {
                    graph.ports.push(PortHit { node: id, output, port: port.id.clone(), label: port.label.clone(), pos, kind: port.kind });
                }
            }
        }
        first_port += kind.port_count();
    }

    let end = |port: PortRef| {
        let i = port.node.0 as usize;
        let (rect, kind) = (&list.positions[i], &list.kinds[i]);
        (rect.min + kind.port_offset(port.port, rect.size()), kind.port_side(port.port))
    };
    for (i, wire) in list.topology.wires.iter().enumerate() {
        if moved(wire.from.node.0 as usize) || moved(wire.to.node.0 as usize) {
            let ((from, from_side), (to, to_side)) = (end(wire.from), end(wire.to));
            let points = wire_controls(from, from_side, to, to_side).map(|at| to_screen(view, at));
            if same_topology {
                graph.wires[i].1 = points;
            } else {
                graph.wires.push((list.topology.refs[i].clone(), points));
            }
        }
    }

    graph.material_view = Some(*view);
    std::mem::swap(&mut graph.material_positions, &mut list.positions);
}

/// Show the inspected failure, or the only failure, even when its Properties section is collapsed
fn footer(app: &MaterialCraftApp, ui: &mut Ui, rect: Rect) {
    let (failed, placeholders) = app.session.cook_failures();
    let detail = match failed.as_slice() {
        [(_, error)] => Some(*error),
        _ => failed.iter().find(|(id, _)| Some(*id) == app.graph.inspected_node).map(|(_, error)| *error),
    };
    diagnostics(ui, rect, failed.len(), placeholders, detail);
}

/// The FX-Map canvas shows only its owner's cook diagnostic
pub(crate) fn pattern_footer(app: &MaterialCraftApp, ui: &mut Ui, rect: Rect, owner: materialcraft_engine::core::NodeId) {
    if let Some(error) = app.session.cooked.nodes.get(&owner).and_then(|node| node.error.as_deref()) {
        diagnostics(ui, rect, 0, 0, Some(error));
    }
}

/// Captions over the lower left of the view leave pointer presses to the canvas
fn diagnostics(ui: &mut Ui, rect: Rect, failed: usize, placeholders: usize, detail: Option<&str>) {
    if failed == 0 && placeholders == 0 && detail.is_none() {
        return;
    }

    let env = Env::of(ui);
    let (inset, gap) = (env.tokens.space.pad.regular, env.tokens.space.gap.tight);
    let area = rect.shrink(inset);
    if !area.is_positive() {
        return;
    }

    // A card panned across this corner must not obscure the warning
    let layer = egui::LayerId::new(ui.layer_id().order, ui.scope_id().with("graph-diagnostics"));
    ui.ctx().set_sublayer(ui.layer_id(), layer);
    let mut corner = ui.new_child(egui::UiBuilder::new().layer_id(layer).max_rect(area).layout(egui::Layout::bottom_up(egui::Align::Min)));
    corner.set_clip_rect(ui.clip_rect().intersect(rect));
    corner.spacing_mut().item_spacing.y = gap;
    let mut message = |text: String, tone| {
        let ground = corner.painter().add(egui::Shape::Noop);
        let label = Text::new(text).role(TypeRole::Caption).tone(tone).elide(craft_ui::display::Elide::End).show(&mut corner);
        let color = rgba_color(env.tokens.color.surface.canvas);
        corner.painter().set(ground, egui::Shape::rect_filled(label.rect.expand(gap * 0.5), env.tokens.shape.radius.control, color));
    };
    if let Some(error) = detail {
        message(format!("{} {}", icon::WARNING, tr(error)), Tone::Bad);
    }
    if failed > 1 {
        let text = format!("{} {failed} {}", icon::WARNING, tr("node(s) failed"));
        message(text, Tone::Bad);
    }

    // Placeholders for missing SBS nodes are a soft warning, not a failure
    if placeholders > 0 {
        let text = format!("{} {placeholders} {}", icon::WARNING, tr("missing node(s), see the Console"));
        message(text, Tone::Warn);
    }
}

/// The graph editors' ground: the node colours' neutral grey, so every editor's canvas lies on 0.4.1's.
pub(crate) fn ground(ui: &Ui) -> DataColor {
    let env = Env::of(ui);
    DataColor::new(rgba_color(StyleCx::of_env(ui.ctx(), &env).token_group::<NodeColors>().ground()))
}

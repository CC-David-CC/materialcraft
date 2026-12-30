mod frame_resize;

use super::{NodeSearch, PortHit, WireRef};
use craft_behavior::{CanvasView, EditEvent, GestureId, Selection, SelectionChange};
use craft_ui::canvas::ViewRequest;
use craft_ui::contract::{CollectionEvent, ContextMenuRequest, LeadSource};
use craft_ui::graph::{AnnotationEvent, AnnotationKey, NodeEvent, NodeGraphResponse, NodeId as Row, NodeKind, NodeShape};
use egui::{Pos2, Rect, Vec2};
use materialcraft_engine::FunctionGraphTarget;
use materialcraft_engine::core::{Graph, GraphData, NodeId};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Weak;

/// The snapshot and preview positions that produced the shared screen hits.
pub(super) struct FunctionGeometry {
    document: Weak<GraphData>,
    target: FunctionGraphTarget,
    view: craft_behavior::CanvasView,
    positions: Vec<Rect>,
}

pub struct GraphView {
    /// The displayed breadcrumb can extend beyond the editor currently shown.
    pub(super) header_path: Vec<super::graph_header_segment::GraphHeaderSegment>,
    pub(super) visited_paths: Vec<Vec<super::graph_header_segment::GraphHeaderSegment>>,
    pub(super) header_revision: Option<(u64, u64)>,
    pub(super) material_topology: Option<std::sync::Arc<super::canvas_topology::CanvasTopology>>,
    pub(super) material_view: Option<craft_behavior::CanvasView>,
    pub(super) material_positions: Vec<Rect>,
    pub(crate) overview: Option<crate::function::Overview>,
    pub(super) function_geometry: Option<FunctionGeometry>,
    /// Bumped while nothing has the keyboard and the pointer rests over the canvas (with Tab opening the search): the
    /// change of the canvas's shown key makes it take the keyboard, as main's canvas did.
    pub(crate) hover_focus: u64,
    pub(crate) inspected_node: Option<NodeId>,
    pub(crate) search: Option<NodeSearch>,
    /// Node rectangles on screen last frame (for `ui.inspect` and scripted input)
    pub rects: Vec<(NodeId, Rect)>,
    /// Ports on screen last frame, each node's in its kind's port order
    pub ports: Vec<PortHit>,
    /// Visible connector radius in screen coordinates, updated with the canvas transform.
    pub(crate) port_radius: f32,
    pub frames: Vec<(u64, Rect)>,
    /// The title under the pointer, including the text outside the frame.
    pub(crate) pointed_title: Option<u64>,
    /// Frame whose title or edge is under the pointer or held by a drag.
    pub(crate) hovered_frame: Option<u64>,
    pub comments: Vec<(u64, Rect)>,
    pub pins: Vec<(u64, Rect)>,
    pub(crate) annotation_target: materialcraft_engine::AnnotationTarget,
    pub(crate) pin_description_focus: Option<u64>,
    /// The canvas rectangle last frame
    pub view: Rect,
    /// The material canvas's rectangle when it last showed: the rect its saved camera is anchored in. `view` holds a
    /// Function or FX-Map editor's rect while one is open, and the canvas keeps the centre when its rect changes.
    pub(super) camera_rect: Rect,
    /// Graph point of the last right-click (context menu actions add things there)
    pub(super) menu_at: Pos2,
    /// The material node whose menu is open, including requests routed from a frame.
    pub(super) menu_node: Option<NodeId>,
    /// The graph the camera last framed: no framework signal says the session's graph changed, so the app keeps
    /// which graph its fit was for, and a different one queues a fit
    pub(super) framed_graph: Option<usize>,
    /// The selected wires by [`wire_id`], in the order they were picked (Delete removes them, X swaps them)
    pub selected_wires: Selection<u64>,
    /// The wire the context menu is for (right-clicked on a wire)
    pub(super) menu_wire: Option<WireRef>,
    /// Wires on screen last frame: the wire and its bezier control points
    pub wires: Vec<(WireRef, [Pos2; 4])>,
    /// The frame being moved and its offset
    pub(crate) moving: Option<(craft_ui::graph::AnnotationKey, Vec2)>,
    /// The node-move preview offset, in graph units: set while the selected nodes are dragged, cleared on commit or
    /// cancel
    pub(crate) node_move: Option<Vec2>,
    /// Remember the drag modifiers until the framework delivers its drop on the next pass
    pub(crate) free_move: bool,
    pub(crate) branch: bool,
    pub(crate) frame_only: bool,
    pub(crate) subtract: bool,
    pub(crate) primary_origin: Option<Pos2>,
    /// The backdrop gesture that belongs to a routing Dot above it.
    dot_drag: Option<GestureId>,
    marquee_seed: Option<(Vec<NodeId>, Selection<u64>)>,
    /// Ignore framework sweeps from a cancelled press through the release pass.
    marquee_cancelled: bool,
    /// The backdrop resize preview: the frame and its rect
    pub(crate) resizing: Option<(u64, Rect)>,
    frame_drag: Option<frame_resize::FrameDrag>,
    /// Center an Explorer output in the next live canvas, including when switching graphs.
    pub(crate) center_output: Option<(materialcraft_engine::GraphTarget, NodeId)>,
    /// View commands for the canvas's next pass
    pub(super) pending_views: Vec<ViewRequest>,
    /// The Bitmap (false) or SVG (true) quick button's menu is open: a file or a new resource gives the node its image
    pub(crate) import_menu: Option<bool>,
    /// Row 1's search field and Node type filter, and the nodes they match
    pub(crate) filter: super::graph_filter::GraphFilter,
    /// Find nodes asked for the search field's focus
    pub(crate) focus_search: bool,
    /// Row 2's group widths, as they last showed
    pub(super) strip: super::quick_strip_widths::QuickStripWidths,
    /// Row 2's parent size popover, open from its group's "more" button
    pub(super) parent_size_open: bool,
    /// Row 2's alignment panel, open from its group's "more" button, and the search field's variable list
    pub(super) alignment_open: bool,
    pub(super) variables_open: bool,
    /// The first variable takes keyboard focus once its popup has registered the row.
    pub(super) focus_first_variable: bool,
    /// The graph's extent the canvas framed last pass, in graph units, and the graph view export under way
    pub(crate) extent: craft_behavior::kurbo::Rect,
    pub(crate) view_export: Option<super::view_export::ViewExport>,
    /// The package and graph open after the last command, which tells a tab command that switched graphs from one that
    /// closed a background tab
    pub(crate) shown_graph: Option<(u64, usize)>,
    /// The package and graph `extent` belongs to, and a view export waiting for the canvas to frame the open graph,
    /// with its path
    pub(crate) extent_graph: Option<(materialcraft_engine::GraphTarget, u64)>,
    pub(crate) export_pending: Option<((materialcraft_engine::GraphTarget, u64), Option<String>)>,
    /// Tools > Export layered PSD...'s panel, while it is open
    pub(crate) psd_export: Option<super::psd_exporter::PsdExporter>,
}

/// The frames', comments' and pins' ids and rects on screen, in that order.
pub(crate) type AnnotationRects = (Vec<(u64, Rect)>, Vec<(u64, Rect)>, Vec<(u64, Rect)>);

/// The reference of a wire for the framework's wire selection: a hash of the input it feeds, which is the wire's
/// identity (an input takes one wire), so a wire keeps its id while others come and go.
pub fn wire_id(wire: &WireRef) -> u64 {
    let mut hasher = DefaultHasher::new();
    wire.0.0.hash(&mut hasher);
    wire.1.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn crosses(curve: [Pos2; 4], rect: Rect) -> bool {
    use craft_behavior::kurbo::{CubicBez, Line, PathSeg, Point};
    if rect.contains(curve[0]) || rect.contains(curve[3]) {
        return true;
    }
    let point = |p: Pos2| Point::new(f64::from(p.x), f64::from(p.y));
    let [a, b, c, d] = curve.map(point);
    let path = PathSeg::Cubic(CubicBez::new(a, b, c, d));
    let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()].map(point);
    (0..4).any(|i| !path.intersect_line(Line::new(corners[i], corners[(i + 1) % 4])).is_empty())
}

pub(super) fn body_contains(rect: Rect, dot: bool, at: Pos2) -> bool {
    rect.contains(at) && (!dot || rect.center().distance(at) <= rect.width() * 0.5)
}

impl GraphView {
    /// Test the last published screen geometry in reverse paint order.
    pub(super) fn body_at(&self, at: Pos2) -> Option<NodeId> {
        self.rects.iter().rev().find_map(|&(id, rect)| {
            if !rect.contains(at) {
                return None;
            }

            let dot = self.material_view.is_some()
                && self
                    .material_topology
                    .as_ref()
                    .is_some_and(|topology| topology.rows.get(&id).and_then(|&row| topology.cards.get(row)).is_some_and(|card| card.dot));
            body_contains(rect, dot, at).then_some(id)
        })
    }

    /// Keep node gestures on the body above a backdrop, including the Dot's separate click target.
    pub(crate) fn route_node_input(
        &mut self,
        response: &mut NodeGraphResponse<()>,
        view: &CanvasView,
        grid: Option<u32>,
        rects: &[Rect],
        kinds: &[&dyn NodeKind<()>],
        selected: &Selection<Row>,
    ) {
        debug_assert_eq!(rects.len(), kinds.len());
        let body_at = |pos| {
            let point = view.to_doc(pos);
            let at = egui::pos2(point.x as f32, point.y as f32);
            rects.iter().zip(kinds).enumerate().rev().find_map(|(index, (rect, kind))| {
                if !rect.contains(at) {
                    return None;
                }

                let dot = kind.shape() == NodeShape::Dot;
                body_contains(*rect, dot, at).then_some((Row::new(index as u32), dot))
            })
        };
        self.route_frame_input(response, view, grid, |pos| body_at(pos).is_some());
        let events = &mut response.collection.events;
        let click = events.iter().find_map(|event| {
            let CollectionEvent::Item(row, NodeEvent::Clicked { port: None, mods, .. }) = event else { return None };
            (mods.is_none() && kinds.get(row.0 as usize)?.shape() == NodeShape::Dot).then_some(*row)
        });
        let pick = |row| CollectionEvent::Selection { change: SelectionChange::Set(vec![row]), by: LeadSource::Pointer, mods: craft_keymap::Mods::NONE };
        if let Some(row) = click {
            events.push(pick(row));
        }

        let mut picked = click.is_some();
        response.annotations.retain(|event| {
            // The backdrop accepts secondary clicks even where a node is painted over it
            if let AnnotationEvent::ContextMenu { key: AnnotationKey::Backdrop(_), at, .. } = event
                && let Some((row, _)) = body_at(*at)
            {
                if !selected.items.contains(&row) {
                    events.push(pick(row));
                }
                events.push(CollectionEvent::ContextMenu(ContextMenuRequest::new(row, *at)));
                picked = true;
                return false;
            }

            let AnnotationEvent::Move { key: AnnotationKey::Backdrop(_), edit, .. } = event else { return true };

            // Keep the gesture ID as the Dot moves away from the original press
            if let EditEvent::Begin { id, .. } = edit {
                let Some((row, true)) = self.primary_origin.and_then(body_at) else { return true };
                self.dot_drag = Some(*id);
                if !selected.items.contains(&row) {
                    events.push(pick(row));
                }
                picked = true;
            }
            if self.dot_drag.is_none() || self.dot_drag != edit.id() {
                return true;
            }

            if matches!(edit, EditEvent::Commit { .. } | EditEvent::Cancel { .. }) {
                self.dot_drag = None;
            }

            events.push(CollectionEvent::Move(edit.clone()));
            false
        });
        if picked {
            response.annotations.push(AnnotationEvent::Selected(None));
        }
    }

    /// Once the widget starts a node move, the pointer owns its preview until release or cancellation.
    /// The shared free layout can stop sending updates when the moved card leaves the original press point.
    pub(crate) fn drag_offset(&mut self, ctx: &egui::Context, view: &craft_behavior::CanvasView) -> Option<Vec2> {
        self.remember_primary(ctx);
        let offset = self.node_move.as_mut()?;
        if let Some(delta) = ctx.input(|input| {
            let pointer = &input.pointer;
            if !pointer.primary_down() {
                return None;
            }

            Some(pointer.interact_pos()? - self.primary_origin?)
        }) {
            let delta = view.unmap_vec(delta);
            *offset = egui::vec2(delta.x as f32, delta.y as f32);
        }
        (offset.length() > 0.5).then_some(*offset)
    }

    fn remember_primary(&mut self, ctx: &egui::Context) {
        // The runtime routes Escape before egui receives the remaining input
        let escaped = !craft_ui::runtime::keys::escape_places(ctx).is_empty();
        ctx.input(|input| {
            if escaped
                || !input.focused
                || input.raw.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Key { key: egui::Key::Escape, pressed: true, .. }
                            | egui::Event::WindowFocused(false)
                            | egui::Event::Touch { phase: egui::TouchPhase::Cancel, .. }
                    )
                })
            {
                self.cancel_marquee();
                return;
            }

            for event in &input.raw.events {
                if let egui::Event::PointerButton { button: egui::PointerButton::Primary, pos, pressed: true, .. } = event {
                    self.marquee_cancelled = false;
                    self.primary_origin = Some(*pos);
                }
            }

            // The last pointer movement can arrive with the release
            if !input.pointer.primary_down() && !input.pointer.primary_released() {
                self.primary_origin = None;
                self.marquee_cancelled = false;
            }
        });
    }

    pub(super) fn hits_port(&self, pos: Pos2) -> bool {
        self.ports.iter().any(|port| port.pos.distance_sq(pos) <= self.port_radius * self.port_radius)
    }

    /// Older NodeGraph releases use epsilon for the marquee inverse. At those scales pick the
    /// published screen geometry directly so the marquee and the drawn nodes share coordinates.
    pub(crate) fn screen_marquee(
        &mut self,
        ctx: &egui::Context,
        zoom: f64,
        nodes: impl Iterator<Item = NodeId>,
        wires: &mut Selection<u64>,
    ) -> Option<(Vec<NodeId>, Selection<u64>)> {
        // drag_offset already processed cancellation before the canvas routed the press
        let (pressed, released, dragging, current) =
            ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.is_decidedly_dragging(), i.pointer.interact_pos()));
        let primary_origin = if released { self.primary_origin.take() } else { self.primary_origin };
        let sweep = self.frame_sweep();
        let body = sweep.is_some();
        if !body && self.frame_drag.is_some() {
            self.marquee_seed = None;
            return None;
        }

        let subtract = self.subtract;
        let custom = body || subtract || zoom < f64::from(f32::EPSILON);
        if body && released {
            self.finish_frame_drag();
        }

        if self.marquee_cancelled && custom {
            return Some((nodes.collect(), wires.clone()));
        }

        let Some(origin) = sweep.map(|(origin, _)| origin).or(primary_origin).filter(|_| custom) else {
            self.marquee_seed = None;
            return None;
        };

        if pressed {
            let mods = craft_ui::runtime::pointer::mods(ctx);
            let keep = mods.shift || mods.cmd || subtract;

            // The backdrop intercepted the regular canvas press that would have cleared the wires
            if body && !keep {
                *wires = Selection::default();
            }
            const WIRE_EXCLUSION_POINTS: f32 = 2.0;
            let blank = body
                || self.view.contains(origin)
                    && self.body_at(origin).is_none()
                    && !self.hits_port(origin)
                    && !self.frames.iter().chain(&self.comments).chain(&self.pins).any(|(_, r)| r.contains(origin))
                    && !self.wires.iter().any(|(_, curve)| crosses(*curve, Rect::from_center_size(origin, Vec2::splat(WIRE_EXCLUSION_POINTS))));
            self.marquee_seed = blank.then(|| if keep { (nodes.collect(), wires.clone()) } else { Default::default() });
        }
        let rect = match sweep {
            Some((_, rect)) => rect,
            None => current.filter(|_| dragging).map(|end| Rect::from_two_pos(origin, end)),
        };
        let Some(rect) = rect else {
            if released {
                self.marquee_seed = None;
            }

            return None;
        };

        // A completed sweep can consume its seed because no later pass will reuse it
        let seed = if released { self.marquee_seed.take() } else { self.marquee_seed.clone() };
        let (mut selected, mut edges) = seed?;
        if subtract {
            let removed: std::collections::HashSet<_> = self.rects.iter().filter(|(_, bounds)| rect.intersects(*bounds)).map(|(id, _)| *id).collect();
            selected.retain(|id| !removed.contains(id));
            let removed: std::collections::HashSet<_> = self.wires.iter().filter(|(_, curve)| crosses(*curve, rect)).map(|(wire, _)| wire_id(wire)).collect();
            edges.items.retain(|id| !removed.contains(id));
            let lead = edges.items.last().copied();
            let anchor = edges.items.first().copied();
            return Some((selected, Selection::new(edges.items, lead, anchor)));
        }

        let mut node_ids: std::collections::HashSet<_> = selected.iter().copied().collect();
        let mut wire_ids: std::collections::HashSet<_> = edges.items.iter().copied().collect();
        for &(id, bounds) in &self.rects {
            if rect.intersects(bounds) && node_ids.insert(id) {
                selected.push(id);
            }
        }
        for (wire, curve) in &self.wires {
            let id = wire_id(wire);
            if crosses(*curve, rect) && wire_ids.insert(id) {
                edges.items.push(id);
            }
        }
        Some((selected, edges))
    }

    /// The wires selected, as references, in the order they were picked; ids not on screen last frame drop out.
    pub(crate) fn selected_wire_refs(&self) -> Vec<WireRef> {
        if self.selected_wires.items.is_empty() {
            return Vec::new();
        }
        // One pass over the wires, so a large selection does not search them once per id
        let live: std::collections::HashMap<u64, &WireRef> = self.wires.iter().map(|(wire, _)| (wire_id(wire), wire)).collect();
        self.selected_wires.items.iter().filter_map(|id| live.get(id).map(|wire| (*wire).clone())).collect()
    }

    /// Queues a view command for the canvas's next pass.
    pub(crate) fn request_view(&mut self, request: ViewRequest) {
        self.pending_views.push(request);
    }

    /// Only prepare retained meshes once the graph and camera have settled.
    /// A zoom or live edit should never pay the cost of building a cache
    /// it will immediately throw away.
    pub(crate) fn same_function_view(&self, graph: &Graph, target: &FunctionGraphTarget, view: craft_behavior::CanvasView, positions: &[Rect]) -> bool {
        self.function_geometry.as_ref().is_some_and(|old| {
            old.view.zoom == view.zoom
                && old.view.rect == view.rect
                && &old.target == target
                && old.document.ptr_eq(&graph.weak_snapshot())
                && old.positions == positions
        })
    }

    /// Skip unchanged hit geometry. During a pan, zoom or move preview only the
    /// coordinates change, so keep the existing port labels and wire references.
    pub(crate) fn publish_function(
        &mut self,
        document: &Graph,
        target: FunctionGraphTarget,
        view: craft_behavior::CanvasView,
        positions: Vec<Rect>,
        project: impl FnOnce(&mut Self, &[Rect]),
    ) {
        let document = document.weak_snapshot();
        let same = self.function_geometry.as_ref().filter(|old| old.document.ptr_eq(&document) && old.target == target);
        if same.is_some_and(|old| old.view == view && old.positions == positions) {
            return;
        }

        if same.is_none() {
            self.rects = Vec::new();
            self.ports = Vec::new();
            self.wires = Vec::new();
        }
        self.material_view = None;
        project(self, &positions);
        self.function_geometry = Some(FunctionGeometry { document, target, view, positions });
    }

    /// Stores what the canvas drew this pass: the view, the node, port and wire rects, and the frames', comments' and
    /// pins' rects as `annotations::screen_rects` returns them.
    pub(crate) fn publish(
        &mut self,
        view: Rect,
        rects: Vec<(NodeId, Rect)>,
        ports: Vec<PortHit>,
        wires: Vec<(WireRef, [Pos2; 4])>,
        (frames, comments, pins): AnnotationRects,
    ) {
        self.material_view = None;
        self.overview = None;
        self.function_geometry = None;
        self.view = view;
        self.rects = rects;
        self.ports = ports;
        self.wires = wires;
        self.frames = frames;
        self.comments = comments;
        self.pins = pins;
    }

    fn cancel_marquee(&mut self) {
        self.marquee_cancelled |= self.marquee_seed.take().is_some();
        self.primary_origin = None;
    }

    pub(crate) fn cancel_drag(&mut self) {
        self.node_move = None;
        self.dot_drag = None;
        self.cancel_marquee();
        self.moving = None;
        self.resizing = None;
        self.frame_drag = None;
        self.hovered_frame = None;
        self.pointed_title = None;
        self.search = None;
        self.menu_node = None;
        self.menu_wire = None;
    }

    /// Shows `graph` with the current camera instead of fitting it when it opens.
    pub(crate) fn keep_camera(&mut self, graph: usize) {
        self.framed_graph = Some(graph);
    }

    pub(crate) fn cancel_gesture(&mut self) {
        self.cancel_drag();
        self.framed_graph = None;
    }
}

impl Default for GraphView {
    fn default() -> Self {
        GraphView {
            header_path: Vec::new(),
            visited_paths: Vec::new(),
            header_revision: None,
            material_topology: None,
            material_view: None,
            material_positions: Vec::new(),
            overview: None,
            function_geometry: None,
            hover_focus: 0,
            inspected_node: None,
            search: None,
            rects: Vec::new(),
            ports: Vec::new(),
            port_radius: 0.0,
            frames: Vec::new(),
            hovered_frame: None,
            pointed_title: None,
            comments: Vec::new(),
            pins: Vec::new(),
            annotation_target: Default::default(),
            pin_description_focus: None,
            view: Rect::NOTHING,
            camera_rect: Rect::NOTHING,
            menu_at: Pos2::ZERO,
            menu_node: None,
            framed_graph: None,
            selected_wires: Selection::default(),
            menu_wire: None,
            wires: Vec::new(),
            moving: None,
            node_move: None,
            free_move: false,
            branch: false,
            frame_only: false,
            subtract: false,
            primary_origin: None,
            dot_drag: None,
            marquee_seed: None,
            marquee_cancelled: false,
            resizing: None,
            frame_drag: None,
            center_output: None,
            pending_views: Vec::new(),
            import_menu: None,
            filter: Default::default(),
            focus_search: false,
            strip: Default::default(),
            parent_size_open: false,
            alignment_open: false,
            variables_open: false,
            focus_first_variable: false,
            extent: craft_behavior::kurbo::Rect::ZERO,
            view_export: None,
            shown_graph: None,
            extent_graph: None,
            export_pending: None,
            psd_export: None,
        }
    }
}

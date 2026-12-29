//! Frame handles stay the same size on screen. Only the drag offset uses graph units.

use super::{GraphView, crosses};
use craft_behavior::{CanvasView, CursorIcon, CursorPriority, Selection, SelectionChange};
use craft_ui::contract::{Bind, CollectionEvent, LeadSource};
use craft_ui::graph::{AnnotationEvent, AnnotationKey, AnnotationRect, NodeGraphResponse};
use craft_ui::runtime::{cursor, env::Env};
use egui::{Align, Align2, Pos2, Rect, Vec2};
use materialcraft_engine::graph_grid;

/// Each axis moves its low edge, its high edge, or neither.
#[derive(Clone, Copy)]
struct Handle([Align; 2]);

impl Handle {
    fn at(rect: Rect, pos: Pos2, reach: f32) -> Option<Self> {
        let mut sides = [Align::Center; 2];
        for axis in 0..2 {
            let low = (pos[axis] - rect.min[axis]).abs();
            let high = (pos[axis] - rect.max[axis]).abs();
            if low.min(high) <= reach {
                sides[axis] = if low < high { Align::Min } else { Align::Max };
            }
        }
        (sides != [Align::Center; 2]).then_some(Self(sides))
    }

    fn cursor(self) -> CursorIcon {
        match self.0 {
            [Align::Center, _] => CursorIcon::ResizeVertical,
            [_, Align::Center] => CursorIcon::ResizeHorizontal,
            [x, y] if x == y => CursorIcon::ResizeNwSe,
            _ => CursorIcon::ResizeNeSw,
        }
    }

    fn resize(self, mut rect: Rect, delta: Vec2, minimum: f32, grid: Option<u32>) -> Rect {
        // Snap the dragged side's absolute coordinate. The press can start a few pixels off
        // the edge, and the opposite side of an authored frame need not be on the grid.
        let handle = Align2(self.0).pos_in_rect(&rect);
        let moved = graph_grid::translate(handle.into(), delta.into(), grid);
        let step = grid.map(|size| size as f32);
        for axis in 0..2 {
            let size = minimum.min(rect.size()[axis]);
            // Stop at the last grid line that still fits the minimum size.
            match self.0[axis] {
                Align::Min => {
                    let limit = rect.max[axis] - size;
                    rect.min[axis] = moved[axis].min(step.map_or(limit, |step| (limit / step).floor() * step));
                }
                Align::Max => {
                    let limit = rect.min[axis] + size;
                    rect.max[axis] = moved[axis].max(step.map_or(limit, |step| (limit / step).ceil() * step));
                }
                Align::Center => {}
            }
        }
        rect
    }
}

enum Action {
    Move,
    Resize(Handle),
    Sweep,
}

pub(super) struct FrameDrag {
    id: u64,
    action: Action,
    original: Rect,
    origin: Pos2,
    released: bool,
}

impl FrameDrag {
    /// Only the title, strip and edges take precedence. An empty interior must not
    /// obscure a handle on a larger frame underneath it.
    fn hit(parts: &[AnnotationRect], title: Option<u64>, at: Pos2, target: f32) -> Option<Self> {
        let reach = target * 0.5;
        let mut body = None;
        for part in parts.iter().rev() {
            let rect = part.screen;
            let AnnotationKey::Backdrop(id) = part.key else {
                if rect.contains(at) {
                    return None;
                }
                continue;
            };
            let action = if title == Some(id) && at.y < rect.top() {
                Action::Move
            } else if !rect.expand(reach).contains(at) {
                continue;
            } else if let Some(handle) = Handle::at(rect, at, reach) {
                Action::Resize(handle)
            } else if at.y - rect.top() <= reach + target {
                // Leave a slim drag strip below the resize zone, even when the title is hidden.
                Action::Move
            } else {
                Action::Sweep
            };
            let drag = Self { id, action, original: part.graph, origin: at, released: false };
            if !drag.sweeps() {
                return Some(drag);
            }
            body = Some(drag);
        }
        body
    }

    pub(super) fn sweeps(&self) -> bool {
        matches!(self.action, Action::Sweep)
    }
}

impl GraphView {
    /// A press on a frame belongs to its move, resize or interior sweep until release.
    /// The interior sweep paints and selects from the published geometry itself.
    pub(crate) fn frame_owns_press(&self) -> bool {
        self.frame_drag.is_some()
    }

    /// NodeGraph treats a frame title and the outside half of a handle as blank canvas.
    /// Its marquee writes directly to the wire binding before we can filter its node events.
    pub(crate) fn bind_wires<'a>(&self, wires: &'a mut Selection<u64>) -> Bind<'a, Selection<u64>> {
        if self.frame_owns_press() { Bind::given(wires.clone()) } else { Bind::bound(wires) }
    }

    pub(super) fn route_frame_input(&mut self, response: &mut NodeGraphResponse<()>, view: &CanvasView, grid: Option<u32>, over_node: impl Fn(Pos2) -> bool) {
        self.hovered_frame = None;
        if response.annotation_rects.is_empty() && self.frame_drag.is_none() {
            return;
        }
        let canvas = &response.collection.response;
        let ctx = &canvas.ctx;
        let (pos, pressed, down, released, menu) = ctx.input(|input| {
            let pointer = &input.pointer;
            (pointer.interact_pos(), pointer.primary_pressed(), pointer.primary_down(), pointer.primary_released(), pointer.secondary_clicked())
        });
        let env = Env::of_root(ctx);
        let hit = env.tokens.size.hit;
        if self.frame_drag.is_none() {
            let Some(at) = pos.filter(|&at| canvas.contains_pointer() && view.rect.contains(at) && (!down || pressed)) else { return };
            let Some(drag) = FrameDrag::hit(&response.annotation_rects, self.pointed_title, at, hit.target) else { return };
            let pointer = Rect::from_center_size(at, Vec2::splat(hit.target));
            if over_node(at)
                || self.hits_port(at)
                || self.pins.iter().any(|(_, rect)| rect.contains(at))
                || self.wires.iter().any(|(_, curve)| Rect::from_points(curve).intersects(pointer) && crosses(*curve, pointer))
            {
                return;
            }
            if !drag.sweeps() {
                self.hovered_frame = Some(drag.id);
            }
            if let Action::Resize(handle) = drag.action {
                cursor::request(ctx, handle.cursor().into(), CursorPriority::Part);
            }
            if menu {
                let selected = matches!(drag.action, Action::Move).then_some(AnnotationKey::Backdrop(drag.id));
                response.annotations.push(AnnotationEvent::Selected(selected));
            }
            if !pressed {
                return;
            }
            self.frame_drag = Some(drag);
            self.marquee_seed = None;
        }
        let Some(drag) = &mut self.frame_drag else { return };
        // The shared widget treats the entire backdrop as a move target, and the title as blank canvas.
        response.annotations.retain(|event| !matches!(event, AnnotationEvent::Selected(_) | AnnotationEvent::Move { .. } | AnnotationEvent::Resize { .. }));
        response.collection.events.retain(|event| !matches!(event, CollectionEvent::Selection { .. } | CollectionEvent::Move(_)));
        if !released && self.primary_origin.is_none() {
            self.frame_drag = None;
            self.resizing = None;
            self.moving = None;
            return;
        }
        drag.released = released;
        let key = AnnotationKey::Backdrop(drag.id);
        if drag.sweeps() {
            if pressed {
                response.annotations.push(AnnotationEvent::Selected(None));
                let mods = craft_ui::runtime::pointer::mods(ctx);
                if !mods.shift && !mods.cmd && !self.subtract {
                    response.collection.events.push(CollectionEvent::Selection {
                        change: SelectionChange::Set(Vec::new()),
                        by: LeadSource::Pointer,
                        mods: craft_keymap::Mods::NONE,
                    });
                }
            }
            if let Some(at) = pos.filter(|_| ctx.input(|i| i.pointer.is_decidedly_dragging())) {
                let rect = Rect::from_two_pos(drag.origin, view.rect.clamp(at));
                let path = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
                let stroke = egui::Stroke::new(env.tokens.stroke.thin, craft_ui::style::rgba_color(env.tokens.color.accent.fill));
                let dash = env.tokens.stroke.dash.max(1.0);
                ctx.layer_painter(canvas.layer_id).with_clip_rect(view.rect).extend(egui::Shape::dashed_line(&path, stroke, dash, dash));
            }
            if released {
                self.frame_drag = None;
            }
            return;
        }
        self.hovered_frame = Some(drag.id);
        if let Action::Resize(handle) = drag.action {
            cursor::request(ctx, handle.cursor().into(), CursorPriority::Drag);
        } else if pressed {
            response.annotations.push(AnnotationEvent::Selected(Some(key)));
        }
        if let Some(at) = pos.filter(|at| self.resizing.is_some() || self.moving.is_some() || at.distance(drag.origin) > hit.slop) {
            let delta = view.unmap_vec(at - drag.origin);
            let delta = egui::vec2(delta.x as f32, delta.y as f32);
            if let Action::Resize(handle) = drag.action {
                // Match the shared backdrop's minimum without enlarging an already smaller frame.
                self.resizing = Some((drag.id, handle.resize(drag.original, delta, 2.0 * hit.target, grid)));
            } else {
                self.moving = Some((key, delta));
            }
        }
    }

    pub(in crate::graph) fn finish_frame_drag(&mut self) -> bool {
        if !self.frame_drag.as_ref().is_some_and(|drag| drag.released) {
            return false;
        }
        self.frame_drag = None;
        true
    }
}

//! Frame handles use screen points while resize bounds use graph units.

mod action;
mod frame_drag;
mod handle;
pub(super) use frame_drag::FrameDrag;

use action::Action;
use handle::Handle;

use super::{GraphView, crosses};
use craft_behavior::{CanvasView, CursorPriority, Selection, SelectionChange};
use craft_ui::contract::{Bind, CollectionEvent, LeadSource};
use craft_ui::graph::{AnnotationEvent, AnnotationKey, NodeGraphResponse};
use craft_ui::runtime::{cursor, env::Env};
use egui::{Pos2, Rect, Ui, Vec2};

impl GraphView {
    /// A move, resize or interior sweep owns the press until release.
    pub(crate) fn frame_owns_press(&self) -> bool {
        self.frame_drag.is_some()
    }

    /// NodeGraph writes the wire selection before frame hit testing decides who owns the press.
    pub(crate) fn bind_wires<'a>(&self, ui: &Ui, wires: &'a mut Selection<u64>, pending: &'a mut Option<Selection<u64>>) -> Bind<'a, Selection<u64>> {
        if self.frame_owns_press() {
            return Bind::given(wires.clone());
        }

        if ui.input(|input| input.pointer.primary_pressed()) {
            return Bind::bound(pending.insert(wires.clone()));
        }

        Bind::bound(wires)
    }

    /// A frame move or resize preserves the selection. A frame sweep handles its own modifiers.
    pub(crate) fn apply_wire_press(&self, wires: &mut Selection<u64>, pending: Option<Selection<u64>>) {
        if !self.frame_owns_press()
            && let Some(selection) = pending
        {
            *wires = selection;
        }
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
            // A batched move may already have left the canvas
            let origin = if pressed { self.primary_origin } else { pos.filter(|_| !down) };
            let Some(at) = origin.filter(|&at| view.rect.contains(at)) else { return };

            // A floating control can cover the press even when the pointer has since left it
            let covered =
                if pos == Some(at) { !canvas.contains_pointer() } else { ctx.layer_id_at(at).is_some_and(|layer| layer.order > canvas.layer_id.order) };
            if !canvas.enabled() || covered {
                return;
            }

            let Some(drag) = FrameDrag::hit(&response.annotation_rects, self.pointed_title, at, hit.target) else { return };
            if drag.sweeps() && !pressed {
                return;
            }

            let pointer = Rect::from_center_size(at, Vec2::splat(hit.target));
            if over_node(at)
                || self.hits_port(at)
                || self.pins.iter().any(|(_, rect)| rect.contains(at))
                || self.wires.iter().any(|(_, curve)| Rect::from_points(curve).intersects(pointer) && crosses(*curve, pointer))
            {
                return;
            }

            if !pressed {
                self.hovered_frame = Some(drag.id);
                if let Action::Resize(handle) = drag.action {
                    cursor::request(ctx, handle.cursor().into(), CursorPriority::Part);
                }
                if menu && matches!(drag.action, Action::Move) {
                    response.annotations.push(AnnotationEvent::Selected(Some(AnnotationKey::Backdrop(drag.id))));
                }

                return;
            }

            self.frame_drag = Some(drag);
            self.marquee_seed = None;
        }

        let Some(drag) = &mut self.frame_drag else { return };

        // The shared widget treats the entire backdrop as a move target
        response.annotations.retain(|event| !matches!(event, AnnotationEvent::Selected(_) | AnnotationEvent::Move { .. } | AnnotationEvent::Resize { .. }));
        response.collection.events.retain(|event| !matches!(event, CollectionEvent::Selection { .. } | CollectionEvent::Move(_)));

        // Cancellation clears the press even when Escape and release arrive together
        if self.primary_origin.is_none() {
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

            // Egui defers drag recognition on the press pass, even for a complete gesture
            let dragging = ctx.input(|i| i.pointer.is_decidedly_dragging());
            if let Some(at) = pos.filter(|at| dragging || pressed && at.distance(drag.origin) > hit.slop) {
                let rect = Rect::from_two_pos(drag.origin, view.rect.clamp(at));
                drag.sweep = Some(rect);
                let path = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
                let stroke = egui::Stroke::new(env.tokens.stroke.thin, craft_ui::style::rgba_color(env.tokens.color.accent.fill));
                let dash = env.tokens.stroke.dash.max(1.0);
                ctx.layer_painter(canvas.layer_id).with_clip_rect(view.rect).extend(egui::Shape::dashed_line(&path, stroke, dash, dash));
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
                // Craft applies the backdrop minimum to the authored graph rectangle
                self.resizing = Some((drag.id, handle.resize(drag.original, delta, 2.0 * hit.target, grid)));
            } else {
                self.moving = Some((key, delta));
            }
        }
    }

    /// Use the same rectangle for drawing and hit testing, including the release pass.
    pub(super) fn frame_sweep(&self) -> Option<(Pos2, Option<Rect>)> {
        self.frame_drag.as_ref().filter(|drag| drag.sweeps()).map(|drag| (drag.origin, drag.sweep))
    }

    pub(in crate::graph) fn finish_frame_drag(&mut self) -> bool {
        if !self.frame_drag.as_ref().is_some_and(|drag| drag.released) {
            return false;
        }

        self.frame_drag = None;
        true
    }
}

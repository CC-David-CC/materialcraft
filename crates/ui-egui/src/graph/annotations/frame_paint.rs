//! Update the framework's original backdrop strokes below wires, cards, notes and pins.

use super::{AnnotationLayers, frame_rect};
use crate::MaterialCraftApp;
use crate::graph::{canvas::edge_fade, node_colors::NodeColors};
use craft_ui::graph::AnnotationKey;
use craft_ui::runtime::env::Env;
use craft_ui::style::{StyleCx, rgba_color};
use egui::{Shape, Stroke, StrokeKind, Ui, Vec2, vec2};

impl AnnotationLayers {
    pub(crate) fn style_frames(&self, app: &MaterialCraftApp, ui: &Ui, origin: Vec2) {
        if self.frames.is_empty() {
            return;
        }

        let ctx = ui.ctx();
        let env = Env::of(ui);
        let cx = StyleCx::of_env(ctx, &env);
        let colors = NodeColors::for_ports(&cx);
        let graphite = crate::appearance::is_graphite(&env);
        let fade = edge_fade(app, ctx, &env, "graph-frame-edge");
        let frames: Vec<_> = self
            .frames
            .iter()
            .map(|frame| {
                let selected = self.selected == Some(AnnotationKey::Backdrop(frame.id));
                let hovered = app.graph.hovered_frame == Some(frame.id) && app.graph.view_export.is_none();
                let edge = fade(frame.id, hovered, selected);
                let width = if graphite { edge.graphite_width() } else { env.tokens.stroke.thick };
                let stroke = Stroke::new(width, rgba_color(edge.ink(&cx, &colors)).gamma_multiply(edge.alpha));
                (frame_rect(frame).translate(origin), stroke)
            })
            .collect();

        // Each diagonal ends one frame even when backdrops share bounds
        let side = env.tokens.size.handle.md;
        let layers: Vec<_> = ctx.memory(|memory| memory.areas().child_layers(ui.layer_id()).collect());
        let mut pending = frames.as_slice();
        for layer in layers {
            if pending.is_empty() {
                break;
            }

            let scale = ctx.layer_transform_to_global(layer).unwrap_or_default().scaling;
            let pixel = 1.0 / (scale * ctx.pixels_per_point());
            ctx.graphics_mut(|graphics| {
                let Some(list) = graphics.get_mut(layer) else { return };
                for index in 0..list.next_idx().0 {
                    let Some((&(rect, stroke), rest)) = pending.split_first() else { break };
                    list.mutate_shape(egui::layers::ShapeIdx(index), |part| match &mut part.shape {
                        Shape::Rect(border) if border.rect == rect && border.stroke.width > 0.0 && (graphite || !stroke.is_empty()) => {
                            border.stroke = Stroke::new(stroke.width.max(pixel), stroke.color);
                            border.stroke_kind = StrokeKind::Middle;
                        }
                        Shape::Path(path) if path.points == [rect.max - vec2(side, 0.0), rect.max - vec2(0.0, side)] => {
                            part.shape = Shape::Noop;
                            pending = rest;
                        }
                        _ => {}
                    });
                }
            });
        }
    }
}

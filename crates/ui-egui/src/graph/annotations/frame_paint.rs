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

        // Craft paints each frame's fill, edge, optional description and diagonal in that order.
        // Consume one frame at each diagonal, even when two backdrops have identical bounds.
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

#[cfg(test)]
mod tests {
    use crate::graph::frames::Frames;
    use egui::{Color32, Event, Modifiers, Shape, Stroke};
    use serde_json::json;

    fn outline(frames: &mut Frames) -> Stroke {
        let shapes = frames.draw_frame(Vec::new(), Modifiers::NONE);
        let rect = frames.app.graph.frames[0].1;
        let mut stroke = None;
        let mut fill = None;
        for part in shapes {
            match part.shape {
                Shape::Rect(r) if r.rect.min.distance(rect.min) < 1.0 && r.rect.max.distance(rect.max) < 1.0 => {
                    if !r.stroke.is_empty() {
                        assert!(stroke.replace(r.stroke).is_none(), "frame feedback shares one edge");
                    }
                    if r.fill != Color32::TRANSPARENT {
                        fill = Some(r.fill);
                    }
                }
                Shape::Path(path) if path.points.len() == 2 => {
                    let grip = path.points[0].y - rect.bottom();
                    let end = path.points[1].x - rect.right();
                    assert!(grip.abs() > 0.5 || end.abs() > 0.5, "frame corner still shows a diagonal grip");
                }
                _ => {}
            }
        }
        assert_eq!(fill, Some(Color32::RED), "edge changes must preserve the authored tint");
        stroke.unwrap_or(Stroke::NONE)
    }

    #[test]
    fn frame_feedback_fades_like_a_node_without_a_corner_glyph() {
        let mut frames = Frames::new(materialcraft_engine::new_session());
        let added = frames.app.run("graph.frame.add", json!({"rect":[0,0,400,260],"description":"A note","color":[1,0,0,1]})).unwrap();
        frames.app.run("graph.annotation.select", json!({})).unwrap();
        frames.app.ui.frame_all = true;
        frames.run(Vec::new(), Modifiers::NONE);
        assert!(outline(&mut frames).is_empty());

        let over = frames.app.graph.frames[0].1.right_center();
        frames.run(vec![Event::PointerMoved(over)], Modifiers::NONE);
        let entering: Vec<_> = (0..8).map(|_| outline(&mut frames)).collect();
        let hover = entering.last().unwrap();
        assert_eq!(hover.color, Color32::WHITE);
        assert!(entering.iter().any(|stroke| stroke.color.a() > 0 && stroke.color.a() < hover.color.a()));

        frames.app.run("graph.annotation.select", json!({"kind":"frame","id":added["id"]})).unwrap();
        frames.run(vec![Event::PointerGone], Modifiers::NONE);
        let selected = outline(&mut frames);
        let env = craft_ui::runtime::env::Env::of_root(&frames.ctx);
        assert_eq!(selected.color, craft_ui::style::rgba_color(env.tokens.color.text.normal));
        assert!(hover.width > selected.width);

        frames.app.run("graph.annotation.select", json!({})).unwrap();
        let leaving: Vec<_> = (0..16).map(|_| outline(&mut frames).color.a()).collect();
        assert!(leaving.iter().any(|&alpha| alpha > 0 && alpha < selected.color.a()));
        assert_eq!(leaving.last(), Some(&0));
    }
}

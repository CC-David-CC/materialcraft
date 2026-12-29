//! Style the document text in its original layer, leaving Craft's annotation parts and access nodes intact.

use craft_ui::graph::{AnnotationKey, Backdrop, Note};
use craft_ui::runtime::env::Env;
use craft_ui::style::{StyleCx, rgba_color};
use egui::{Shape, Stroke, Ui, Vec2};

/// Craft uses the text colour as the sole selection cue for a note. Move that cue to an underline
/// and choose the ink against the canvas, including a theme's override of the graph ground.
pub(crate) fn style_text(ui: &Ui, origin: Vec2, frames: &[Backdrop<'_>], notes: &[Note<'_>], selected: Option<AnnotationKey>) -> Option<u64> {
    if notes.is_empty() && frames.is_empty() {
        return None;
    }
    let env = Env::of(ui);
    let cx = StyleCx::of_env(ui.ctx(), &env);
    let ink = cx.ink_on(crate::graph::canvas::ground(ui)).egui();
    let line = Stroke::new(cx.tokens.stroke.thin, rgba_color(cx.tokens.color.accent.indicator));
    let mut pending: Vec<_> = notes.iter().filter(|note| !note.text.trim().is_empty()).collect();
    let mut titles: Vec<_> = frames.iter().filter_map(|frame| frame.title.map(|title| (frame.id, title, frame.rect.translate(origin)))).collect();
    let mut headings = Vec::new();

    // Notes are document runs over the cards. Walk back from the top, consuming each note once
    // so an identical label underneath it keeps its own ink. Coordinates are local to the graph layer.
    let layers: Vec<_> = ui.ctx().memory(|memory| memory.areas().child_layers(ui.layer_id()).collect());
    ui.ctx().graphics_mut(|graphics| {
        for layer in layers {
            let Some(list) = graphics.get_mut(layer) else { continue };
            for index in (0..list.next_idx().0).rev() {
                if pending.is_empty() && titles.is_empty() {
                    return;
                }
                list.mutate_shape(egui::layers::ShapeIdx(index), |clipped| {
                    let Shape::Text(text) = &mut clipped.shape else { return };
                    if let Some(found) = pending.iter().rposition(|note| {
                        let rect = note.rect.translate(origin);
                        let inset = if env.direction.is_rtl() { (rect.width() - text.galley.size().x).max(0.0) } else { 0.0 };
                        let start = rect.min + egui::vec2(inset, 0.0);
                        text.pos.distance(start) <= 0.5 && text.galley.text() == note.text
                    }) {
                        let note = pending.swap_remove(found);
                        text.override_text_color = Some(ink);
                        if selected == Some(AnnotationKey::Note(note.id)) {
                            text.underline = line;
                        }
                    } else if let Some(found) = titles.iter().rposition(|&(_, title, rect)| {
                        let bounds = egui::Rect::from_min_size(text.pos, text.galley.size());
                        let edge = if env.direction.is_rtl() { bounds.right() - rect.right() } else { bounds.left() - rect.left() };

                        // The title starts one line above the frame, within two em even after line rounding
                        let height = rect.top() - bounds.top();
                        text.galley.job.wrap.max_rows == 1
                            && text.galley.text() == title
                            && edge.abs() <= 0.5
                            && height > 0.0
                            && height <= cx.tokens.typography.heading.size * 2.0
                    }) {
                        let (id, _, rect) = titles.swap_remove(found);
                        headings.push((id, layer, egui::layers::ShapeIdx(index), rect, text.galley.job.clone()));
                    }
                });
            }
        }
    });

    // Lay out at display scale for sharp glyphs. Keep the frame's one-line ellipsis and paragraph direction.
    let pointer = ui.input(|input| input.pointer.interact_pos());
    let mut pointed = None;
    for (id, layer, index, rect, job) in headings {
        let transform = ui.ctx().layer_transform_to_global(layer).unwrap_or_default();
        let scale = transform.scaling;
        let mut job = (*job).clone();
        for section in &mut job.sections {
            section.format.font_id = super::label_font(scale);
            section.format.line_height = None;
        }
        job.wrap.max_width = rect.width() * scale;
        let galley = ui.painter().layout_job(job);
        if !galley.mesh_bounds.is_finite() {
            continue;
        }

        let inset = if env.direction.is_rtl() { (rect.width() * scale - galley.size().x).max(0.0) } else { 0.0 };
        let at = rect.min * scale + egui::vec2(inset, -galley.size().y);
        // A title is above the backdrop's hit box. Use the displayed, ellipsized line, in paint order.
        let bounds = egui::Rect::from_min_size(at + transform.translation, galley.size());
        if pointed.is_none() && pointer.is_some_and(|at| bounds.contains(at)) {
            pointed = Some(id);
        }
        ui.ctx().graphics_mut(|graphics| {
            if let Some(list) = graphics.get_mut(layer) {
                list.mutate_shape(index, |clipped| {
                    if let Shape::Text(text) = &mut clipped.shape {
                        text.pos = at;
                        text.galley = galley;
                        text.override_text_color = Some(ink);
                        text.transform(egui::emath::TSTransform::from_scaling(scale.recip()));
                    }
                });
            }
        });
    }
    pointed
}

#[cfg(test)]
mod tests {
    use crate::graph::frames::Frames;
    use egui::{Color32, Modifiers, Shape};
    use serde_json::json;

    #[test]
    fn a_frame_heading_matches_the_pin_label_and_stays_above_its_description() {
        let mut frames = Frames::new(materialcraft_engine::new_session());
        let center = frames.app.ui.graph_camera.view(frames.app.graph.view).center;
        let (x, y) = (center.x - 120.0, center.y - 48.0);
        frames.app.run("graph.frame.add", json!({"rect": [x, y, 240, 160], "title": "Checkpoint", "description": "Details"})).unwrap();
        frames.app.run("graph.pin.add", json!({"at": [x + 24.0, y + 120.0], "name": "Waypoint"})).unwrap();
        frames.app.run("graph.annotation.select", json!({})).unwrap();

        let shapes = frames.draw_frame(Vec::new(), Modifiers::NONE);
        let label = |name: &str| {
            shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    Shape::Text(text) if text.galley.text() == name && frames.app.graph.view.contains(text.pos) => Some(text),
                    _ => None,
                })
                .unwrap()
        };
        let title = label("Checkpoint");
        let pin = label("Waypoint");
        assert_eq!(title.galley.job.sections[0].format.font_id, pin.galley.job.sections[0].format.font_id);
        assert!((title.galley.size().y - pin.galley.size().y).abs() < 0.5);
        assert!(title.pos.y + title.galley.size().y <= frames.app.graph.frames[0].1.top() + 0.5);
        assert!(frames.app.graph.frames[0].1.contains(label("Details").pos));
    }

    #[test]
    fn selecting_a_graph_comment_keeps_its_ink_and_distinguishes_it_from_its_neighbour() {
        let mut frames = Frames::new(materialcraft_engine::new_session());
        frames.app.run("graph.frame.add", json!({"rect": [0, 0, 400, 320]}));
        for y in [64, 200] {
            frames.app.run("graph.comment.add", json!({"at": [64, y], "text": "Shared note"}));
        }
        frames.app.ui.frame_all = true;
        frames.run(Vec::new(), Modifiers::NONE);
        let first = frames.app.graph.comments[0].1.center();
        frames.click(first, Modifiers::NONE);
        let shapes = frames.draw_frame(Vec::new(), Modifiers::NONE);
        let notes: Vec<_> = shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text() == "Shared note" && frames.app.graph.view.contains(text.pos) => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(notes.len(), 2);
        for text in &notes {
            let ink = text.override_text_color.unwrap_or(text.galley.job.sections[0].format.color);
            assert_eq!(ink, Color32::WHITE);
        }
        assert_eq!(notes.iter().filter(|text| !text.underline.is_empty()).count(), 1);
    }
}

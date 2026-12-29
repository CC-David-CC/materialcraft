//! Accessible layout beside a review capture. Coordinates are window-relative
//! egui points, as in kittest assertions. Multiply by pixels_per_point for the PNG.

use std::path::Path;

use egui::{Color32, Rect, Shape, accesskit::Role, emath::TSTransform};
use egui_kittest::{Harness, Node, kittest::NodeT as _};
use serde_json::{Value, json};

fn bounds(rect: Rect) -> Value {
    json!({
        "left": rect.left(), "top": rect.top(), "right": rect.right(), "bottom": rect.bottom(),
        "width": rect.width(), "height": rect.height(),
    })
}

/// Parent and dialog are indices in this snapshot. Skip anonymous containers
/// but carry their clipping through to the controls they contain.
fn visit(node: Node<'_>, clip: Rect, mut parent: Option<usize>, mut dialog: Option<usize>, nodes: &mut Vec<Value>, dialogs: &mut Rect) {
    let accessible = node.accesskit_node();
    if accessible.is_hidden() {
        return;
    }
    let role = accessible.role();
    // Node::rect applies the AccessKit transform and divides by the harness's
    // pixels per point. Structural parents need not have bounds of their own.
    let rect = accessible.has_bounds().then(|| node.rect()).filter(Rect::is_finite);
    let visible = rect.map(|r| r.intersect(clip));
    let label = accessible.label();
    if (role != Role::GenericContainer || label.is_some()) && visible.is_none_or(|r| r.is_positive()) {
        let id = nodes.len();
        if matches!(role, Role::Dialog | Role::AlertDialog) {
            dialog = Some(id);
            if let Some(rect) = visible {
                *dialogs = dialogs.union(rect);
            }
        }
        let value = if role == Role::PasswordInput { None } else { accessible.value() };
        nodes.push(json!({
            "id": id, "parent": parent, "dialog": dialog,
            "role": format!("{role:?}"), "label": label, "value": value,
            "rect": rect.map(bounds), "visible_rect": visible.map(bounds),
            "focused": accessible.is_focused(), "disabled": accessible.is_disabled(),
            "selected": accessible.is_selected(),
        }));
        parent = Some(id);
    }
    let clip = if accessible.clips_children() { visible.unwrap_or(clip) } else { clip };
    if clip.is_positive() && role != Role::PasswordInput {
        for child in node.children() {
            visit(child, clip, parent, dialog, nodes, dialogs);
        }
    }
}

/// Keep paint order. A chunk's child clip is in its parent's coordinate space,
/// while the additional transform applies only to the child's geometry.
fn measure(shape: &Shape, transform: TSTransform, clip: Rect, region: Rect, paint: &mut Vec<Value>) {
    let shown = clip.intersect(region);
    if !shown.is_positive() || !clip.is_finite() {
        return;
    }
    let intersects = |rect: Rect| rect.is_finite() && rect.intersect(shown).is_positive();
    match shape {
        Shape::Vec(items) => {
            for child in items {
                measure(child, transform, clip, region, paint);
            }
        }
        Shape::PaintChunk(items) => {
            for child in items.iter() {
                let clip = clip.intersect(transform * child.clip_rect);
                measure(&child.shape, transform * child.transform_after_tessellation, clip, region, paint);
            }
        }
        Shape::Text(text) => {
            let rect = transform * text.visual_bounding_rect();
            if intersects(rect) {
                paint.push(json!({"kind": "text", "rect": bounds(rect), "label": text.galley.text(), "clip": bounds(clip)}));
            }
        }
        Shape::Rect(face) => {
            let rect = transform * face.rect;
            if (face.fill != Color32::TRANSPARENT || !face.stroke.is_empty()) && intersects(rect) {
                paint.push(json!({
                    "kind": "rect", "rect": bounds(rect), "clip": bounds(clip),
                    "fill": face.fill.to_srgba_unmultiplied(), "stroke": face.stroke.color.to_srgba_unmultiplied(),
                    "stroke_width": face.stroke.width * transform.scaling,
                }));
            }
        }
        _ => {}
    }
}

pub(crate) fn record<S>(h: &Harness<'_, S>, directory: &Path, name: &str) {
    let viewport = h.ctx.viewport_rect();
    let mut nodes = Vec::new();
    let mut dialogs = Rect::NOTHING;
    visit(h.root(), viewport, None, None, &mut nodes, &mut dialogs);
    // Include a small margin to catch edges that spill outside the dialog.
    let region = if dialogs.is_positive() { dialogs.expand(16.0) } else { viewport };
    let mut paint = Vec::new();
    for part in &h.output().shapes {
        measure(&part.shape, part.transform_after_tessellation, viewport.intersect(part.clip_rect), region, &mut paint);
    }
    let layout = json!({
        "pixels_per_point": h.ctx.pixels_per_point(),
        "viewport": bounds(viewport),
        "nodes": nodes,
        "paint": paint,
    });
    std::fs::create_dir_all(directory).unwrap();
    std::fs::write(directory.join(format!("{name}-bounds.json")), serde_json::to_vec(&layout).unwrap()).unwrap();
}

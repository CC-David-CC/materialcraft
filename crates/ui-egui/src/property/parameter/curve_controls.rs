//! Numeric edits act on the selected point. A broken tangent retains its authored
//! coordinates so reconnecting it restores the segment.
use super::{Sender, send};
use crate::{MaterialCraftApp, i18n::tr, properties::caption::checkbox_control};
use egui::Ui;
use materialcraft_engine::core::{Curve, Value};
use serde_json::json;

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, curve: &Curve, index: usize, out: Sender<'_>) {
    let Some(point) = curve.points.get(index) else { return };
    let edits = checkbox_control(ui, tr("Lock point position"), point.locked, true);
    send(app, out, &edits, |locked| {
        let mut updated = curve.clone();
        updated.points[index].locked = *locked;
        json!(Value::Curve(updated))
    });

    crate::properties::enabled_fields(ui, !point.locked, |ui| {
        let edits =
            crate::value_editor::component_sliders(ui, &Value::Float2([point.x, point.y]), Some(&["Input level", "Output level"]), 0.0..=1.0, 0.0..=1.0);
        send(app, out, &edits, |value| {
            let mut updated = curve.clone();
            if let Value::Float2([x, y]) = *value {
                let left = index.checked_sub(1).and_then(|i| curve.points.get(i)).map_or(0.0, |p| p.x);
                let right = curve.points.get(index + 1).map_or(1.0, |p| p.x);
                if x != point.x {
                    updated.points[index].x = x.max(left).min(right);
                }
                updated.points[index].y = y;
            }
            json!(Value::Curve(updated))
        });
    });

    for left in [true, false] {
        let (authored, broken, automatic, break_label, axes) = if left {
            (point.left, point.left_broken, "Automatic left tangent", "Break left tangent", ["Left tangent X", "Left tangent Y"])
        } else {
            (point.right, point.right_broken, "Automatic right tangent", "Break right tangent", ["Right tangent X", "Right tangent Y"])
        };
        let handle =
            if left { index.checked_sub(1).and_then(|i| curve.segment(i)).map(|segment| segment[2]) } else { curve.segment(index).map(|segment| segment[1]) };
        let Some(position) = authored.or(handle) else { continue };
        ui.push_id(left, |ui| {
            let edits = checkbox_control(ui, tr(break_label), broken, true);
            send(app, out, &edits, |broken| {
                let mut updated = curve.clone();
                if left {
                    updated.points[index].left_broken = *broken;
                } else {
                    updated.points[index].right_broken = *broken;
                }
                json!(Value::Curve(updated))
            });
            let edit_handle = |next| {
                let mut updated = curve.clone();
                if left {
                    updated.points[index].left = next;
                } else {
                    updated.points[index].right = next;
                }
                json!(Value::Curve(updated))
            };
            let edits = checkbox_control(ui, tr(automatic), authored.is_none(), !broken);
            send(app, out, &edits, |automatic| edit_handle((!*automatic).then_some(position)));
            crate::properties::enabled_fields(ui, !broken, |ui| {
                let edits =
                    crate::value_editor::component_sliders(ui, &Value::Float2(position), Some(&axes), 0.0..=1.0, f64::from(f32::MIN)..=f64::from(f32::MAX));
                send(app, out, &edits, |value| edit_handle(if let Value::Float2(xy) = value { Some(*xy) } else { authored }));
            });
        });
    }
}

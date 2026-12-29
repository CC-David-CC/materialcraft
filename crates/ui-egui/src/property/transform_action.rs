//! Rotate, mirror and scale the displayed output of a node with a 2×2 transform matrix.

use crate::{MaterialCraftApp, i18n::tr};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::Row;
use egui::Ui;
use materialcraft_engine::core::{NodeId, Value};
use serde_json::json;

/// One action in output space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TransformAction {
    Rotate(f32),
    QuarterTurnClockwise,
    HalfTurn,
    QuarterTurnCounterClockwise,
    /// Stretch the width and height by these factors (2 doubles the drawn size)
    Stretch(f32, f32),
    MirrorHorizontal,
    MirrorVertical,
}

/// SBS stores columns consecutively. The sampler maps (x, y) to (a·x + c·y, b·x + d·y).
fn product([a, b, c, d]: [f32; 4], [p, q, r, s]: [f32; 4]) -> [f32; 4] {
    [a * p + c * q, b * p + d * q, a * r + c * s, b * r + d * s]
}

/// Compose a gesture in output space with the current sampling matrix.
pub(crate) fn apply(action: TransformAction, matrix: [f32; 4]) -> [f32; 4] {
    let delta = match action {
        TransformAction::Rotate(degrees) => {
            let (sin, cos) = degrees.rem_euclid(360.0).to_radians().sin_cos();
            [cos, -sin, sin, cos]
        }

        // Keep quarter turns exact so axis-aligned sampling remains available
        TransformAction::QuarterTurnClockwise => [0.0, -1.0, 1.0, 0.0],
        TransformAction::HalfTurn => [-1.0, 0.0, 0.0, -1.0],
        TransformAction::QuarterTurnCounterClockwise => [0.0, 1.0, -1.0, 0.0],
        TransformAction::Stretch(width, height) => {
            // Scaling one dimension leaves the other column intact, including at zero width
            let scale = |v: f32, by: f32| if v == 0.0 { 0.0 } else { (v / by).clamp(f32::MIN, f32::MAX) };
            return [scale(matrix[0], width), scale(matrix[1], width), scale(matrix[2], height), scale(matrix[3], height)];
        }
        TransformAction::MirrorHorizontal => [-1.0, 0.0, 0.0, 1.0],
        TransformAction::MirrorVertical => [1.0, 0.0, 0.0, -1.0],
    };
    product(matrix, delta).map(|v| v.clamp(f32::MIN, f32::MAX))
}

/// The action buttons under a transform matrix row. A click writes the combined matrix through `graph.node.param`.
pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, node: NodeId, parameter: &str, current: &Value) {
    let Some(matrix) = current.as_vec4().filter(|_| matches!(current, Value::Float4(_))) else { return };
    let mut picked = None;
    let key = ui.make_persistent_id((materialcraft_engine::GraphTarget::active(&app.session), node, parameter, "transform actions"));
    let mut draft = app.controls_for(node).transforms.get(&key).copied().unwrap_or([0.0, 100.0, 100.0]);
    for (i, (caption, action)) in [("Angle (degrees)", "Apply angle"), ("Width (%)", "Apply width"), ("Height (%)", "Apply height")].into_iter().enumerate() {
        ui.push_id(action, |ui| {
            super::caption::variable(ui, tr(caption), false);
            craft_ui::layout_components::Grid::new(super::FIELD_AND_ACTION).fill_width().show(ui, |ui, _| {
                let mut number = Some(draft[i]);
                let _ = craft_ui::text::NumberField::new(tr(caption), Bind::bound(&mut number))
                    .step(1.0)
                    .range(f64::from(f32::MIN)..=f64::from(f32::MAX))
                    .fixed_decimals(2)
                    .sizing(Sizing::FillWidth)
                    .show(ui);
                if let Some(value) = number {
                    draft[i] = value;
                }
                if Button::new(tr(action)).show(ui).clicked() {
                    let value = draft[i] as f32;
                    picked = Some(match i {
                        0 => TransformAction::Rotate(value),
                        1 => TransformAction::Stretch(value / 100.0, 1.0),
                        _ => TransformAction::Stretch(1.0, value / 100.0),
                    });
                }
            });
        });
    }
    app.controls_for(node).transforms.insert(key, draft);
    let mut buttons = |ui: &mut Ui, actions: &[(&'static str, TransformAction)]| {
        let _ = Row::new().show(ui, |ui, _| {
            for (label, action) in actions {
                if Button::new(tr(label)).show(ui).clicked() {
                    picked = Some(*action);
                }
            }
        });
    };

    // Keep the direction visible in a narrow Properties panel
    buttons(ui, &[("Rotate 90° clockwise", TransformAction::QuarterTurnClockwise)]);
    buttons(ui, &[("Rotate 180°", TransformAction::HalfTurn)]);
    buttons(ui, &[("Rotate 90° counter-clockwise", TransformAction::QuarterTurnCounterClockwise)]);
    buttons(ui, &[("Mirror horizontally", TransformAction::MirrorHorizontal), ("Mirror vertically", TransformAction::MirrorVertical)]);
    buttons(ui, &[("Twice the size", TransformAction::Stretch(2.0, 2.0)), ("Half the size", TransformAction::Stretch(0.5, 0.5))]);
    if let Some(action) = picked {
        let [a, b, c, d] = apply(action, matrix);

        // Each click is its own undo step, even on the same matrix
        let _ = crate::edit_commit::run_alone(app, "graph.node.param", json!({"id": node.0, "param": parameter, "value": {"t": "float4", "v": [a, b, c, d]}}));
    }
}

#[cfg(test)]
mod tests {
    use super::{TransformAction, apply};

    const IDENTITY: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

    fn close(left: [f32; 4], right: [f32; 4]) -> bool {
        left.iter().zip(right).all(|(l, r)| (l - r).abs() < 1e-5)
    }

    #[test]
    fn turns_and_mirrors_act_on_the_displayed_pixels() {
        use materialcraft_engine::{
            core::{OutputFormat, Value},
            image::Image,
            nodes::{CookContext, find},
        };
        use std::collections::BTreeMap;

        let transform = find("transformation").unwrap();
        let source = Image::gray(4, 4, |x, y| (4 * y + x) as f32 / 16.0);
        let render = |matrix| {
            let params = BTreeMap::from([("matrix".into(), Value::Float4(matrix)), ("filtering".into(), Value::Enum(1))]);
            (transform.cook)(&CookContext {
                w: 4,
                h: 4,
                seed: 0,
                format: OutputFormat::F32,
                tile: false,
                inputs: &[Some(source.clone())],
                input_formats: &[OutputFormat::F32],
                params: &params,
                resource: &|_| None,
                vars: &BTreeMap::new(),
            })
            .unwrap()
            .remove(0)
        };

        // Swapping the axes and scaling just one makes the order of composition observable
        let matrix = [0.0, 1.0, 0.5, 0.0];
        let before = render(matrix);
        let horizontal = render(apply(TransformAction::MirrorHorizontal, matrix));
        let vertical = render(apply(TransformAction::MirrorVertical, matrix));
        let clockwise = render(apply(TransformAction::QuarterTurnClockwise, matrix));
        let counter = render(apply(TransformAction::QuarterTurnCounterClockwise, matrix));
        for y in 0..4 {
            for x in 0..4 {
                assert_eq!(horizontal.get_gray(x, y, false), before.get_gray(3 - x, y, false));
                assert_eq!(vertical.get_gray(x, y, false), before.get_gray(x, 3 - y, false));
                assert_eq!(clockwise.get_gray(x, y, false), before.get_gray(y, 3 - x, false));
                assert_eq!(counter.get_gray(x, y, false), before.get_gray(3 - y, x, false));
            }
        }
        let full_turn = (0..4).fold(matrix, |m, _| apply(TransformAction::QuarterTurnClockwise, m));

        assert_eq!(full_turn, matrix, "four turns retain exact axis alignment");
    }

    #[test]
    fn actions_combine_with_the_current_matrix() {
        let rotated = apply(TransformAction::Rotate(30.0), IDENTITY);
        let (sin, cos) = 30.0f32.to_radians().sin_cos();

        assert!(close(rotated, [cos, -sin, sin, cos]));
        assert!(close(apply(TransformAction::Stretch(2.0, 1.0), rotated), [cos / 2.0, -sin / 2.0, sin, cos]));
        assert!(apply(TransformAction::Stretch(0.0, 1.0), rotated).iter().all(|v| v.is_finite()));

        // Two quarter turns make a half turn, and a half turn twice is the identity again
        let quarter = apply(TransformAction::QuarterTurnClockwise, IDENTITY);

        assert!(close(apply(TransformAction::QuarterTurnClockwise, quarter), apply(TransformAction::HalfTurn, IDENTITY)));
        assert!(close(apply(TransformAction::HalfTurn, apply(TransformAction::HalfTurn, IDENTITY)), IDENTITY));

        // A mirror undoes itself; a stretch is undone by its inverse
        assert!(close(apply(TransformAction::MirrorHorizontal, apply(TransformAction::MirrorHorizontal, quarter)), quarter));
        assert!(close(apply(TransformAction::Stretch(0.5, 0.5), apply(TransformAction::Stretch(2.0, 2.0), quarter)), quarter));

        // Drawing twice as large shrinks the sampled area: the matrix entries halve
        let doubled = apply(TransformAction::Stretch(2.0, 2.0), IDENTITY);

        assert!(doubled[0] < IDENTITY[0] && doubled[3] < IDENTITY[3]);
    }
}

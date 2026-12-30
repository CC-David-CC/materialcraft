//! Local output exponents shared by material graphs and image nodes.

use super::parameter;
use crate::{
    MaterialCraftApp, edit_commit,
    i18n::{tr, trf},
};
use craft_behavior::Proposal;
use craft_ui::contract::{Bind, Props as _, Show as _, Sizing};
use craft_ui::display::{Shade, Text};
use craft_ui::runtime::env::Env;
use egui::{Rect, Ui, vec2};
use materialcraft_engine::core::{MAX_SIZE_LOG2, MIN_SIZE_LOG2, ParameterInheritance, SizeMode};

/// The two halves of the relative track cover reciprocal scale factors, so the centre is always 1:1.
const RELATIVE_LIMIT: i32 = 12;

pub(super) fn initial(current: SizeMode, size: [i32; 2], mode: ParameterInheritance) -> [i32; 2] {
    const DEFAULT_ABSOLUTE_EXPONENT: i32 = 8;
    match (current, mode) {
        (SizeMode::Absolute, ParameterInheritance::Absolute) => size,
        (_, ParameterInheritance::Absolute) => [DEFAULT_ABSOLUTE_EXPONENT; 2],
        (SizeMode::Absolute, _) => [0; 2],
        _ => size,
    }
}

/// Link state belongs to the inspector. Only a change to the exponents enters history.
pub(super) fn show(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    size: [i32; 2],
    mode: SizeMode,
    linked: bool,
    command: &str,
    params: impl Fn([i32; 2]) -> serde_json::Value,
) -> bool {
    let mut next = linked;
    let labels = [tr("Width"), tr("Height")];
    let (low, high) = match mode {
        SizeMode::Absolute => (MIN_SIZE_LOG2 as i32, MAX_SIZE_LOG2 as i32),
        _ => (-RELATIVE_LIMIT, RELATIVE_LIMIT),
    };
    // The model also accepts +13. Keep it available through the editor and display existing files faithfully.
    // Reserve the widest translated suffix before either slider moves, including the typed upper bound.
    let samples = [low, high, MAX_SIZE_LOG2 as i32].map(|value| readout(value, mode));
    let axes = AxisRows::new(ui, &labels, &samples, true);
    for (axis, label) in labels.into_iter().enumerate() {
        let enabled = !linked || axis == 0;
        let field = axes.row(ui, axis, label, &readout(size[axis], mode), enabled);
        let slider = parameter::slider(label, f64::from(size[axis]), f64::from(low)..=f64::from(high), 0)
            .typed_range(f64::from(low)..=f64::from(MAX_SIZE_LOG2))
            .field_sizing(Sizing::Content)
            .enabled(enabled);
        let events = super::slider_events(ui, |ui| slider.show_at(ui, field));
        let _ = edit_commit::send(app, &events, command, |exponent| {
            let mut edited = size;
            edited[axis] = exponent.round() as i32;
            if linked {
                edited[1] = edited[0];
            }
            params(edited)
        });
    }
    let label = tr("Link width and height");
    crate::app_icons::link_toggle(label, Bind::bound(&mut next))
        .size(craft_theme::ControlSize::Sm)
        .glyphs(craft_ui::style::GlyphRole::Tool)
        .tooltip(label)
        .show_at(ui, axes.link());

    if next && !linked && size[0] != size[1] {
        return edit_commit::run_alone(app, command, params([size[0]; 2])).is_some();
    }

    next
}

fn readout(exponent: i32, mode: SizeMode) -> String {
    let low = if mode == SizeMode::Absolute { MIN_SIZE_LOG2 as i32 } else { -RELATIVE_LIMIT };
    let bounded = exponent.clamp(low, MAX_SIZE_LOG2 as i32);
    if mode == SizeMode::Absolute {
        trf("{pixels} px", &[("pixels", &(1u32 << bounded))])
    } else {
        let format = match (mode, bounded < 0) {
            (SizeMode::RelativeToInput, true) => "Input / {factor}",
            (SizeMode::RelativeToInput, false) => "Input x {factor}",
            (_, true) => "Parent / {factor}",
            (_, false) => "Parent x {factor}",
        };
        trf(format, &[("factor", &(1u32 << bounded.unsigned_abs()))])
    }
}

/// A slider field's ideal width is a full track plus a number. Give both axes
/// the same actual track space, reserving the readouts and one square link first.
pub(crate) struct AxisRows {
    rect: Rect,
    side: f32,
    pitch: f32,
    link_side: f32,
    gap: f32,
    caption: f32,
    suffix: f32,
    fields: f32,
    stacked: bool,
}

impl AxisRows {
    pub(crate) fn new(ui: &mut Ui, labels: &[&str], readouts: &[String], link: bool) -> Self {
        let tokens = &Env::of(ui).tokens;
        let side = tokens.size.control.md;
        let link_side = tokens.size.control.sm;
        let pitch = side + tokens.space.gap.tight * 0.5;
        let gap = tokens.space.gap.tight;
        let width = ui.available_width();
        let measure = |text: &str| Text::new(text.to_owned()).measure_in(ui, Proposal::Ideal).x.ceil();
        let caption = labels.iter().map(|label| measure(label)).fold(0.0, f32::max);
        let suffix = readouts.iter().map(|value| measure(value)).fold(0.0, f32::max);
        // Keep the value and its readout together, leaving a control gap before the independent link.
        let fields = if link { (width - link_side - tokens.space.gap.item).max(0.0) } else { width };
        // The signed exponent takes only three characters. Leave one more control for the track
        // before moving it to a separate line, even with the longest scale factor reserved.
        let least = if link { 3.0 * link_side } else { 6.0 * link_side };
        let stacked = fields < caption + suffix + 2.0 * gap + least;
        let height = pitch * labels.len() as f32 * if stacked { 2.0 } else { 1.0 } - (pitch - side);
        let (_, rect) = ui.allocate_space(vec2(width, height));
        Self { rect, side, pitch, link_side, gap, caption, suffix, fields, stacked }
    }

    fn link(&self) -> Rect {
        Rect::from_center_size(self.rect.right_center() - vec2(self.link_side / 2.0, 0.0), egui::Vec2::splat(self.link_side))
    }

    pub(crate) fn row(&self, ui: &mut Ui, index: usize, label: &str, readout: &str, enabled: bool) -> Rect {
        let top = self.rect.top() + self.pitch * index as f32 * if self.stacked { 2.0 } else { 1.0 };
        let row = Rect::from_min_size(egui::pos2(self.rect.left(), top), vec2(self.fields, self.side));
        let end = row.right() - self.suffix.min(self.fields);
        let cap = row.with_max_x((row.left() + self.caption).min(end));
        Text::new(label.to_owned()).show_at(ui, cap);
        if !readout.is_empty() {
            Text::new(readout.to_owned())
                .shade(Shade::Muted)
                .enabled(enabled || !crate::appearance::is_graphite(&Env::of(ui)))
                .show_at(ui, row.with_min_x(end));
        }
        if self.stacked { row.translate(vec2(0.0, self.pitch)) } else { row.with_min_x(cap.right() + self.gap).with_max_x(end - self.gap) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::{
        Harness,
        kittest::{NodeT as _, Queryable},
    };

    #[test]
    fn relative_output_size_keeps_one_track_for_both_sides_of_unity() {
        let app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let mut h = Harness::builder().with_size(vec2(320.0, 200.0)).with_context_setup(super::super::input::install_decimal_point_runtime).build_ui_state(
            |ui, (app, mode, value): &mut (MaterialCraftApp, SizeMode, i32)| {
                show(app, ui, [*value; 2], *mode, true, "graph.outputSize", |size| serde_json::json!({"value": size}));
            },
            (app, SizeMode::RelativeToParent, 0),
        );
        for (mode, name) in [(SizeMode::RelativeToParent, "Parent"), (SizeMode::RelativeToInput, "Input")] {
            h.state_mut().1 = mode;
            let mut initial = None;
            for (offset, scale) in [(0, "x 1"), (-12, "/ 4096"), (12, "x 4096"), (13, "x 8192")] {
                h.state_mut().2 = offset;
                h.run();
                let slider = h.get_by_role_and_label(Role::Slider, "Width");
                let track = slider.accesskit_node();
                assert_eq!(track.min_numeric_value(), track.max_numeric_value().map(|high| -high));
                assert_eq!(track.numeric_value(), Some(f64::from(offset.min(12))));
                assert_eq!(slider.rect(), *initial.get_or_insert(slider.rect()));
                assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Width").accesskit_node().numeric_value(), Some(f64::from(offset)));
                assert_eq!(h.query_all_by_role_and_label(Role::Label, &format!("{name} {scale}")).count(), 2);
            }
        }
    }
}

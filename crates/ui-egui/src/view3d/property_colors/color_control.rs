use super::super::area_edit::AreaEdit;
use super::{Channels, ColorModes, channels, eyedropper, gray_channel, mode_checkboxes};
use crate::{MaterialCraftApp, i18n::tr};
use craft_behavior::value::{EditEvent, EditEvents, Mixed};
use craft_color_ui::ui::{ColorRamp, RampKind, RampPick};
use craft_theme::Srgba;
use craft_ui::choice::Swatch;
use craft_ui::contract::{Bind, Gap, MemoProps, MemoView, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::Env;
use egui::Ui;
use materialcraft_engine::image::{linear_to_srgb, srgb_to_linear};

pub(super) struct ColorControl {
    pub(super) id: egui::Id,
    pub(super) color: Srgba,
    pub(super) graph_channels: bool,
    pub(super) channels: Channels,
    pub(super) events: EditEvents<Srgba>,
}

/// Inline channel controls often share an inspector with other colors or
/// numeric sliders. Editing a different value leaves this group unchanged.
#[derive(MemoProps)]
struct ChannelFields<'a> {
    rgba: [f32; 4],
    remembered: [f32; 2],
    switches: [bool; 4],
    kind: u8,
    language: &'static str,
    #[memo_props(covered_by = "rgba", reason = "the fields read this color, channel layout and switches and send changes to the control")]
    control: &'a mut ColorControl,
    #[memo_props(covered_by = "switches", reason = "the inline fields use the switches and remembered hue and saturation, independent of the popup area")]
    modes: &'a mut ColorModes,
}

impl ColorControl {
    pub(super) fn new(id: egui::Id, color: Srgba, channels: Channels, graph_channels: bool) -> Self {
        Self { id, color, channels, graph_channels, events: EditEvents::new() }
    }

    /// Graph thumbnails and the default 2D view show stored levels directly.
    /// Interpret the same levels as linear light only when sRGB is unchecked.
    pub(super) fn preview(&self, color: Srgba, modes: &ColorModes) -> Srgba {
        if self.graph_channels && !modes.srgb { Srgba::from_rgb_array(color.to_rgb_array().map(linear_to_srgb)).with_alpha(color.a) } else { color }
    }

    pub(super) fn stored(&self, color: Srgba, modes: &ColorModes) -> Srgba {
        if self.graph_channels && !modes.srgb { Srgba::from_rgb_array(color.to_rgb_array().map(srgb_to_linear)).with_alpha(color.a) } else { color }
    }

    pub(super) fn picked(&self, sample: Srgba, modes: &ColorModes) -> Srgba {
        self.stored(sample.with_alpha(super::pick_alpha(self.color)), modes)
    }

    /// Keep the exact pointer sample until release. Converting through the document's
    /// linear channels can round it enough for the picker to cancel its own edit.
    pub(super) fn area_edit<T>(&self, values: T, picked: Srgba) -> AreaEdit<T> {
        let after = match self.channels {
            Channels::Gray => Srgba::from_rgb_array([(picked.r + picked.g + picked.b) / 3.0; 3]),
            _ if !self.graph_channels => Srgba::from_rgb_array(picked.to_rgb_array().map(|v| linear_to_srgb(srgb_to_linear(v)))).with_alpha(picked.a),
            _ => picked,
        };
        AreaEdit { values, before: self.color, after }
    }

    pub(super) fn set(&mut self, color: Srgba) {
        let color = match self.channels {
            Channels::Rgb => color.with_alpha(self.color.a),
            _ => color,
        };
        self.events.push(EditEvent::set(Mixed::Same(self.color), color, tr("Color").into(), None));
    }

    /// Returns whether the swatch opened the full editor.
    pub(super) fn row(&mut self, app: &mut MaterialCraftApp, ui: &mut Ui, label: &str, modes: &mut ColorModes) -> bool {
        let mut open = false;
        let color = self.color;
        modes.remember(self.preview(color, modes));
        Stack::new().fill_width().show(ui, |ui, _| {
            Row::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                eyedropper(app, ui, self.id);
                // Read the actual RGBA through the well and alpha track. Show the RGB unobscured
                // by the checker even for low-opacity frame fills.
                let preview = self.preview(color, modes);
                open = Swatch::new(label.to_owned(), preview).drawn(preview.with_alpha(1.0)).show(ui).clicked;
                let (name, kind) = if self.channels == Channels::Gray { ("Grayscale ramp", RampKind::Between) } else { ("Color spectrum", RampKind::Spectrum) };
                let visible = preview.with_alpha(1.0);
                let reading = modes.ramp_edit.and_then(|edit| edit.reading(color)).unwrap_or_else(|| RampPick::new(visible, false));
                let ramp = ColorRamp::new(tr(name), kind, Bind::given(reading)).marked([visible; 2]).sizing(Sizing::FillWidth).boxes(false).square_boxes(true);
                let picked = ramp.show(ui);
                preview_at_pointer(ui, &picked.edit.response, kind);
                if self.channels == Channels::Gray {
                    let rect = picked.edit.response.rect;
                    let x = egui::lerp(rect.x_range(), preview.r.clamp(0.0, 1.0));
                    let env = Env::of(ui);
                    let colors = &env.tokens.color;
                    let (fill, edge) = if crate::appearance::is_graphite(&env) {
                        (super::arrow_ink(ui, &env, &picked.edit.response), colors.line.knob_edge)
                    } else {
                        (craft_ui::style::rgba_color(colors.surface.control), colors.text.normal)
                    };
                    let h = (rect.height() * 0.25).max(env.tokens.stroke.thin);
                    let tip = egui::pos2(x, rect.bottom() - h);
                    ui.painter().add(egui::Shape::convex_polygon(
                        vec![tip, egui::pos2(x - h, rect.bottom()), egui::pos2(x + h, rect.bottom())],
                        fill,
                        egui::Stroke::new(env.tokens.stroke.thin, craft_ui::style::rgba_color(edge)),
                    ));
                }
                if picked.edit.events.ended().is_some() {
                    modes.ramp_edit = None;
                } else if let Some(pick) = picked.edit.events.value() {
                    modes.ramp_edit = Some(self.area_edit(*pick, self.picked(pick.color, modes)));
                }
                let edits = picked.edit.events.map(|pick| self.picked(pick.color, modes));
                self.events.extend(edits);
            });
            let id = self.id;
            let fields = ChannelFields {
                rgba: self.color.to_array(),
                remembered: [modes.hue, modes.saturation],
                switches: [modes.srgb, modes.float, modes.hsv, self.graph_channels],
                kind: self.channels as u8,
                language: crate::i18n::current().code,
                control: self,
                modes,
            };
            let layout = egui::Id::unique((fields.kind, fields.switches, fields.language));
            MemoView::new(("inline-channels", id), fields, |fields, ui| {
                let control = &mut *fields.control;
                let modes = &mut *fields.modes;
                Row::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                    mode_checkboxes(ui, modes, Some(control.channels));
                    if control.channels == Channels::Gray {
                        gray_channel(control, ui, modes);
                        return;
                    }

                    let hsv = modes.hsv;
                    Stack::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| channels(control, ui, modes, hsv, control.channels != Channels::Rgb));
                });
            })
            .layout_version(layout.value())
            .shown_out_of_view()
            .show(ui);
        });
        open
    }
}

/// Sample the same ramp as the editor without changing the binding as the pointer moves.
fn preview_at_pointer(ui: &Ui, response: &egui::Response, kind: RampKind) {
    if !response.hovered() && !response.dragged() {
        return;
    }
    let Some(pointer) = ui.ctx().pointer_hover_pos() else { return };
    let rect = response.rect;
    if !rect.is_positive() || !rect.contains(pointer) {
        return;
    }
    let position = (pointer - rect.min) / rect.size();
    let ends = [Srgba::rgb(0.0, 0.0, 0.0), Srgba::rgb(1.0, 1.0, 1.0)];
    let color = ColorRamp::color_at(kind, false, None, ends, position.x, position.y);
    let env = Env::of(ui);
    let tokens = &env.tokens;
    let layer = egui::LayerId::new(egui::Order::Tooltip, response.id.with("color-preview"));
    let painter = ui.ctx().layer_painter(layer);
    let side = tokens.size.control.md;
    let gap = tokens.space.gap.tight;
    let center = egui::pos2(pointer.x, rect.top() - gap - side * 0.5);
    let square = egui::Rect::from_center_size(center, egui::Vec2::splat(side));
    let radius = tokens.shape.radius.control;
    let ink = craft_ui::style::rgba_color(tokens.color.text.normal);
    painter.rect(square, radius, craft_ui::style::rgba_color(color.into()), egui::Stroke::new(tokens.stroke.thin, ink), egui::StrokeKind::Outside);
}

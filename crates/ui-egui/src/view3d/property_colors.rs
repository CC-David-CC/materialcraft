//! Shared property color controls, their floating editor, and the screen picker.
use craft_behavior::value::EditEvents;
use craft_behavior::{ColumnWidth, IconId, Proposal};
use craft_color_ui::ui::{AreaMode, AreaShape, ChannelRow, ChannelRule, ColorArea, ColorStrip, ScreenColorPicker, ScreenPick, ScreenPickerWords};
use craft_theme::{ModelValues, Srgba};
use craft_ui::choice::{Checkbox, SwatchFace};
use craft_ui::contract::{Bind, Gap, Pad, PadEdges, Props as _, Show as _, ShowContainer as _, Sizing, ThemeScope};
use craft_ui::dialog::Dialog;
use craft_ui::display::{Picture, PictureSize, Shade, Text};
use craft_ui::layout_components::{Grid, Row};
use craft_ui::list::{ThumbAspect, ThumbSize};
use craft_ui::runtime::commands::{ClipItem, ClipboardHandle};
use craft_ui::runtime::env::{Env, with_values};
use craft_ui::runtime::pointer;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::style::rgba_color;
use craft_ui::text::{NumberLook, TextField};
use egui::Ui;
use materialcraft_engine::image::{linear_to_srgb, srgb_to_linear};

use crate::{MaterialCraftApp, appearance::dialog, i18n::tr};

use super::{color_modes::ColorModes, color_target::ColorTarget};

mod channels;
mod color_control;
pub(crate) use channels::Channels;
use color_control::ColorControl;

const MAX_HUE_DEGREES: f32 = 359.0;

#[derive(Default)]
pub(super) struct PropertyColors {
    modes: [ColorModes; ColorTarget::ALL.len()],
    editor: Option<(u64, ColorTarget)>,
    pick: ScreenPick,
    material_editor: Option<egui::Id>,
    material_modes: std::collections::HashMap<(u64, egui::Id), ColorModes>,
}

pub(crate) fn refresh(app: &mut MaterialCraftApp, command: &str) {
    let session = &app.session;
    let modes = &mut app.view3d.property_colors.material_modes;
    match command {
        "file.reload" | "graph.delete" | "folder.remove" => modes.retain(|(document, _), _| *document != session.document_id),
        "package.close" | "package.closeAll" | "file.open" => modes.retain(|(document, _), _| session.package(*document).is_ok()),
        _ => {}
    }
}

pub(super) fn row(app: &mut MaterialCraftApp, ui: &mut Ui, target: ColorTarget) {
    let (enabled, color) = target.read(app);
    let mut modes = app.view3d.property_colors.modes[target as usize];
    let label = tr(if target == ColorTarget::CameraBackground { "Background Color" } else { "Color" });
    let mut control = ColorControl::new(egui::Id::unique((app.session.document_id, target)), color, Channels::Swatch, false);
    crate::properties::caption::compound_field(ui, label).id_salt(target.key()).enabled(enabled).show(ui, |ui, _| {
        if control.row(app, ui, label, &mut modes) {
            app.view3d.property_colors.editor = Some((app.session.document_id, target));
            app.view3d.property_colors.material_editor = None;
        }
    });
    target.edits(app, control.events);
    app.view3d.property_colors.modes[target as usize] = modes;
}

pub(crate) fn open(app: &mut MaterialCraftApp, ui: &Ui, owner: impl std::hash::Hash + std::fmt::Debug) {
    app.view3d.property_colors.material_editor = Some(ui.scope_id().with(("property-color", app.session.document_id, app.session.graph, owner)));
    app.view3d.property_colors.editor = None;
}

/// A color property. The document, owner and widget scope identify both its edit state and pending screen pick.
fn input(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    owner: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    color: Srgba,
    channels: Channels,
    graph_channels: bool,
) -> EditEvents<Srgba> {
    let id = ui.scope_id().with(("property-color", app.session.document_id, app.session.graph, owner));
    let mut control = ColorControl::new(id, color, channels, graph_channels);
    let key = (app.session.document_id, id);
    let mut modes =
        app.view3d.property_colors.material_modes.get(&key).copied().unwrap_or_else(|| ColorModes { float: true, hsv: true, ..ColorModes::default() });

    ui.push_id(id, |ui| {
        if control.row(app, ui, label, &mut modes) {
            app.view3d.property_colors.material_editor = Some(id);
            app.view3d.property_colors.editor = None;
        }
        // A measurement pass must not consume the pick before the real editor can apply it.
        if craft_ui::runtime::measure::effect(ui.ctx(), "Property color sample")
            && let Some(sample) = app.view3d.property_colors.pick.take(id)
        {
            control.set(control.picked(sample, &modes));
        }
        if app.view3d.property_colors.material_editor == Some(id) && !editor(app, ui, &mut control, &mut modes) {
            app.view3d.property_colors.material_editor = None;
        }
    });

    app.view3d.property_colors.material_modes.insert(key, modes);
    control.events
}

pub(crate) fn graph_input(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    owner: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    value: [f32; 4],
    channels: Channels,
) -> EditEvents<[f32; 4]> {
    let color = Srgba::from_array(value);
    let color = if channels == Channels::Rgb { color.with_alpha(1.0) } else { color };
    input(app, ui, owner, label, color, channels, true).map(|color| color.to_array())
}

/// Frame and material colors are stored as linear light, independent of the graph display mode.
pub(crate) fn linear_input(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    owner: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    color: Srgba,
    channels: Channels,
) -> EditEvents<Srgba> {
    let linear = color.to_rgb_array();
    let displayed = linear.map(linear_to_srgb);
    let swatch = Srgba::from_rgb_array(displayed).with_alpha(color.a);
    input(app, ui, owner, label, swatch, channels, false).map(|picked| {
        let rgb = picked.to_rgb_array();
        // A change to one channel must leave the others exact, including HDR values.
        let stored = std::array::from_fn(|i| if rgb[i] == displayed[i] { linear[i] } else { srgb_to_linear(rgb[i]) });
        Srgba::from_rgb_array(stored).with_alpha(picked.a)
    })
}

fn mode_checkboxes(ui: &mut Ui, modes: &mut ColorModes, inline_channels: Option<Channels>) {
    let env = Env::of(ui);
    let dark = crate::appearance::is_graphite(&env);
    let indicator = if dark { env.tokens.size.control.sm } else { Checkbox::new(Bind::given(false)).measure_in(ui, Proposal::Ideal).x };
    let gap = env.tokens.space.gap.inline;
    let caption = ["sRGB", "Float", "HSV"]
        .into_iter()
        .map(|name| if dark { crate::toolbar::checkbox::caption_size(ui, tr(name)).x } else { Text::new(tr(name)).measure_in(ui, Proposal::Ideal).x })
        .fold(0.0, f32::max);
    let width = indicator.ceil() + gap + caption.ceil() + gap;

    // Reserve one column beside inline sliders. The floating editor has its own row
    let stacked = inline_channels.is_some();
    let columns = vec![ColumnWidth::Fixed(width.ceil()); if stacked { 1 } else { 2 }];
    Grid::of_columns(columns).gap(if stacked { Gap::Tight } else { Gap::Row }).show(ui, |ui, _| {
        crate::toolbar::checkbox::bound(ui, tr("sRGB"), &mut modes.srgb);
        crate::toolbar::checkbox::bound(ui, tr("Float"), &mut modes.float);
        if inline_channels.is_some_and(|channels| channels != Channels::Gray) {
            crate::toolbar::checkbox::bound(ui, tr("HSV"), &mut modes.hsv);
        }
    });
}

/// A screen or spectrum pick must be visible even when the previous swatch was clear.
/// Keep intentional translucency such as a frame's default opacity.
fn pick_alpha(color: Srgba) -> f32 {
    if color.a > 0.0 { color.a } else { 1.0 }
}

fn eyedropper(app: &mut MaterialCraftApp, ui: &mut Ui, target: egui::Id) {
    let pick = &mut app.view3d.property_colors.pick;
    let available = pick.available(Env::of(ui).view().shell().caps);
    if crate::toolbar::option_button(IconId::new("mc-picker"))
        .label(tr("Pick color from screen"))
        .tooltip(tr("Pick color from screen"))
        .enabled(available && !pick.busy())
        .show(ui)
        .clicked()
    {
        pick.start(target);
    }
}

/// Change one normalized channel, leaving the others (including alpha) at their original precision.
fn replace(color: Srgba, modes: ColorModes, hsv: bool, index: usize, value: f32, hue_span: f32, graph_float: bool) -> Srgba {
    if index == 3 {
        return color.with_alpha(value);
    }

    if hsv {
        let mut model = modes.hsb(color);
        match index {
            0 => model.h = value * hue_span,
            1 => model.s = value,
            _ => model.b = value,
        }
        if graph_float && model.b > 1.0 {
            // The swatch conversion clamps brightness. Convert hue at unit brightness and restore the graph's range
            let brightness = model.b;
            model.b = 1.0;
            return Srgba::from_rgb_array(Srgba::from_hsb(model).to_rgb_array().map(|v| v * brightness)).with_alpha(color.a);
        }

        Srgba::from_hsb(model).with_alpha(color.a)
    } else {
        let mut rgb = color.to_rgb_array();
        rgb[index] = if modes.srgb { value } else { linear_to_srgb(value) };
        Srgba::from_rgb_array(rgb).with_alpha(color.a)
    }
}

fn arrow_ink(ui: &Ui, env: &Env, slider: &egui::Response) -> egui::Color32 {
    let pressed = ui.input(|i| i.pointer.primary_down()) && pointer::held_press_in(ui.ctx(), slider.id).is_some();
    let hovered = pressed || pointer::hovers(ui.ctx(), slider.id);
    crate::widgets::thumb_ink(env, slider, rgba_color(env.tokens.color.surface.knob), hovered, pressed)
}

/// Craft paints a halo behind channel arrows and fixed ink on the hue strip. Apply the
/// round slider's feedback to just the filled triangles, preserving their edges and tracks.
fn color_arrows<T: craft_ui::contract::Outcome>(ui: &mut Ui, show: impl FnOnce(&mut Ui) -> Option<T>) -> Option<T> {
    let env = Env::of(ui);
    if !crate::appearance::is_graphite(&env) || !env.enabled || env.read_only || craft_ui::runtime::measure::active(ui.ctx()) {
        return show(ui);
    }
    let layer = ui.layer_id();
    let first = ui.ctx().graphics(|layers| layers.get(layer).map_or(0, |list| list.next_idx().0));
    let output = show(ui)?;
    // The adjacent numeric editor in a channel row has its own hover and press.
    let child = craft_ui::contract::response_of(ui, output.response().id.with("slider"));
    let slider = child.as_ref().unwrap_or_else(|| output.response());
    if !slider.enabled() {
        return Some(output);
    }
    let colors = &env.tokens.color;
    let ink = arrow_ink(ui, &env, slider);
    let halo = rgba_color(colors.accent.soft);
    let face = rgba_color(if child.is_some() { colors.surface.knob } else { colors.text.normal });
    ui.ctx().graphics_mut(|layers| {
        let Some(list) = layers.get_mut(layer) else { return };
        // The halo can use the same accent as the thumb. It is painted behind the face.
        let mut found_face = false;
        for index in (first..list.next_idx().0).rev() {
            list.mutate_shape(egui::layers::ShapeIdx(index), |entry| {
                // A feathered triangle has a transparent outer vertex per corner.
                if let egui::Shape::Mesh(mesh) = &mut entry.shape
                    && mesh.texture_id == egui::TextureId::default()
                    && matches!(mesh.vertices.len(), 3 | 6)
                {
                    if child.is_some() && found_face && mesh.vertices[0].color == halo {
                        entry.shape = egui::Shape::Noop;
                    } else if mesh.vertices[0].color == face {
                        found_face = true;
                        if face == ink {
                            return;
                        }
                        for vertex in &mut std::sync::Arc::make_mut(mesh).vertices {
                            if vertex.color == face {
                                vertex.color = ink;
                            }
                        }
                    }
                }
            });
        }
    });
    Some(output)
}

/// A grayscale intensity uses the same byte/float field, gradient track and color-space switch as RGB.
fn gray_channel(control: &mut ColorControl, ui: &mut Ui, modes: &ColorModes) {
    let mut rule = ChannelRule::ALPHA;
    let max = if modes.float { 1.0 } else { 255.0 };
    rule.range = 0.0..=max;
    rule.step = if modes.float { 0.001 } else { 1.0 };
    rule.decimals = if modes.float { 3 } else { 0 };
    if modes.float {
        rule.round_trip_f32 = true;
        rule.track_range = Some(0.0..=1.0);
        rule.range = f64::from(f32::MIN)..=f64::from(f32::MAX);
    }
    let shown = f64::from(if control.graph_channels || modes.srgb { control.color.r } else { srgb_to_linear(control.color.r) }) * max;
    let shown = if modes.float { shown } else { shown.round() };
    let row = ChannelRow::new(tr("Grayscale"), Bind::given(shown), rule).short("L").track(vec![Srgba::BLACK, Srgba::WHITE]);
    if let Some(row) = color_arrows(ui, |ui| row.show(ui)) {
        crate::properties::slider_underline(ui, row.response.id);
        control.events.extend(row.events.map(|v| {
            let level = (v / max) as f32;
            Srgba::from_rgb_array([if control.graph_channels || modes.srgb { level } else { linear_to_srgb(level) }; 3])
        }));
    }
}

pub(crate) fn grayscale(app: &mut MaterialCraftApp, ui: &mut Ui, owner: impl std::hash::Hash + std::fmt::Debug, label: &str, level: f32) -> EditEvents<f32> {
    graph_input(app, ui, owner, label, [level, level, level, 1.0], Channels::Gray).map(|[r, g, b, _]| if r == g && g == b { r } else { (r + g + b) / 3.0 })
}

fn channels(control: &mut ColorControl, ui: &mut Ui, modes: &mut ColorModes, hsv: bool, alpha: bool) {
    let color = if hsv { control.preview(control.color, modes) } else { control.color };
    let alpha_name = if control.channels == Channels::Swatch { "Alpha (swatch only)" } else { "Alpha" };
    let model = modes.hsb(color);
    let graph_float = control.graph_channels && modes.float;
    let hue_span = if graph_float { 360.0 } else { MAX_HUE_DEGREES };
    let (names, values) = if hsv {
        ([("Hue", "H"), ("Saturation", "S"), ("Value", "V"), (alpha_name, "A")], [model.h.min(hue_span) / hue_span, model.s, model.b, color.a])
    } else {
        // Only numeric RGB channels switch spaces, picker colors stay encoded
        let rgb = color.to_rgb_array();
        let [red, green, blue] = if control.graph_channels || modes.srgb { rgb } else { rgb.map(srgb_to_linear) };

        ([("Red", "R"), ("Green", "G"), ("Blue", "B"), (alpha_name, "A")], [red, green, blue, color.a])
    };

    for (index, &(name, short)) in names.iter().take(if alpha { 4 } else { 3 }).enumerate() {
        let max = if modes.float {
            1.0
        } else if hsv && index == 0 {
            f64::from(MAX_HUE_DEGREES)
        } else {
            255.0
        };

        let mut rule = ChannelRule::ALPHA;
        rule.range = 0.0..=max;
        rule.step = if modes.float { 0.001 } else { 1.0 };
        rule.decimals = if modes.float { 3 } else { 0 };
        rule.round_trip_f32 = graph_float;
        if graph_float && hsv && index == 2 {
            rule.track_range = Some(0.0..=1.0);
            rule.range = 0.0..=f64::from(f32::MAX);
        } else if modes.float && !hsv && index < 3 && control.channels != Channels::Swatch {
            rule.round_trip_f32 = true;
            rule.track_range = Some(0.0..=1.0);
            rule.range = f64::from(f32::MIN)..=f64::from(f32::MAX);
        }
        let shown = f64::from(values[index]) * max;
        let shown = if modes.float { shown } else { shown.round() };

        const HUE_SECTORS: usize = 6;
        let count = if hsv && index == 0 { HUE_SECTORS } else { 1 };
        let base = ColorModes { srgb: control.graph_channels || modes.srgb, ..*modes };
        let stops = (0..=count)
            .map(|i| {
                let stop = replace(color, base, hsv, index, i as f32 / count as f32, hue_span, graph_float);
                if hsv { stop } else { control.preview(stop, modes) }
            })
            .collect();
        let row = ChannelRow::new(tr(name), Bind::given(shown), rule).short(short).track(stops).checker(index == 3);
        if let Some(edit) = color_arrows(ui, |ui| row.show(ui)) {
            crate::properties::slider_underline(ui, edit.response.id);
            if let Some(value) = edit.events.value()
                && hsv
            {
                if index == 0 {
                    modes.hue = (*value / max) as f32 * hue_span;
                }
                if index == 1 {
                    modes.saturation = (*value / max) as f32;
                }
            }
            let edits = edit.events.map(|v| {
                let updated = replace(color, base, hsv, index, (v / max) as f32, hue_span, graph_float);
                if hsv && index != 3 {
                    control.stored(updated, modes)
                } else if hsv {
                    control.color.with_alpha(updated.a)
                } else {
                    updated
                }
            });
            control.events.extend(edits);
        }
    }
}

pub(crate) fn windows(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let document = app.session.document_id;
    let state = &mut app.view3d.property_colors;
    state.pick.tick(ui.ctx(), document);
    ScreenColorPicker::new(&mut state.pick, "MaterialCraft").show(ui);
    let env = Env::of(ui);
    if let Some(message) = state.pick.take_status(&env.words::<ScreenPickerWords>()) {
        app.toast(env.view().resolve(&message.text).as_str(), true);
    }
    for target in ColorTarget::ALL {
        if let Some(sample) = app.view3d.property_colors.pick.take(egui::Id::unique((document, target))) {
            let (enabled, current) = target.read(app);
            if enabled {
                target.set(app, sample.with_alpha(pick_alpha(current)));
            }
        }
    }
    let Some((owner, target)) = app.view3d.property_colors.editor else { return };
    let (enabled, color) = target.read(app);
    if document != owner || !enabled {
        app.view3d.property_colors.editor = None;
        return;
    }

    let mut modes = app.view3d.property_colors.modes[target as usize];
    let mut control = ColorControl::new(egui::Id::unique((owner, target)), color, Channels::Swatch, false);
    let open = editor(app, ui, &mut control, &mut modes);
    app.view3d.property_colors.modes[target as usize] = modes;
    target.edits(app, control.events);
    if !open {
        app.view3d.property_colors.editor = None;
    }
}

/// Both the graph inspector and the 3D controls open this live, modeless editor.
/// A dock can override chrome and field colors, so restore the window theme here.
fn editor(app: &mut MaterialCraftApp, ui: &mut Ui, control: &mut ColorControl, modes: &mut ColorModes) -> bool {
    let mut open = true;
    let env = Env::of_root(ui.ctx());
    let tokens = &env.tokens;
    let graphite = crate::appearance::is_graphite(&env);
    let pad = if graphite { Pad::Regular } else { Pad::None };
    let gap = if graphite { Gap::Section } else { Gap::Item };
    let padding = if graphite { 2.0 * tokens.space.pad.regular } else { 0.0 };
    let width = dialog::columns_width(&env) + padding;
    let height = tokens.size.plot.width + tokens.space.gap.item + tokens.size.thumb.md + padding;
    // A graph swatch opens inside the narrow, scrolling Properties dock. Its measuring pass
    // can see stacked panes even when the floating editor has room for both side by side.
    // Keep the full two-column layout as the resize floor, bounded by the actual viewport.
    let title = craft_ui::style::StyleCx::of_env(ui.ctx(), &env).control().height + 2.0 * tokens.space.pad.dialog + tokens.stroke.thin + tokens.space.gap.row;
    let footer = tokens.space.gap.section + tokens.size.dialog.button_height + tokens.space.pad.regular + tokens.space.pad.dialog;
    let minimum = egui::vec2(width + 2.0 * tokens.space.pad.dialog, height + title + footer);
    let room = ui.ctx().content_rect().shrink(tokens.space.inset.screen).size().max(egui::Vec2::ZERO);
    let mut dialog = Dialog::new(tr("Color Editor"))
        .id_salt(("property-color-editor", control.id))
        .modeless()
        .resizable(true)
        .close_on_enter(false)
        .default_body_size(egui::vec2(width, height))
        .overlay(|overlay| {
            let overlay = overlay.fit_saved_layer_size_to_room(true);
            if graphite { overlay.min_size(minimum.min(room)).body_scroll(room.x < minimum.x || room.y < minimum.y) } else { overlay }
        })
        .opened(Bind::bound(&mut open));
    if let Some(root) = crate::appearance::graphite::menu_theme(&env) {
        dialog = dialog.theme(ThemeScope::new().theme(root.clone()));
    }
    let close = FooterButton::new(tr("Close"), DialogRole::Accept);
    let dialog = dialog::actions::with_buttons(ui, dialog, [close], |bar| {
        if control.channels != Channels::Swatch {
            return bar;
        }
        bar.footer(|ui, _| {
            Text::new(tr("Alpha is saved with the swatch only. It does not affect the render.")).shade(Shade::Muted).show(ui);
        })
    });

    dialog.show(ui, |ui, _| {
        let tokens = &Env::of(ui).tokens;
        let stacked = ui.available_width() < 2.0 * (tokens.size.plot.width + padding);
        // Give each pane its own inset next to the vertical divider. The stacked layout
        // already shares one full-width inset above and below the horizontal divider.
        let pane = || {
            let fields = dialog::fields();
            if stacked { fields } else { fields.pad(pad).pad_edges(PadEdges::Inline) }
        };
        let mut contents = |ui: &mut Ui| {
            let plane = pane().show(ui, |ui, _| {
                color_plane(control, ui, modes);
                color_tools(app, ui, control, modes);
            });
            let fields = pane().fill_width().show(ui, |ui, _| {
                color_fields(app, ui, control, modes);
            });
            (plane.output.rect, fields.output.rect)
        };
        let content = if stacked {
            let body = if graphite { dialog::body() } else { dialog::fields().fill_width().pad(Pad::None) };
            body.show(ui, |ui, _| contents(ui))
        } else {
            Row::new().fill_width().gap(gap).pad(pad).pad_edges(PadEdges::Block).show(ui, |ui, _| contents(ui))
        };
        let body = content.output.rect;
        if let Some((plane, fields)) = content.inner {
            // ColorStrip reserves a pointer on either side of the hue band. Measure
            // the gutter from the visible color, keeping the entire hit target.
            let band = if stacked { plane } else { plane.shrink2(egui::vec2(tokens.size.handle.sm, 0.0)) };
            dialog::split(ui, body, band, fields);
        }
        dialog::footer_rule(ui, body);
    });
    open
}

fn color_plane(control: &mut ColorControl, ui: &mut Ui, modes: &mut ColorModes) {
    let color = control.color;
    let visible = control.preview(color, modes);
    modes.remember(visible);
    let hsv = modes.hsb(visible);
    let values = modes
        .area_edit
        .and_then(|edit| edit.reading(color))
        .unwrap_or_else(|| ModelValues::new(AreaMode::Hue.model().id(), &[hsv.h, hsv.s * 100.0, hsv.b * 100.0]));
    Row::new().gap(Gap::Item).show(ui, |ui, _| {
        let area = ColorArea::new(tr("Saturation and brightness"), AreaMode::Hue, Bind::given(values));
        let area = area.shape(AreaShape::Square).show(ui);
        let hue = ColorStrip::new(tr("Hue strip"), AreaMode::Hue, Bind::given(values));
        let hue = color_arrows(ui, |ui| Some(hue.show(ui)));
        for edit in [Some(area), hue].into_iter().flatten() {
            if let Some(model) = edit.events.value() {
                modes.hue = model.values[0];
                modes.saturation = model.values[1] / 100.0;
                let picked = control.stored(AreaMode::Hue.model().to_srgb(&model.values).with_alpha(color.a), modes);
                modes.area_edit = Some(control.area_edit(*model, picked));
            }
            if edit.events.ended().is_some() {
                modes.area_edit = None;
            }
            let edits = edit.events.map(|v| control.stored(AreaMode::Hue.model().to_srgb(&v.values).with_alpha(color.a), modes));
            control.events.extend(edits);
        }
    });
}

fn color_tools(app: &mut MaterialCraftApp, ui: &mut Ui, control: &mut ColorControl, modes: &ColorModes) {
    let color = control.color;
    let preview = control.preview(color, modes);
    let face = SwatchFace::new(preview.with_alpha(1.0));
    Row::new().gap(Gap::Tight).show(ui, |ui, _| {
        Picture::painter(tr("Color preview"), ThumbAspect::new(6, 1), |p, rect| face.paint(p, rect))
            .extent(PictureSize::Thumb(ThumbSize::Medium))
            .description(preview.to_hex())
            .show(ui);
        eyedropper(app, ui, control.id);
        if icon(ui, "adjustment_invert", "Invert") {
            control.set(Srgba::from_rgb_array(color.to_rgb_array().map(|v| 1.0 - v)).with_alpha(color.a));
        }
        if icon(ui, "circle-half-tilt", "Grayscale") {
            let y = if control.graph_channels {
                (color.r + color.g + color.b) / 3.0
            } else {
                // Display colors use Rec. 709 luminance in linear space
                linear_to_srgb(0.2126 * srgb_to_linear(color.r) + 0.7152 * srgb_to_linear(color.g) + 0.0722 * srgb_to_linear(color.b))
            };
            control.set(Srgba::from_rgb_array([y; 3]).with_alpha(color.a));
        }
        let clipboard = ClipboardHandle::of(ui.ctx());
        if icon(ui, "copy", "Copy color") && clipboard.offer(&[ClipItem::Text(preview.to_hex().into())]).is_err() {
            app.toast(tr("Could not copy the color"), true);
        }
        if icon(ui, "import", "Paste color") {
            match clipboard.read_text().ok().flatten().and_then(|s| Srgba::from_hex(&s)) {
                Some(paste) => control.set(control.stored(paste, modes)),
                None => app.toast(tr("The clipboard contains no hex color"), true),
            }
        }
    });
}

fn color_fields(app: &mut MaterialCraftApp, ui: &mut Ui, control: &mut ColorControl, modes: &mut ColorModes) {
    dialog::inspector_group(tr("Color channels")).show(ui, |ui, _| {
        with_values(
            ui,
            |values| {
                values.set(NumberLook::Plain);
            },
            |ui| {
                channels(control, ui, modes, false, control.channels != Channels::Rgb);
                channels(control, ui, modes, true, false);
            },
        );
    });
    Row::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
        Text::new(tr("Hex")).show(ui);
        let hex = TextField::new(tr("Hex color"), Bind::given(control.preview(control.color, modes).to_hex())).sizing(Sizing::FillWidth).show(ui);
        if let Some(text) = hex.events.committed() {
            if let Some(chosen) = Srgba::from_hex(text) {
                control.set(control.stored(chosen, modes));
            } else {
                app.toast(tr("Enter a hex RGB or RGBA color"), true);
            }
        }
    });
    mode_checkboxes(ui, modes, None);
}

fn icon(ui: &mut Ui, glyph: &'static str, name: &'static str) -> bool {
    crate::toolbar::option_button(IconId::new(glyph)).label(tr(name)).tooltip(tr(name)).show(ui).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn properties_color_editor_opens_without_a_scrollbar() {
        use egui::accesskit::Role;
        use egui_kittest::{Harness, kittest::Queryable};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.ui.windows.home = false;
        app.run("graph.node.add", json!({"def": "uniform"})).unwrap();
        let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1080.0)).with_pixels_per_point(1.0).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
            app
        });
        h.run_steps(6);
        h.get_by_role_and_label(Role::ColorWell, "Color").scroll_to_me();
        h.run_steps(4);
        h.get_by_role_and_label(Role::ColorWell, "Color").click();
        h.run_steps(4);

        let editor = h.get_by_role_and_label(Role::Dialog, "Color Editor");
        let hex = editor.get_by_role_and_label(Role::TextInput, "Hex color").rect();
        let last = editor.get_by_role_and_label(Role::CheckBox, "Float").rect();
        let close = editor.query_all_by_role_and_label(Role::Button, "Close").map(|b| b.rect()).find(|b| b.top() > last.bottom()).unwrap();
        // A gutter reserved for a scrollbar moves every field left of the footer's right edge.
        assert!(last.is_positive() && editor.rect().contains_rect(last));
        assert!((hex.right() - close.right()).abs() <= 1.0, "field {hex:?}, action {close:?}");
    }

    #[test]
    fn color_editor_keeps_the_plane_fields_and_footer_inside_the_window() {
        #[cfg(not(target_arch = "wasm32"))]
        let _guard = std::env::var_os("MC_SNAPSHOT_DIR").map(|_| crate::native_adapter_guard());
        use egui::accesskit::Role;
        use egui_kittest::{
            Harness,
            kittest::{By, NodeT as _, Queryable},
        };
        for (index, (theme, mode)) in crate::appearance::brightness_choices().into_iter().enumerate() {
            let mut state = crate::UiState::default();
            state.prefs.appearance.theme = Some(theme);
            state.prefs.appearance.mode = Some(mode);
            let prefs = state.prefs.clone();
            let app = MaterialCraftApp::headless(materialcraft_engine::new_session(), state);
            let channels = if index == 0 { Channels::Swatch } else { Channels::Rgba };
            let swatch = ColorControl::new(egui::Id::unique("editor-test"), Srgba::rgb(0.23, 0.52, 0.68), channels, false);
            let mut h = Harness::builder()
                .with_size(egui::vec2(900.0, 720.0))
                .with_context_setup(move |ctx| {
                    MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
                    craft_ui::shell::embed::before_input(ctx, |_| craft_ui::runtime::frame::FrameInput::new(crate::appearance::root_env(&prefs)));
                })
                .build_ui_state(
                    |ui, (app, control, modes): &mut (MaterialCraftApp, ColorControl, ColorModes)| {
                        editor(app, ui, control, modes);
                    },
                    (app, swatch, ColorModes::default()),
                );
            h.run();
            if let Some(dir) = std::env::var_os("MC_SNAPSHOT_DIR") {
                let dir = std::path::Path::new(&dir);
                crate::spacing::record(&h, dir, &format!("color-editor-{index}"));
                let tree = h
                    .query_all(By::new())
                    .map(|n| {
                        let a = n.accesskit_node();
                        format!("{:?} {:?} {:?} {:?}", a.role(), a.label(), n.value(), a.data().bounds())
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                std::fs::write(dir.join(format!("color-editor-{index}.txt")), tree).unwrap();
                h.render().unwrap().save(dir.join(format!("color-editor-{index}.png"))).unwrap();
            }
            let plane = h.get_by_label("Saturation and brightness").rect();
            let hex = h.get_by_role_and_label(Role::TextInput, "Hex color").rect();
            assert!(!plane.intersects(hex));
            let screen = h.ctx.content_rect();
            assert!(screen.contains_rect(plane) && screen.contains_rect(hex));
            assert!(h.query_all(By::new().role(Role::Button).label("Close")).any(|b| b.rect().top() > hex.bottom() && screen.contains_rect(b.rect())));

            // At less than two panes wide the controls stack. Scrolling must still
            // expose the last row without moving the footer off the screen.
            h.set_size(egui::vec2(460.0, 360.0));
            h.run_steps(6);
            h.get_by_role_and_label(Role::CheckBox, "Float").scroll_to_me();
            h.run_steps(8);
            let last = h.get_by_role_and_label(Role::CheckBox, "Float").rect();
            let screen = h.ctx.content_rect();
            assert!(last.is_positive() && screen.contains_rect(last), "last row {last:?} in {screen:?}");
            assert!(h.query_all(By::new().role(Role::Button).label("Close")).any(|b| b.rect().top() > last.bottom() && screen.contains_rect(b.rect())));
        }
    }

    #[test]
    fn a_graph_pick_matches_the_cooked_preview_and_the_selected_display_space() {
        use materialcraft_engine::{execute, graph_pixels, new_session};
        let mut session = new_session();
        let sample = Srgba::from_hex("#8040c0").unwrap();
        let control = ColorControl::new(egui::Id::NULL, Srgba::BLACK, Channels::Rgba, true);
        for (def, param) in [("uniform", "color"), ("input_color", "default")] {
            let id = execute(&mut session, "graph.node.add", &json!({"def":def})).unwrap()["id"].as_u64().unwrap();
            for modes in [ColorModes::default(), ColorModes { srgb: false, ..ColorModes::default() }] {
                let picked = control.picked(sample, &modes);
                if modes.srgb {
                    assert_eq!(picked, sample);
                }
                execute(&mut session, "graph.node.param", &json!({"id":id,"param":param,"value":picked.to_array()})).unwrap();
                let image = session.cook().image(materialcraft_engine::core::NodeId(id), 0).unwrap();
                let preview = graph_pixels::rgba8(image, modes.srgb);
                let swatch = control.preview(picked, &modes);
                assert_eq!(&preview[..4], &swatch.to_rgba().0);
                assert_eq!(&preview[..4], &sample.to_rgba().0);
            }
        }
    }

    #[test]
    fn picking_from_clear_shows_the_sample_and_preserves_partial_frame_opacity() {
        let modes = ColorModes::default();
        let sample = Srgba::rgb(0.25, 0.75, 0.6);
        for graph in [false, true] {
            for alpha in [0.0, 0.25] {
                let old = Srgba::new(0.0, 0.0, 0.0, alpha);
                let control = ColorControl::new(egui::Id::NULL, old, Channels::Rgba, graph);
                let picked = control.picked(sample, &modes);
                let shown = control.preview(picked, &modes);
                assert!(shown.a > 0.0);
                if alpha > 0.0 {
                    assert_eq!(shown.a, old.a);
                }
                for (actual, wanted) in shown.to_rgb_array().into_iter().zip(sample.to_rgb_array()) {
                    assert!((actual - wanted).abs() < 1e-5);
                }
            }
        }
    }

    #[test]
    fn closing_a_background_package_releases_only_its_color_modes() {
        let app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let original = app.session.document_id;
        let mut harness = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            })
            .build_ui_state(
                |ui, app: &mut MaterialCraftApp| {
                    let _ = graph_input(app, ui, "color", "Color", [0.5; 4], Channels::Rgba);
                },
                app,
            );
        harness.run();

        for index in 0..4 {
            harness.state_mut().run("file.new", json!({"name":format!("Other{index}"), "template":"empty", "newPackage":true})).unwrap();
            harness.run();
            let document = harness.state().session.document_id;

            assert!(harness.state().view3d.property_colors.material_modes.keys().any(|(owner, _)| *owner == document));

            harness.state_mut().run("package.activate", json!({"document":original})).unwrap();
            harness.state_mut().run("package.close", json!({"document":document,"discard":true})).unwrap();
            let modes = &harness.state().view3d.property_colors.material_modes;

            assert!(!modes.is_empty());
            assert!(modes.keys().all(|(owner, _)| *owner == original));
        }
    }
}

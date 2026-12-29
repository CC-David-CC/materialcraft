use super::caption;
use crate::appearance::InspectorThemes;
use crate::appearance::motion::{Trigger, blend, fade};
use crate::toolbar::dropdown::{Picker as _, block_disabled_press};
use craft_behavior::value::EditEvents;
use craft_ui::contract::{Gap, Pad, PadEdges, Props as _, RowAlign, Show as _, ShowContainer as _, Sizing};
use craft_ui::form::{Field, SliderField, SliderFieldOutput};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::memory::SaveKey;
use craft_ui::sections::{HeaderStrength, Section};
use craft_ui::style::{SurfaceKind, rgba_color};
use craft_ui::text::{NumberLook, NumberOutput, NumberValue};
use egui::Ui;

// Craft measures fields on a separate UI stack. An egui stack tag would give the measuring
// and painting passes different themes, making the inspector request layout again at rest.
#[derive(Clone, Default, PartialEq, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
struct InspectorStyle {
    tokens: u64,
    #[memo_props(covered_by = "tokens", reason = "the inspector themes are resolved from the panel's tokens")]
    themes: Option<InspectorThemes>,
}

pub(super) fn themed(ui: &mut Ui, themes: InspectorThemes, mut body: impl FnMut(&mut Ui)) {
    with_choice_style(ui, &themes, |ui| {
        Stack::new().fill().theme(themes.body.clone()).show(ui, |ui, _| body(ui));
    });
}

/// Dialogs with segmented fields use the same pressed, selected and disabled faces as Properties.
pub(crate) fn with_choice_style<R>(ui: &mut Ui, themes: &InspectorThemes, body: impl FnOnce(&mut Ui) -> R) -> R {
    use craft_ui::buttons::{ActiveLook, TextToggleLook};
    let env = Env::of(ui);
    let style = InspectorStyle { tokens: env.tokens.key(), themes: Some(themes.clone()) };
    craft_ui::runtime::env::with_values(
        ui,
        |values| {
            values.set(style);
            if crate::appearance::is_graphite(&env) {
                values.set(TextToggleLook::new(ActiveLook::Solid).filled());
            }
        },
        body,
    )
}

pub(super) fn themes(ui: &Ui) -> Option<InspectorThemes> {
    Env::of(ui).view().get::<InspectorStyle>().themes
}

/// A primary action in a Properties section.
pub(crate) fn action_button(ui: &Ui, label: impl Into<Label>) -> craft_ui::buttons::Button<'static> {
    let button = craft_ui::buttons::Button::new(label);
    if crate::appearance::is_graphite(&Env::of(ui)) { button.variant(craft_theme::Variant::PRIMARY) } else { button }
}

/// Right-align an action below its editor, mirroring the bottom inset above it.
fn end_action(ui: &mut Ui, label: impl Into<Label>, icon: impl Into<IconSpec<'static>>) -> bool {
    let env = Env::of(ui);
    if crate::appearance::is_graphite(&env) {
        ui.add_space(env.tokens.space.pad.control + env.tokens.space.gap.tight);
    }
    let label = label.into();
    let icon = icon.into();
    Row::new()
        .fill_width()
        .align(RowAlign::End)
        .show(ui, |ui, _| action_button(ui, label.clone()).icon(icon.clone()).show(ui).clicked())
        .inner
        .unwrap_or_default()
}

pub(crate) fn add_action(ui: &mut Ui, label: impl Into<Label>) -> bool {
    let icon = crate::app_icons::add_icon(ui, "mc-plus");
    end_action(ui, label, icon)
}

pub(crate) fn remove_action(ui: &mut Ui, label: impl Into<Label>) -> bool {
    end_action(ui, label, craft_behavior::IconId::new("mc-close"))
}

/// The plus at the end of a section header can add immediately or open a choice menu.
pub(crate) fn add_control(ui: &mut Ui, label: &str, enabled: bool) -> egui::Response {
    crate::toolbar::option_button(crate::app_icons::add_icon(ui, "plus")).label(label.to_owned()).tooltip(label.to_owned()).enabled(enabled).show(ui).response
}

pub(crate) fn picker<'a, T: craft_behavior::Value>(ui: &mut Ui, build: impl Fn() -> Select<'a, T>) -> EditEvents<T> {
    picker_events(ui, build().sizing(Sizing::FillWidth))
}

/// Keep Select directly under Field so the caption names the accessible editor only once.
pub(crate) fn picker_field<'a, T: craft_behavior::Value>(
    ui: &mut Ui,
    field: impl Fn(&mut Ui) -> Field<'static>,
    build: impl Fn() -> Select<'a, T>,
) -> EditEvents<T> {
    field(ui).show(ui, |ui, _| picker_events(ui, build().sizing(Sizing::FillWidth))).inner.unwrap_or_default()
}

pub(super) fn picker_events<T: craft_behavior::Value>(ui: &mut Ui, select: Select<'_, T>) -> EditEvents<T> {
    select.show_picker(ui).events
}

/// A disabled egui child cannot catch a press. When the entire property is disabled,
/// reserve its pointer target on the enabled parent instead.
pub(crate) fn enabled_fields<T>(ui: &mut Ui, enabled: bool, body: impl FnOnce(&mut Ui) -> T) -> T {
    let fields = ui.add_enabled_ui(enabled, body);
    if !enabled {
        block_disabled_press(ui, &fields.response);
    }
    fields.inner
}

/// Craft's editable plain number uses the label face. Set only its resting run in the numeric face.
/// Keep the existing formatted text, ink, direction and end alignment, and leave the editor alone if
/// that face cannot show the whole value in the field.
fn number_face(ui: &Ui, field: &egui::Response, env: &Env) {
    use egui::{FontId, Shape, layers::ShapeIdx};
    use std::sync::Arc;

    // A cached editor is replayed as a paint group. Change this pass's copy, never the stored editor.
    fn last_run<'a>(shape: &'a mut Shape, clip: &'a mut egui::Rect) -> Option<(&'a mut egui::epaint::TextShape, &'a mut egui::Rect)> {
        match shape {
            Shape::Text(text) => Some((text, clip)),
            Shape::Vec(items) => last_run(items.last_mut()?, clip),
            Shape::PaintChunk(items) => Arc::make_mut(items).iter_mut().rev().find_map(|item| last_run(&mut item.shape, &mut item.clip_rect)),
            _ => None,
        }
    }
    if craft_ui::runtime::measure::active(ui.ctx()) || !ui.is_rect_visible(field.rect) {
        return;
    }
    let layer = field.layer_id;
    let run = ui.ctx().graphics_mut(|layers| {
        let list = layers.get_mut(layer)?;
        (0..list.next_idx().0).rev().find_map(|index| {
            let mut run = None;
            list.mutate_shape(ShapeIdx(index), |part| {
                if let Some((text, _)) = last_run(&mut part.shape, &mut part.clip_rect) {
                    run = Some((ShapeIdx(index), text.clone()));
                }
            });
            run
        })
    });
    let Some((index, mut text)) = run else { return };
    let before = text.galley.rect.translate(text.pos.to_vec2());
    let job = &text.galley.job;
    if !field.rect.contains(before.center()) || text.galley.elided || !job.text.chars().any(char::is_numeric) {
        return;
    }
    let font = FontId::monospace(env.tokens.typography.mono.size);
    let Some(mono) = ui.ctx().fonts_mut(|fonts| {
        if !fonts.has_glyphs(&font, &job.text) {
            return None;
        }
        let mut job = (**job).clone();
        for section in &mut job.sections {
            section.format.font_id = font.clone();
        }
        Some(fonts.layout_job(job))
    }) else {
        return;
    };
    let offset = if env.view().direction().is_rtl() { before.left() - mono.rect.left() } else { before.right() - mono.rect.right() };
    text.pos = egui::pos2(offset, before.center().y - mono.rect.center().y);
    text.galley = mono;
    let bounds = text.galley.rect.translate(text.pos.to_vec2());
    if text.galley.elided || !field.rect.contains_rect(bounds) {
        return;
    }
    // The editor clips to its original proportional run. Allow room for the leading
    // digit of the wider mono run, staying inside both the field and the scroll viewport.
    let visible = bounds.intersect(ui.clip_rect());
    ui.ctx().graphics_mut(|layers| {
        if let Some(list) = layers.get_mut(layer) {
            list.mutate_shape(index, |part| {
                if let Some((run, clip)) = last_run(&mut part.shape, &mut part.clip_rect) {
                    if visible.is_positive() {
                        *clip = clip.union(visible);
                    }
                    *run = text;
                }
            });
        }
    });
}

/// Plain fields have their own frame on focus. Underline only the resting value.
fn underline(ui: &Ui, field: &egui::Response) {
    let env = Env::of(ui);
    let ink = themes(ui).map_or_else(
        || (crate::appearance::is_graphite(&env) && env.view().get::<NumberLook>() == NumberLook::Plain).then_some(env.tokens.color.surface.sunken),
        |themes| themes.number_underline,
    );
    if let Some(ink) = ink
        && !craft_ui::runtime::focus::is_focused(ui.ctx(), field.id)
    {
        number_face(ui, field, &env);
        let tokens = &env.tokens;
        let y = field.rect.bottom() - tokens.space.gap.tight;
        let stroke = egui::Stroke::new(tokens.stroke.medium, craft_ui::style::rgba_color(ink));
        ui.painter().hline(field.rect.x_range(), y, stroke);
    }
}

pub(crate) fn number_events<V: NumberValue>(shown: NumberOutput<V>, ui: &Ui) -> EditEvents<V> {
    underline(ui, &shown.edit.response);
    shown.edit.events
}

/// The shared slider owns the editor and its geometry, including content-sized and right-to-left fields.
pub(crate) fn slider_underline(ui: &Ui, id: egui::Id) {
    if let Some(field) = craft_ui::contract::response_of(ui, id.with("field")) {
        underline(ui, &field);
    }
}

/// Use the inspector's resting number treatment in popovers and Preferences too.
pub(crate) fn show_slider(ui: &mut Ui, field: SliderField<'_>) -> SliderFieldOutput {
    if !crate::appearance::is_graphite(&Env::of(ui)) {
        return field.show(ui);
    }
    craft_ui::runtime::env::with_env(
        ui,
        |scope| {
            scope.values.set(NumberLook::Plain);
        },
        |ui| {
            let shown = crate::widgets::slider_hover(ui, |ui| field.show(ui));
            slider_underline(ui, shown.edit.response.id);
            shown
        },
    )
}

pub(crate) fn slider_events(ui: &mut Ui, show: impl FnOnce(&mut Ui) -> SliderFieldOutput) -> EditEvents<f64> {
    let shown = crate::widgets::slider_hover(ui, show);
    slider_underline(ui, shown.edit.response.id);
    shown.edit.events
}

/// A collapsible section that starts open. The open state is remembered per section kind (`id`), not per target.
/// `title` arrives translated.
pub(crate) fn section(ui: &mut Ui, id: &str, title: &str, body: impl FnMut(&mut Ui)) {
    shown(ui, id, title, true, body);
}

/// A section that starts closed; otherwise as `section`.
pub(crate) fn section_closed(ui: &mut Ui, id: &str, title: &str, body: impl FnMut(&mut Ui)) {
    shown(ui, id, title, false, body);
}

fn shown(ui: &mut Ui, id: &str, title: &str, open: bool, mut body: impl FnMut(&mut Ui)) {
    frame(ui, id, title, |ui| {
        let _ = band(id, title, open).show(ui, |ui, _| contents(ui, id, &mut body));
    });
}

// Keep the translated group name in the accessibility tree. Only the disclosure uses display capitals.
fn frame(ui: &mut Ui, id: impl egui::AsIdSalt, title: &str, mut show: impl FnMut(&mut Ui)) {
    caption::break_group(ui);
    let env = Env::of(ui);
    // Top-level sections touch. A nested heading needs room above it after a field editor.
    let gap = ui.cursor().top() - ui.min_rect().bottom();
    if ui.min_rect().height() > 0.0 {
        let inset = if caption::in_section(ui) { env.tokens.space.pad.control } else { 0.0 };
        ui.add_space(inset - gap.max(0.0));
    }

    // Inset the disclosure and title controls while the fill spans the full dock width.
    let room = ui.available_rect_before_wrap();
    let height = env.tokens.size.panel_header.max(env.tokens.size.bar.options);
    let band = room.with_max_y(room.top() + height);
    let colors = &env.tokens.color;
    let mut fill = rgba_color(colors.surface.background);
    if crate::appearance::is_graphite(&env) && env.enabled {
        // Brighten the full band without taking clicks from the disclosure or its trailing controls
        let hovered = ui.rect_contains_pointer(band);
        let hover = fade(ui.ctx(), &env, ui.make_persistent_id(("section-hover", id)), hovered, Trigger::Hover);
        let brighter = if env.view().mode() == craft_theme::Mode::Light { colors.surface.panel } else { colors.state.pressed };
        fill = blend(fill, rgba_color(brighter), hover);
    }
    ui.painter().rect_filled(band, 0.0, fill);
    let header = themes(ui).map(|themes| themes.header).unwrap_or_default();
    Stack::new().label(title.to_owned()).fill_width().theme(header).pad(Pad::Regular).pad_edges(PadEdges::Inline).show(ui, |ui, _| {
        ui.set_min_height(height);
        show(ui);
    });
}

/// Let the header span the dock, while the fields share one inset on both sides.
fn contents(ui: &mut Ui, id: &str, body: &mut impl FnMut(&mut Ui)) {
    let env = Env::of(ui);
    // The disclosure keeps the dock title height. Extend the section colour to the full bar height
    ui.add_space((env.tokens.size.bar.options - env.tokens.size.panel_header).max(0.0));
    let attributes = matches!(id, "graph-attributes" | "output-attributes" | "folder-attributes" | "asset-attributes" | "package-attributes");
    fields(ui, !attributes, body);
}

/// Pages without a disclosure keep their controls aligned with the expanded sections.
pub(crate) fn plain_page(ui: &mut Ui, mut body: impl FnMut(&mut Ui)) {
    Stack::new().fill_width().pad(Pad::Regular).pad_edges(PadEdges::Inline).show(ui, |ui, _| fields(ui, true, &mut body));
}

fn fields(ui: &mut Ui, dividers: bool, body: &mut impl FnMut(&mut Ui)) {
    let env = Env::of(ui);
    let theme = themes(ui).map(|themes| themes.body).unwrap_or_default();
    Stack::new().fill_width().theme(theme).surface(SurfaceKind::Chrome).pad(Pad::Control).show(ui, |ui, _| {
        caption::variables(ui, dividers, |ui| {
            ui.add_space(env.tokens.space.gap.tight);
            body(ui);
            ui.add_space(env.tokens.space.gap.tight);
        });
    });
}

fn band<'a>(id: &str, title: &str, open: bool) -> Section<'a> {
    Section::new(craft_i18n::to_display_upper(title))
        .strength(HeaderStrength::Section)
        .quiet_header()
        .header_gap(Gap::None)
        .initially_open(open)
        .remember(SaveKey::named(format!("materialcraft.properties.{id}")))
}

/// Graph ports keep their own disclosure state and the authored case of each identifier.
pub(super) fn port(ui: &mut Ui, title: &str, id: impl egui::AsIdSalt + Copy, mut body: impl FnMut(&mut Ui)) {
    frame(ui, id, title, |ui| {
        let _ = Section::new(title.to_owned())
            .id_salt(id)
            .quiet_header()
            .header_gap(Gap::None)
            .initially_open(false)
            .show(ui, |ui, _| contents(ui, "port", &mut body));
    });
}

/// Use the same section header and saved state for sections with trailing actions.
pub(crate) fn with_controls(ui: &mut Ui, id: &str, title: &str, mut controls: impl FnMut(&mut Ui), mut body: impl FnMut(&mut Ui)) {
    frame(ui, id, title, |ui| {
        let _ = band(id, title, true).controls(|ui, _| controls(ui)).show(ui, |ui, _| contents(ui, id, &mut body));
    });
}

pub(super) fn with_add(ui: &mut Ui, id: &str, title: &str, action: &str, mut body: impl FnMut(&mut Ui)) -> bool {
    use craft_ui::contract::Bind;
    use craft_ui::runtime::memory::{saved_value, set_saved_value};

    // A header action is available even when the section is folded. Reveal the
    // new entry in that case, and keep the user's disclosure choice otherwise.
    let key = SaveKey::named(format!("materialcraft.properties.{id}"));
    let before = saved_value::<Option<bool>>(ui.ctx(), &key).unwrap_or(true);
    let mut open = before;
    let mut add = false;
    frame(ui, id, title, |ui| {
        let _ = band(id, title, true)
            .open(Bind::bound(&mut open))
            .controls(|ui, _| {
                add |= add_control(ui, action, true).clicked();
            })
            .show(ui, |ui, _| contents(ui, id, &mut body));
    });
    open |= add;
    if open != before && craft_ui::runtime::measure::effect(ui.ctx(), "Metadata disclosure") {
        set_saved_value(ui.ctx(), &key, Some(open));
        ui.ctx().request_repaint();
    }
    add
}

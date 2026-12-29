//! Match Graphite checkboxes to the square toolbar buttons, leaving icons and slider thumbs alone.

use craft_behavior::value::{EditEvent, EditEvents, Mixed};
use craft_theme::{ControlSize, Rgba};
use craft_ui::choice::{Checkbox, ChoiceLook, Radio};
use craft_ui::contract::{Bind, EditResponse, Gap, LeastHeight, Props as _, Show as _, ShowContainer as _};
use craft_ui::contract::{Component as _, Looks, pressed};
use craft_ui::display::Text;
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::{Env, Label, with_values};
use craft_ui::style::{UiTokens, rgba_color};
use egui::Ui;

use crate::appearance::motion::{Trigger, blend, fade};

/// Pair a held check or radio mark with the same neutral as a held accent button.
fn indicator_colors(colors: &mut craft_theme::ColorTokens, held: bool) {
    colors.text.on_accent_indicator = super::ACTIVE_GLYPH;
    colors.text.on_accent_fill = super::ACTIVE_GLYPH;
    if held {
        colors.state.pressed = colors.surface.title;
        colors.accent.indicator_pressed = super::held_accent_fill(colors);
        colors.accent.fill_pressed = colors.accent.indicator_pressed;
    } else {
        colors.state.pressed = colors.surface.sunken;
    }
}

fn radio<T: craft_behavior::Value>(looks: &mut Looks) {
    looks.style::<Radio<T>>(|cx, key| {
        if !crate::appearance::is_graphite_style(cx) {
            return Radio::style(cx, key);
        }
        let mut tokens = cx.tokens.tokens().as_ref().clone();
        indicator_colors(&mut tokens.color, cx.env::<super::ButtonHeld>().down);
        let tokens = UiTokens::new(tokens.into(), cx.mode(), cx.contrast(), cx.density());
        let mut face = *cx;
        face.tokens = &tokens;
        Radio::style(&face, key)
    });
}

pub(super) fn install(looks: &mut Looks) {
    radio::<String>(looks);
    #[cfg(target_arch = "wasm32")]
    radio::<bool>(looks);
    looks.style::<Checkbox<'_>>(|cx, key| {
        if key.quiet || !crate::appearance::is_graphite_style(cx) {
            return Checkbox::style(cx, key);
        }

        // Craft draws the well at the icon size. Change just this style's copy of the tokens.
        let mut tokens = cx.tokens.tokens().as_ref().clone();
        if cx.env::<super::ButtonNavigation>().0 {
            tokens.color.line.focus = Rgba::TRANSPARENT;
        }
        indicator_colors(&mut tokens.color, cx.env::<super::ButtonHeld>().down);
        let mut side = cx.control_of(ControlSize::Sm).height;
        if cx.env::<ChoiceLook>() == ChoiceLook::Fill {
            // Keep the native mark and focus ring. The full-sized backing supplies the fill and edge.
            side -= tokens.space.gap.tight;
            tokens.stroke.medium = 0.0;
            tokens.color.surface.sunken = Rgba::TRANSPARENT;
            tokens.color.state.pressed = Rgba::TRANSPARENT;
            tokens.color.accent.fill = Rgba::TRANSPARENT;
            tokens.color.accent.fill_pressed = Rgba::TRANSPARENT;
        }
        tokens.size.icon.sm = side;
        tokens.size.icon.md = side;
        let tokens = UiTokens::new(tokens.into(), cx.mode(), cx.contrast(), cx.density());
        let mut sized = *cx;
        sized.tokens = &tokens;
        Checkbox::style(&sized, key)
    });
}

/// Use the same sunken well and hairline as Search, and fill the entire square when checked.
pub(crate) fn show_at(ui: &mut Ui, check: Checkbox<'_>, slot: egui::Rect, checked: bool, caption: Option<&egui::Response>) -> EditResponse<bool> {
    let env = Env::of(ui);
    // Craft draws the new check mark on the release frame. Resolve its backing from the same
    // edit, since the caller's value still describes the frame before the click.
    let backing = (!craft_ui::runtime::measure::active(ui.ctx())).then(|| ui.painter().add(egui::Shape::Noop));
    let out = with_values(
        ui,
        |values| {
            values.set(if env.enabled || checked { ChoiceLook::Fill } else { ChoiceLook::Well });
        },
        |ui| check.size(ControlSize::Sm).show_at(ui, slot),
    );
    if let Some(backing) = backing {
        let colors = &env.tokens.color;
        let radius = env.tokens.shape.radius.control;
        let checked = out.events.landed().copied().unwrap_or(checked);
        if env.enabled {
            // The checked square and its clickable caption share one hover transition.
            let hovered = checked && !env.read_only && (out.response.hovered() || caption.is_some_and(egui::Response::hovered));
            let held = !env.read_only && pressed(&out.response) && super::ButtonHeld::visible(&env);
            let hover = fade(ui.ctx(), &env, out.response.id.with("checkbox-hover"), hovered, Trigger::Hover);
            let on = fade(ui.ctx(), &env, out.response.id.with("checkbox-on"), checked, Trigger::State);
            let press = fade(ui.ctx(), &env, out.response.id.with("checkbox-press"), held, Trigger::State);
            let accent = blend(rgba_color(colors.accent.fill), rgba_color(colors.accent.fill_hover), hover);
            let mut fill = blend(rgba_color(colors.surface.sunken), accent, on);
            if press > 0.0 {
                let down = blend(rgba_color(colors.surface.title), rgba_color(super::held_accent_fill(colors)), on);
                fill = blend(fill, down, press);
            }
            let line = blend(rgba_color(colors.line.control_edge), egui::Color32::TRANSPARENT, on.max(press));
            let edge = egui::Stroke::new(env.tokens.stroke.thin, line);
            ui.painter().set(backing, egui::epaint::RectShape::new(slot, radius, fill, edge, egui::StrokeKind::Inside));
        } else if checked {
            ui.painter().set(backing, egui::Shape::rect_filled(slot, radius, rgba_color(colors.text.disabled)));
        }
    }
    out
}

pub(crate) fn bound(ui: &mut Ui, label: impl Into<Label>, value: &mut bool) {
    if let Some(next) = toggle(ui, label, *value).committed() {
        *value = *next;
    }
}

pub(crate) fn toggle(ui: &mut Ui, label: impl Into<Label>, value: bool) -> EditEvents<bool> {
    if crate::appearance::is_graphite(&Env::of(ui)) {
        let label = label.into();
        square(ui, label.clone(), value, true, || Text::new(label.clone()))
    } else {
        Checkbox::new(Bind::given(value)).label(label).show(ui).events
    }
}

/// Reserve the existing toolbar targets and picker columns even when regular text is narrower.
pub(crate) fn caption_size(ui: &Ui, label: &'static str) -> egui::Vec2 {
    let regular = Text::new(label).measure_in(ui, craft_behavior::Proposal::Ideal);
    let strong = Text::new(label).role(craft_ui::style::TypeRole::BodyStrong).measure_in(ui, craft_behavior::Proposal::Ideal);
    regular.max(strong)
}

/// A field can supply the label separately from the square.
pub(crate) fn indicator(ui: &mut Ui, check: Checkbox<'_>, checked: bool) -> EditEvents<bool> {
    let env = Env::of(ui);
    if !crate::appearance::is_graphite(&env) {
        return check.show(ui).events;
    }
    let side = env.tokens.size.control.sm;
    let slot = Row::new().least_points(side).least_height(LeastHeight::Points(side)).show(ui, |_, _| {}).output.rect;
    show_at(ui, check, slot, checked, None).events
}

/// Keep the caption clickable without adding a keyboard stop
pub(crate) fn caption_target(ui: &Ui, caption: &egui::Response) -> Option<egui::Response> {
    let env = Env::of(ui);
    (env.enabled && !env.read_only && caption.rect.is_positive() && !craft_ui::runtime::measure::active(ui.ctx()))
        .then(|| ui.interact(caption.rect, caption.id.with("toggle"), egui::Sense::CLICK))
}

/// Use a toolbar-sized checkbox in a full control row. Craft's default label
/// placement reserves only the icon width, which would clip both sides of the larger well.
pub(crate) fn square(ui: &mut Ui, label: Label, value: bool, enabled: bool, text: impl Fn() -> Text) -> EditEvents<bool> {
    let control = Env::of(ui).tokens.size.control;
    Row::new()
        .enabled(enabled)
        .gap(Gap::Tight)
        .show(ui, |ui, _| {
            let cell = |ui: &mut Ui, size: egui::Vec2| {
                let slot = Row::new().least_points(size.x).least_height(LeastHeight::Points(control.md.max(size.y))).show(ui, |_, _| {}).output.rect;
                egui::Rect::from_center_size(slot.center(), size)
            };
            let slot = cell(ui, egui::Vec2::splat(control.sm));
            let mut text = text();
            let size = text.measure_in(ui, craft_behavior::Proposal::Ideal);
            let label_rect = cell(ui, size);
            let caption = text.show_at(ui, label_rect);
            let target = caption_target(ui, &caption);
            let caption_clicked = target.as_ref().is_some_and(egui::Response::clicked);
            let checked = value ^ caption_clicked;
            let mut check = show_at(ui, Checkbox::new(Bind::given(checked)).label(label.clone()), slot, checked, target.as_ref());
            if caption_clicked && check.events.is_empty() {
                check.response.request_focus();
                check.events.push(EditEvent::set(Mixed::Same(value), !value, label.as_str().into(), None));
            }
            check.events
        })
        .inner
        .unwrap_or_default()
}

#[test]
fn stack_shows_its_outer_ring_for_keyboard_focus_but_not_a_click() {
    use crate::{MaterialCraftApp, UiState};
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable as _};

    let mut harness = Harness::builder().with_size(egui::vec2(1600.0, 960.0)).build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.ui.windows.home = false;
        app
    });
    harness.run_steps(4);

    let ring = |h: &Harness<'_, MaterialCraftApp>| {
        let slot = h.get_by_role_and_label(Role::CheckBox, "Stack").rect();
        h.output().shapes.iter().any(|s| {
            let egui::Shape::Rect(r) = &s.shape else { return false };
            r.rect.contains_rect(slot)
                && r.rect.center().distance(slot.center()) < 1.0
                && r.rect.width() > slot.width()
                && !r.stroke.is_empty()
                && s.clip_rect.contains_rect(r.rect)
        })
    };

    harness.get_by_role_and_label(Role::CheckBox, "Stack").focus();
    harness.run_steps(2);
    assert!(ring(&harness));

    let before = harness.state().ui.prefs.align_stack;
    harness.key_press(egui::Key::Space);
    harness.run_steps(2);
    assert_ne!(harness.state().ui.prefs.align_stack, before);
    assert!(ring(&harness));

    harness.get_by_role_and_label(Role::CheckBox, "Stack").click();
    harness.run_steps(2);
    assert_eq!(harness.state().ui.prefs.align_stack, before);
    assert!(!ring(&harness));
}

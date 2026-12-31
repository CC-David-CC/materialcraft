//! The app's look for the shared slider: its disabled rail and the thumb's hover and press ink.

use craft_ui::runtime::env::Env;
use craft_ui::style::rgba_color;
use egui::{Color32, Response, Ui};

use crate::appearance::motion::{self, Trigger, blend, fade};

/// Craft takes its disabled rail from the text ink. Keep the numeric editor's brighter
/// disabled ink separate by changing only the slider's style.
pub(crate) fn install_slider_looks(looks: &mut craft_ui::contract::Looks) {
    use craft_ui::contract::Component as _;
    use craft_ui::style::UiTokens;
    use craft_ui::value_drag::Slider;

    looks.style::<Slider<'_>>(|cx, key| {
        if !crate::appearance::is_graphite_style(cx) {
            return Slider::style(cx, key);
        }
        let mut tokens = cx.tokens.tokens().as_ref().clone();
        tokens.color.text.disabled = tokens.color.state.pressed;
        let tokens = UiTokens::new(tokens.into(), cx.mode(), cx.contrast(), cx.density());
        let mut slider = *cx;
        slider.tokens = &tokens;
        Slider::style(&slider, key)
    });
}

/// Only the thumb's ink eases. The value, position and track follow the pointer immediately.
pub(crate) fn thumb_ink(env: &Env, response: &Response, base: Color32, hovered: bool, pressed: bool) -> Color32 {
    if !env.enabled || env.read_only || !response.enabled() {
        return base;
    }

    if hovered || pressed {
        crate::toolbar::request_hand(&response.ctx);
    }
    let held = pressed && (!motion::enabled(env) || crate::toolbar::ButtonHeld::visible(env));
    let hover = fade(&response.ctx, env, response.id.with("thumb-hover"), hovered, Trigger::Hover);
    let press = fade(&response.ctx, env, response.id.with("thumb-press"), held, Trigger::State);
    let colors = &env.tokens.color;

    // Unlike a toolbar glyph, a light-theme thumb needs white against the accent rail
    let hot = if env.view().mode() == craft_theme::Mode::Light { crate::appearance::graphite::ACTIVE_GLYPH } else { colors.text.normal };
    blend(blend(base, rgba_color(hot), hover), rgba_color(colors.state.pressed), press)
}

/// Craft paints a separate ring when a press would move the round thumb, including while dragging.
/// The knob's fill has no separate hover setting. Reuse that signal only within this slider's paint
/// records, leaving the track, keyboard focus and colour-channel pointers alone.
pub(crate) fn slider_hover<T: craft_ui::contract::Outcome>(ui: &mut Ui, show: impl FnOnce(&mut Ui) -> T) -> T {
    use egui::{Shape, layers::ShapeIdx};
    let env = Env::of(ui);
    if !crate::appearance::is_graphite(&env) || craft_ui::runtime::measure::active(ui.ctx()) {
        return show(ui);
    }
    let layer = ui.layer_id();
    let first = ui.ctx().graphics(|layers| layers.get(layer).map_or(0, |list| list.next_idx().0));
    let output = show(ui);

    let colors = &env.tokens.color;
    let mut pressed = false;
    let mut outside = false;
    let (down, released) = ui.input(|i| (i.pointer.primary_down(), i.pointer.primary_released()));
    if env.enabled && !env.read_only && (down || released) {
        // A press in the adjacent number field does not belong to the slider
        let child = craft_ui::contract::response_of(ui, output.response().id.with("slider"));
        let slider = child.as_ref().unwrap_or_else(|| output.response());
        if down && slider.enabled() && craft_ui::runtime::pointer::held_press_in(ui.ctx(), slider.id).is_some() {
            pressed = true;
        } else if !ui.rect_contains_pointer(slider.rect) {
            // Craft keeps the ring through release, even after a drag outside
            outside = true;
        }
    }

    let knob = rgba_color(colors.surface.knob);
    let ring = rgba_color(colors.accent.soft);
    // The shared widget blends its disabled knob towards the panel. Use the disabled track's grey instead.
    let faded = craft_theme::Mix::mix(knob, rgba_color(colors.state.disabled_fill), craft_theme::Opacity::DISABLED);
    let pixel = 1.0 / ui.ctx().pixels_per_point();
    let thumb = ui.ctx().graphics(|layers| {
        let list = layers.get(layer)?;
        let mut outline = None;
        list.all_entries().enumerate().skip(first).find_map(|(index, entry)| {
            let Shape::Rect(rect) = &entry.shape else { return None };
            if rect.fill == faded && faded != knob {
                return Some((None, ShapeIdx(index), true));
            }
            if rect.stroke.color == ring && !rect.stroke.is_empty() && rect.fill == Color32::TRANSPARENT {
                outline = Some((ShapeIdx(index), rect.rect.center()));
            }
            // The ring is gone during fade-out. Distinguish the round thumb from the same-coloured rail
            let size = rect.rect.size();
            if rect.fill == knob && size.y > env.tokens.size.groove && (size.x - size.y).abs() <= pixel {
                // The surface snaps to physical pixels, while its ring uses the exact track position
                let ring = outline.filter(|(_, center)| center.distance(rect.rect.center()) <= pixel).map(|(index, _)| index);
                return Some((ring, ShapeIdx(index), false));
            }
            None
        })
    });
    if let Some((outline, face, disabled)) = thumb {
        let ink = if disabled { rgba_color(colors.state.pressed) } else { thumb_ink(&env, output.response(), knob, outline.is_some() && !outside, pressed) };
        if ink == knob && outline.is_none() {
            return output;
        }
        ui.ctx().graphics_mut(|layers| {
            let Some(list) = layers.get_mut(layer) else { return };
            if let Some(ring) = outline {
                list.reset_shape(ring);
            }
            list.mutate_shape(face, |entry| {
                if let Shape::Rect(rect) = &mut entry.shape {
                    rect.fill = ink;
                }
            });
        });
    }
    output
}

#[test]
fn slider_thumb_fades_back_after_the_hover_ring_is_gone() {
    for (theme, mode) in crate::appearance::brightness_choices() {
        check_slider_thumb(theme, mode);
    }
}

#[cfg(test)]
fn check_slider_thumb(theme: craft_theme::ThemePair, mode: craft_theme::ModeChoice) {
    use craft_ui::contract::{Bind, Props as _, Show as _};
    use craft_ui::value_drag::Slider;
    use egui_kittest::{Harness, kittest::Queryable as _};

    let mut h = Harness::builder()
        .with_step_dt(1.0 / 60.0)
        .with_context_setup(move |ctx| {
            crate::MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            let mut prefs = crate::state::Prefs::default();
            prefs.appearance.theme = Some(theme);
            prefs.appearance.mode = Some(mode);
            craft_ui::shell::embed::before_input(ctx, |_| craft_ui::runtime::frame::FrameInput::new(crate::appearance::root_env(&prefs)));
        })
        .build_ui(|ui| {
            slider_hover(ui, |ui| Slider::new(Bind::given(0.5), 0.0..=1.0).label("Amount").show(ui));
        });
    h.ctx.all_styles_mut(|style| style.animation_time = egui::Style::default().animation_time);
    h.run_steps(4);
    let bounds = h.get_by_role_and_label(egui::accesskit::Role::Slider, "Amount").rect();
    let thumb = |h: &Harness<'_>| {
        h.output()
            .shapes
            .iter()
            .find_map(|s| {
                let egui::Shape::Rect(r) = &s.shape else { return None };
                (bounds.contains(r.rect.center()) && r.fill.a() == u8::MAX && (r.rect.width() - r.rect.height()).abs() <= 1.0).then_some(r.fill)
            })
            .expect("slider thumb")
    };
    let rest = thumb(&h);
    h.hover_at(bounds.center());
    h.run_steps(30);
    let lit = thumb(&h);

    assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::PointingHand);
    assert_ne!(rest, lit);
    if mode == craft_theme::ModeChoice::Light {
        assert_eq!(lit, Color32::WHITE, "hovered slider thumb on a light panel");
    }

    h.hover_at(bounds.center_bottom() + egui::vec2(0.0, bounds.height()));
    let mut intermediate = false;
    for _ in 0..30 {
        h.step();
        let ink = thumb(&h);
        intermediate |= ink != lit && ink != rest;
    }
    assert!(intermediate, "thumb snapped back to its resting ink");
    assert_ne!(h.output().platform_output.cursor_icon, egui::CursorIcon::PointingHand);
    assert_eq!(thumb(&h), rest);
}

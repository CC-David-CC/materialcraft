//! Keyboard focus for the compact Graphite buttons and checkboxes.

use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::Component as _;
use craft_ui::style::UiTokens;
use egui::Ui;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
pub(crate) struct ButtonNavigation(pub(super) bool);

/// Tab and the toolbar's arrow keys are consumed by Craft before egui draws the pass.
pub(crate) fn navigation(ctx: &egui::Context, raw: &egui::RawInput) -> ButtonNavigation {
    use egui::{Event, Key};
    let mode = raw.events.iter().rev().find_map(|event| match event {
        Event::PointerButton { pressed: true, .. } | Event::Touch { phase: egui::TouchPhase::Start, .. } => Some(false),
        Event::Key {
            pressed: true, key: Key::Tab | Key::F6 | Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight | Key::Home | Key::End, ..
        } => Some(true),
        Event::AccessKitActionRequest(request) => match request.action {
            egui::accesskit::Action::Focus => Some(true),
            egui::accesskit::Action::Click => Some(false),
            _ => None,
        },
        _ => None,
    });

    let id = egui::Id::unique(("button keyboard navigation", ctx.viewport_id()));
    ctx.data_mut(|data| {
        if let Some(mode) = mode {
            data.insert_temp(id, ButtonNavigation(mode));
        }
        data.get_temp(id).unwrap_or_default()
    })
}

fn dock_focus_key(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("focused dock action", ctx.viewport_id()))
}

/// The focus overlay draws after leaving the dock rail and its local theme.
pub(crate) fn remember_dock_focus(button: &egui::Response) {
    let key = dock_focus_key(&button.ctx);
    button.ctx.data_mut(|data| data.insert_temp(key, button.id));
}

/// Button faces and checkbox wells clip their own paint. Put the ring outside the
/// focused control, in its own layer, once all the toolbar and dialog rows are laid out.
pub(crate) fn finish(ui: &Ui) {
    let ctx = ui.ctx();
    let env = craft_ui::runtime::env::Env::of(ui);
    if !env.view().get::<ButtonNavigation>().0 || !crate::appearance::is_graphite(&env) || !ctx.input(|i| i.focused) {
        return;
    }

    let Some(focus) = craft_ui::runtime::focus::focused_rec(ctx) else { return };
    let stop = focus.stop;

    // Leave text fields, value controls and the active parts of composite controls alone
    let button = stop.keys == Button::KEYS || stop.keys == Checkbox::KEYS;
    if stop.host || stop.text || stop.part.is_some() || !button {
        return;
    }

    let Some(control) = craft_ui::contract::response_of(ui, stop.id) else { return };
    if !control.enabled() || !control.rect.is_positive() {
        return;
    }

    let layer = ctx.read_response(stop.root).map_or(control.layer_id, |root| root.layer_id);
    let tokens = &env.tokens;
    let face = crate::docking::title_controls::pixel_rect(ui, layer, control.rect);
    let gap = tokens.stroke.thin * 2.0;
    let key = dock_focus_key(ctx);
    let ink =
        if ctx.data(|data| data.get_temp::<egui::Id>(key)) == Some(stop.id) { crate::appearance::dock_title_ink(&env, true) } else { tokens.color.text.normal };
    let stroke = egui::Stroke::new(tokens.stroke.thin, craft_ui::style::rgba_color(ink));
    let radius = UiTokens::corner(tokens.shape.radius.control + gap);
    let painter = egui::Painter::new(ctx.clone(), layer, ui.clip_rect());
    painter.rect_stroke(face.expand(gap), radius, stroke, egui::StrokeKind::Outside);
}

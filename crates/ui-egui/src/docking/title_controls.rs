//! The title buttons of a panel or graph view, in the same order docked and detached.

use super::Panel;
use super::title_actions::{self, PanelTitleAction, PanelTitleTarget};
use crate::{MaterialCraftApp, i18n::trf};
use craft_behavior::IconId;
use craft_i18n::Direction;
use craft_theme::{Rgba, Tokens, Variant};
use craft_ui::buttons::{IconButton, PressFocus};
use craft_ui::contract::{Meta, Props as _, Show as _};
use craft_ui::primitives::{Glyph, IconSpec, paint_icon};
use craft_ui::runtime::env::Env;
use craft_ui::style::UiTokens;
use egui::emath::GuiRounding as _;

/// Keep each title action on the same device pixel grid when a dock divider or document tab starts between pixels.
#[derive(craft_ui::contract::MemoProps)]
struct TitleGlyph {
    icon: IconId,
}

impl Glyph for TitleGlyph {
    fn directional(&self) -> bool {
        true
    }

    fn paint(&self, painter: &egui::Painter, tokens: &UiTokens, rect: egui::Rect, color: egui::Color32, mirrored: bool) {
        let scale = painter.pixels_per_point();
        let rect = egui::Rect::from_min_size(rect.min.round_to_pixels(scale), rect.size().round_to_pixels(scale));
        let direction = if mirrored { Direction::Rtl } else { Direction::Ltr };
        paint_icon(painter, tokens, direction, rect, &IconSpec::svg(self.icon.clone()).data_color(color.into()));
    }
}

// Keep the hover tint visible on both the rail and the selected toolbar
fn hover_fill(tokens: &Tokens) -> Rgba {
    const HOVER_OPACITY: f32 = 0.18;
    tokens.color.text.normal.faded(HOVER_OPACITY)
}

const TITLE_BUTTON: Variant =
    Variant::Custom(craft_theme::CustomVariant::new::<<IconButton<'static> as Meta>::StyleKey>("materialcraft.panel-title", |tokens| {
        const PRESSED_OPACITY: f32 = 0.32;
        let mut face = Variant::GHOST.resolve(tokens);
        face.text.rest = tokens.color.line.grip;
        face.fill.hover = hover_fill(tokens);
        face.fill.pressed = tokens.color.text.normal.faded(PRESSED_OPACITY);
        face.edge = None;
        face
    }));

fn can_pin(target: PanelTitleTarget) -> bool {
    matches!(target, PanelTitleTarget::Graph(_) | PanelTitleTarget::Properties | PanelTitleTarget::Panel(Panel::View2d | Panel::View3d))
}

/// A click can give a tab keyboard focus. Only keyboard or assistive navigation needs a focus ring.
/// Keep the input mode per viewport so clicking another dock window does not change this one's indication.
pub(crate) fn keyboard_navigation(ctx: &egui::Context) -> bool {
    let mode = ctx.input(|input| {
        input.raw.events.iter().rev().find_map(|event| match event {
            egui::Event::PointerButton { pressed: true, .. } | egui::Event::Touch { phase: egui::TouchPhase::Start, .. } => Some(false),
            egui::Event::Key { pressed: true, .. } => Some(true),
            egui::Event::AccessKitActionRequest(request) if request.action == egui::accesskit::Action::Focus => Some(true),
            _ => None,
        })
    });
    let id = egui::Id::unique(("dock title keyboard navigation", ctx.viewport_id()));
    ctx.data_mut(|data| {
        if let Some(keyboard) = mode {
            data.insert_temp(id, keyboard);
        }
        data.get_temp::<bool>(id).unwrap_or(false)
    })
}

pub(crate) fn focus_ring(env: &Env, painter: &egui::Painter, rect: egui::Rect, ink: Rgba) {
    let stroke = egui::Stroke::new(env.tokens.stroke.focus, craft_ui::style::rgba_color(ink));
    painter.rect_stroke(rect, 0.0, stroke, egui::StrokeKind::Inside);
}

/// Keep the rail on physical pixels even when the splitter or its layer has a fractional origin.
pub(crate) fn pixel_rect(ui: &egui::Ui, layer: egui::LayerId, rect: egui::Rect) -> egui::Rect {
    let screen = ui.ctx().layer_transform_to_global(layer).unwrap_or_default();
    screen.inverse() * (screen * rect).round_to_pixels(ui.ctx().pixels_per_point())
}

/// Give a lone dock tab the panel's bold caption while the dock retains its tab, menu, focus and drag target.
/// The rail spans the whole panel, including the portion outside the dock's optional host-items slot.
pub(crate) fn caption(app: &mut MaterialCraftApp, ui: &mut egui::Ui, target: PanelTitleTarget, title: &str, rect: egui::Rect, focused: bool) {
    let rect = pixel_rect(ui, ui.layer_id(), rect);
    let mut bar = ui.new_child(egui::UiBuilder::new().id_salt("panel title").max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    bar.set_clip_rect(rect);
    let env = Env::of(&bar);
    // Align title icons to the same inset whether or not the dock has a pin action
    let pad = env.tokens.space.pad.control + env.tokens.space.gap.tight;
    bar.painter().rect_filled(rect, 0.0, craft_ui::style::rgba_color(crate::appearance::dock_title_fill(&env)));
    let (action, edge) = trailing(app, &mut bar, target, title, rect);
    let face = egui::Rect::from_min_max(rect.min + egui::vec2(pad, 0.0), egui::pos2(edge - pad, rect.bottom()));
    heading(&bar, bar.painter(), target, title, face, true);
    if focused && keyboard_navigation(bar.ctx()) && face.is_positive() {
        focus_ring(&env, bar.painter(), face, crate::appearance::dock_title_ink(&env, true));
    }

    if let Some(action) = action {
        title_actions::invoke(app, target, action);
    }
}

pub(super) fn grouped_heading(ui: &egui::Ui, layer: egui::LayerId, target: PanelTitleTarget, title: &str, rect: egui::Rect, active: bool, focused: bool) {
    let rect = pixel_rect(ui, layer, rect);
    let env = Env::of(ui);
    let graphite = crate::appearance::is_graphite(&env);
    let mut face = rect.shrink2(egui::vec2(2.0 * env.tokens.space.pad.control, 0.0));
    let close = (!active).then(|| {
        let side = if graphite { dimensions(ui, rect.height()).0 } else { env.tokens.size.icon.md };
        let at_start = craft_ui::runtime::windows::os_of(ui.ctx()).is_mac() != env.direction.is_rtl();
        let x = if at_start {
            let start = face.left();
            face.min.x += side + env.tokens.space.gap.inline;
            start + side / 2.0
        } else {
            let end = face.right();
            face.max.x -= side + env.tokens.space.gap.inline;
            end - side / 2.0
        };
        egui::Rect::from_center_size(egui::pos2(x, rect.center().y), egui::Vec2::splat(side))
    });
    let over_close = close.is_some_and(|r| ui.ctx().rect_contains_pointer(layer, r));
    let hovered = ui.ctx().rect_contains_pointer(layer, rect) && !(graphite && over_close);
    let fill = if active || hovered { crate::appearance::dock_tab_fill(&env, active) } else { crate::appearance::dock_title_fill(&env) };

    // Cover the native selection stroke without replacing the dock’s hit targets
    let painter = egui::Painter::new(ui.ctx().clone(), layer, rect.expand(env.tokens.stroke.focus / 2.0));
    painter.rect_filled(rect, 0.0, craft_ui::style::rgba_color(fill));
    if focused {
        painter.rect_stroke(rect, 0.0, egui::Stroke::new(env.tokens.stroke.focus, craft_ui::style::rgba_color(fill)), egui::StrokeKind::Middle);
    }

    if let Some(close) = close {
        if over_close && !graphite {
            painter.rect_filled(close, UiTokens::corner(env.tokens.shape.radius.control), craft_ui::style::rgba_color(hover_fill(&env.tokens)));
        }
        let glyph = egui::Rect::from_center_size(close.center(), egui::Vec2::splat(env.tokens.size.icon.glyph_sm));
        let icon = TitleGlyph { icon: IconId::new("mc-close") };
        let mut spec = IconSpec::glyph(&icon);
        if graphite {
            use crate::appearance::motion::{Trigger, blend, fade};
            use craft_ui::style::rgba_color;
            let hot = crate::appearance::graphite::ACTIVE_GLYPH;
            let t = fade(ui.ctx(), &env, ui.make_persistent_id(("tab-close", target)), over_close, Trigger::Hover);
            let rest = crate::appearance::graphite::palette(&env).accent.dock_glyph;
            spec = spec.data_color(blend(rgba_color(rest), rgba_color(hot), t).into());
        }
        paint_icon(&painter, &env.tokens, env.direction, glyph, &spec);
    }

    let band = env.tokens.typography.body_strong.line_height.max(env.tokens.size.icon.sm).min(rect.height());
    face.min.y = rect.center().y - band / 2.0;
    face.max.y = face.min.y + band;
    if !face.is_positive() {
        return;
    }

    heading(ui, &painter, target, title, face, active);
    if focused && keyboard_navigation(ui.ctx()) {
        // The native focus stroke straddles the lead tab boundary
        let stroke = egui::Stroke::new(env.tokens.stroke.focus, craft_ui::style::rgba_color(crate::appearance::dock_title_ink(&env, true)));
        painter.rect_stroke(rect, 0.0, stroke, egui::StrokeKind::Middle);
    }
}

/// Only the panel kind is a heading. Preserve the user's spelling, acronyms and separators in its subject.
pub(crate) fn display_title(title: &str) -> String {
    match title.rsplit_once(" - ") {
        Some((subject, panel)) => format!("{subject} - {}", craft_i18n::to_display_upper(panel)),
        None => craft_i18n::to_display_upper(title),
    }
}

pub(crate) fn heading(bar: &egui::Ui, painter: &egui::Painter, target: PanelTitleTarget, title: &str, rect: egui::Rect, active: bool) {
    use craft_ui::primitives::{ContentPainterCx, TextRun};
    use craft_ui::style::{Ink, TypeRole};

    if !rect.is_positive() {
        return;
    }

    let env = Env::of(bar);
    let side = env.tokens.size.icon.sm;
    let icon = egui::Rect::from_center_size(egui::pos2(rect.left() + side / 2.0, rect.center().y), egui::Vec2::splat(side));
    let mut glyph = IconSpec::svg(IconId::new(title_actions::glyph(target)));
    let strong = active && crate::appearance::is_graphite(&env) || crate::appearance::accent_dock(&env);
    let title_color = craft_ui::style::rgba_color(crate::appearance::dock_title_ink(&env, active));
    if strong {
        glyph = glyph.data_color(title_color.into());
    }
    paint_icon(painter, &env.tokens, env.direction, icon, &glyph);
    let text = egui::Rect::from_min_max(egui::pos2(icon.right() + env.tokens.space.pad.control, rect.top()), rect.max);
    if text.is_positive() {
        // Paint on the existing tab layer so its accessible name and hit target stay with the dock.
        let ink = if active { Ink::OnPanel } else { Ink::Muted };
        ContentPainterCx::new(painter.with_clip_rect(text), &env, ink).with_draw(|draw| {
            // Craft's Section title centres the capitals of its BodyStrong face.
            let role = TypeRole::BodyStrong;
            let capitals = draw.layout(&TextRun::new("H").role(role), f32::INFINITY);
            let mut run = TextRun::new(display_title(title)).role(role).elide();
            if strong {
                run = run.data_color(title_color.into());
            }
            let layout = draw.layout(&run, text.width());
            let y = text.center().y - capitals.galley.mesh_bounds.center().y;
            draw.galley(egui::pos2(draw.text_x(text, &run, &layout), y), &layout);
        });
    }
}

/// Size the group as one unit so all actions remain available in a narrow dock.
fn dimensions(ui: &egui::Ui, height: f32) -> (f32, f32, f32) {
    let env = Env::of(ui);
    let side = craft_ui::style::StyleCx::of_env(ui.ctx(), &env).control_of(craft_theme::ControlSize::Sm).height.min(height);
    (side, env.tokens.space.gap.tight, (height - side) * 0.5)
}

pub(crate) fn trailing(app: &MaterialCraftApp, ui: &mut egui::Ui, target: PanelTitleTarget, title: &str, rect: egui::Rect) -> (Option<PanelTitleAction>, f32) {
    let rect = pixel_rect(ui, ui.layer_id(), rect);
    let count = if can_pin(target) { 4.0 } else { 3.0 };
    let (side, gap, inset) = dimensions(ui, rect.height());
    let width = side * count + gap * (count - 1.0) + inset;
    let bounds = egui::Rect::from_min_max(egui::pos2((rect.right() - width).max(rect.left()), rect.top()), rect.right_bottom());
    let mut buttons = ui.new_child(egui::UiBuilder::new().id_salt("title actions").max_rect(bounds).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let (action, _) = show(app, &mut buttons, target, title, true, rect.height());
    (action, bounds.left())
}

pub(crate) fn show(
    app: &MaterialCraftApp,
    ui: &mut egui::Ui,
    target: PanelTitleTarget,
    title: &str,
    active: bool,
    height: f32,
) -> (Option<PanelTitleAction>, egui::Rect) {
    let (side, gap, inset) = dimensions(ui, height);
    let count = if !active {
        1.0
    } else if can_pin(target) {
        4.0
    } else {
        3.0
    };
    let scale = (ui.available_width() / (count * side + (count - 1.0) * gap + inset)).clamp(0.0, 1.0);
    let side = side * scale;
    ui.spacing_mut().item_spacing.x = gap * scale;
    let graphite = crate::appearance::is_graphite(&Env::of(ui));
    let key = match target {
        PanelTitleTarget::Graph(id) => format!("graph.tabs.{id}"),
        PanelTitleTarget::Properties => "properties".into(),
        PanelTitleTarget::Panel(panel) => panel.name().replace(' ', "").to_ascii_lowercase(),
    };

    let mut action = None;
    let label = |template| trf(template, &[("title", &title)]);
    let mut button = |glyph: &'static str, template, suffix, command| {
        let name = label(template);
        let pin = (command == PanelTitleAction::Pin).then(|| title_actions::is_pinned(app, target));
        let icon = TitleGlyph { icon: IconId::new(glyph) };
        let (_, rect) = ui.allocate_space(egui::Vec2::splat(side));
        let button = crate::toolbar::option_button(IconSpec::glyph(&icon));
        let button = button.variant(if graphite { crate::toolbar::DOCK_BUTTON } else { TITLE_BUTTON });
        let button = button
            .id_salt(suffix)
            .automation_key(format!("{key}.{suffix}"))
            .label(name.clone())
            .tooltip(name)
            .enabled(title_actions::available(app, target, command))
            .selected(pin.unwrap_or(false))
            .press_focus(PressFocus::Keep)
            .show_at(ui, rect);
        if graphite && button.response.has_focus() {
            crate::toolbar::remember_dock_focus(&button.response);
        }
        if let Some(pinned) = pin {
            ui.ctx().accesskit_node_builder(button.response.id, |node| node.set_toggled(pinned.into()));
        }

        if button.clicked() {
            action = Some(command);
        }
        button.response.rect
    };

    if active {
        if can_pin(target) {
            let pinned = title_actions::is_pinned(app, target);
            button("mc-pin", if pinned { "Unpin {title}" } else { "Pin {title}" }, "pin", PanelTitleAction::Pin);
        }

        let floating = title_actions::is_floating(app, target);
        let maximized = title_actions::is_maximized(app, target);
        button(if floating { "mc-dock" } else { "mc-float" }, if floating { "Dock {title}" } else { "Undock {title}" }, "undock", PanelTitleAction::Undock);
        button("mc-maximize", if maximized { "Restore {title}" } else { "Maximize {title}" }, "maximize", PanelTitleAction::Maximize);
    }

    let close = button("mc-close", "Close {title}", "close", PanelTitleAction::Close);
    ui.add_space((inset - gap).max(0.0) * scale);
    (action, close)
}

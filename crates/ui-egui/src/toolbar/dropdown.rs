//! Toolbar buttons are compact. Open their rows in the same menu layer as the main menu bar.

use crate::appearance::motion;
use craft_theme::ControlSize;
use craft_ui::contract::{Bind, Component as _, Looks, Outcome as _, POPUP_PAD, Show, ShowContainer as _, ThemeScope, Trigger};
use craft_ui::layout_components::Stack;
use craft_ui::list::{HoverTint, ListRow, SelectedTint};
use craft_ui::menu::{Menu, MenuItem, layer};
use craft_ui::popover::Popover;
use craft_ui::primitives::{IconSpec, paint_icon};
use craft_ui::runtime::env::{Env, Label, with_env};
use craft_ui::style::{UiTokens, rgba_color};
use egui::emath::GuiRounding as _;
use egui::{Response, Ui};

/// Keep Craft's interaction, focus and option list. Match the field background
/// and disclosure to Graph search, including fitted controls and table editors.
pub(crate) trait Picker: Show {
    const EDITABLE: bool;

    fn show_picker(self, ui: &mut Ui) -> Self::Output {
        let out = self.show(ui);
        picker_face(ui, out.response(), Self::EDITABLE);
        out
    }

    fn show_picker_at(self, ui: &mut Ui, rect: egui::Rect) -> Self::Output {
        let out = self.show_at(ui, rect);
        picker_face(ui, out.response(), Self::EDITABLE);
        out
    }
}

fn picker_face(ui: &Ui, field: &Response, editable: bool) {
    if !field.enabled() {
        block_disabled_press(ui, field);
    }
    Arrow::new(ui).paint(field, editable);
}

/// In the dock's shared pointer arena a disabled Select's face still toggles its popup on
/// pointer down, one frame before the disabled control closes it. Catch just that press,
/// without adding a focus stop or replacing the disabled combo box in the access tree.
pub(crate) fn block_disabled_press(ui: &Ui, field: &Response) {
    if ui.is_enabled() && ui.is_rect_visible(field.rect) && Env::of(ui).arena.is_some() && !craft_ui::runtime::measure::active(ui.ctx()) {
        ui.interact(field.rect, field.id.with("disabled-field"), egui::Sense::CLICK);
    }
}

impl<T: craft_behavior::Value> Picker for craft_ui::pickers::Select<'_, T> {
    const EDITABLE: bool = false;
}

impl Picker for craft_ui::pickers::ComboBox<'_> {
    const EDITABLE: bool = true;
}

fn arrow_icon() -> IconSpec<'static> {
    IconSpec::svg(craft_behavior::IconId::new("mc-chevron"))
}

pub(crate) fn arrow_slot(env: &Env, field: egui::Rect) -> egui::Rect {
    let inside = field.shrink(env.tokens.stroke.thin);
    let width = env.tokens.size.control.sm.min(inside.width());
    let end = if env.direction.is_rtl() { inside.left() + width * 0.5 } else { inside.right() - width * 0.5 };
    egui::Rect::from_center_size(egui::pos2(end, inside.center().y), egui::vec2(width, width.min(inside.height())))
}

/// Table editors report their response in a callback without the enclosing Ui.
pub(crate) struct Arrow {
    env: Env,
    clip: egui::Rect,
}

impl Arrow {
    pub(crate) fn new(ui: &Ui) -> Self {
        Self { env: Env::of(ui), clip: ui.clip_rect() }
    }

    pub(crate) fn paint(&self, field: &Response, editable: bool) {
        let env = &self.env;
        if craft_ui::runtime::measure::active(&field.ctx) || !self.clip.intersects(field.rect) {
            return;
        }
        let enabled = field.enabled() && env.enabled;
        // Craft gives this arrow the same button part as the dock collapse button.
        // Keep the dropdown's pointer here and the text cursor over the editor.
        if editable && enabled && craft_ui::runtime::pointer::active_part(&field.ctx, field.id).is_some_and(|part| part.key.name() == "chevron") {
            craft_ui::runtime::cursor::request(&field.ctx, craft_behavior::CursorIcon::Default.into(), craft_behavior::CursorPriority::Hover);
        }
        if !crate::appearance::is_graphite(env) {
            return;
        }
        let tokens = &env.tokens;
        let open = enabled && craft_ui::runtime::overlay::open_popups(&field.ctx).iter().any(|(_, anchor, _)| *anchor == field.rect);
        let rect = field.rect.round_to_pixels(field.ctx.pixels_per_point());
        if enabled && !editable {
            keep_well_fill(field, rect, tokens);
        }
        let painter = field.ctx.layer_painter(field.layer_id).with_clip_rect(self.clip.intersect(rect));
        let slot = arrow_slot(env, rect);
        let glyph = arrow_face(&painter, env, field, slot, open);
        let icon = egui::Rect::from_center_size(slot.center(), egui::Vec2::splat(tokens.size.icon.md));
        paint_icon(&painter, tokens, env.direction, icon, &glyph);
    }
}

/// Share the same transition across pickers, table cells and the graph search button.
/// The native field owns its focus edge. Keep the accent when focus moves into the popup.
pub(crate) fn arrow_face(painter: &egui::Painter, env: &Env, field: &Response, slot: egui::Rect, open: bool) -> IconSpec<'static> {
    if craft_ui::runtime::measure::active(&field.ctx) || !painter.clip_rect().intersects(slot) {
        return arrow_icon();
    }

    let tokens = &env.tokens;
    let colors = &tokens.color;
    let radius = tokens.shape.radius.control;
    let enabled = field.enabled() && env.enabled;
    let t = motion::fade(&field.ctx, env, field.id.with("dropdown-open"), enabled && open, motion::Trigger::State);
    let (fill, ink) = if enabled {
        let accent = rgba_color(colors.accent.fill);
        (motion::blend(rgba_color(colors.surface.sunken), accent, t), motion::blend(accent, rgba_color(super::ACTIVE_GLYPH), t))
    } else {
        (rgba_color(colors.state.disabled_fill), rgba_color(colors.text.disabled))
    };
    painter.rect_filled(slot, radius, fill);
    if enabled && t > 0.0 && !craft_ui::runtime::focus::is_focused(&field.ctx, field.id) {
        let stroke = egui::Stroke::new(tokens.stroke.thin, rgba_color(colors.line.focus).gamma_multiply(t));
        painter.rect_stroke(field.rect.round_to_pixels(painter.pixels_per_point()), radius, stroke, egui::StrokeKind::Inside);
    }
    arrow_icon().data_color(ink.into())
}

/// A Select fades both into and out of hover, even after the pointer leaves.
/// Restore its backing on every frame, preserving the focus stroke and popup rows.
fn keep_well_fill(field: &Response, rect: egui::Rect, tokens: &UiTokens) {
    field.ctx.graphics_mut(|layers| {
        let Some(list) = layers.get_mut(field.layer_id) else { return };
        // The field just painted. Start there instead of rescanning the whole dock for each picker
        for index in (0..list.next_idx().0).rev() {
            let mut found = false;
            list.mutate_shape(egui::layers::ShapeIdx(index), |entry| {
                if let egui::Shape::Rect(r) = &mut entry.shape
                    && r.rect == rect
                    && r.fill.a() != 0
                    && r.stroke.is_empty()
                {
                    r.fill = rgba_color(tokens.color.surface.sunken.with_alpha(r.fill.a()));
                    found = true;
                }
            });
            if found {
                break;
            }
        }
    });
}

pub(super) fn install(looks: &mut Looks) {
    // Context menus and menus opened outside a toolbar share the main menu's row height.
    looks.style::<MenuItem<'_>>(|cx, key| {
        let mut menu = *cx;
        if crate::appearance::is_graphite_style(cx) {
            menu.size = ControlSize::Md;
        }
        MenuItem::style(&menu, key)
    });
    looks.style::<ListRow<'_>>(|cx, mut key| {
        if !crate::appearance::is_graphite_style(cx) {
            return ListRow::style(cx, key);
        }

        let mut tokens = cx.tokens.tokens().as_ref().clone();
        if key.option {
            // Square the row highlight without changing the popup or its trigger.
            tokens.shape.radius.control = 0.0;
            // Use the menu's single pointer/keyboard highlight for paint only.
            // The saved option keeps its check and selection without a second fill.
            if !key.command {
                key.command = true;
                tokens.color.state.selected = craft_theme::Rgba::TRANSPARENT;
                tokens.color.state.selected_hover = craft_theme::Rgba::TRANSPARENT;
                // A saved choice off the highlight sits on the popup, even in a light theme.
                tokens.color.text.on_selected = tokens.color.text.normal;
            }
        } else if !key.command {
            let palette = crate::appearance::graphite::style_palette(cx);
            if cx.mode() == craft_theme::Mode::Light && cx.env::<SelectedTint>() == crate::sidebar::selection_tint(palette.accent.tree_selection) {
                tokens.color.text.on_selected = tokens.color.text.normal;
            }
            // Preserve a list's existing hover color until the actual selection changes.
            let library = HoverTint::new(rgba_color(palette.asset_hover).into());
            if cx.env::<HoverTint>() == library {
                tokens.shape.radius.control = 0.0;
            } else {
                tokens.color.state.pressed = tokens.color.state.hover;
            }
        }
        let tokens = UiTokens::new(tokens.into(), cx.mode(), cx.contrast(), cx.density());
        let mut option = *cx;
        option.tokens = &tokens;
        ListRow::style(&option, key)
    });
}

pub(crate) fn show(ui: &mut Ui, label: impl Into<Label>, button: &Response, rows: impl FnMut(&mut Ui)) {
    bound(ui, label, button, None, rows);
}

pub(crate) fn values(ui: &mut Ui, label: impl Into<Label>, button: &Response, rows: impl FnMut(&mut Ui)) {
    dropdown(ui, label.into(), button, None, true, rows);
}

/// A manual open request replaces the button trigger. Report the close to the caller.
pub(crate) fn bound(ui: &mut Ui, label: impl Into<Label>, button: &Response, open: Option<&mut bool>, rows: impl FnMut(&mut Ui)) -> bool {
    dropdown(ui, label.into(), button, open, false, rows)
}

fn dropdown(ui: &mut Ui, label: Label, button: &Response, open: Option<&mut bool>, values: bool, mut rows: impl FnMut(&mut Ui)) -> bool {
    let (trigger, open) = match open {
        Some(open) => (Trigger::Manual, Bind::bound(open)),
        None => (Trigger::Press, Bind::kept()),
    };

    let shown = Popover::new(label.clone(), open).pad(POPUP_PAD).overlay(|_| layer(false).opened_by(button, trigger)).show(ui, |ui, _| {
        body(ui, Stack::new(), |ui| {
            let menu = Menu::inline(label.clone()).wraps(true);
            let menu = if values { menu.values() } else { menu };
            menu.show(ui, |ui, _| rows(ui));
        });
    });
    shown.output.closed.is_some()
}

/// Give manually anchored menus the same font, palette and row size as a menu button.
pub(crate) fn body(ui: &mut Ui, stack: Stack<'_>, mut contents: impl FnMut(&mut Ui)) {
    let mut theme = ThemeScope::new();
    if let Some(root) = crate::appearance::graphite::menu_theme(&Env::of(ui)) {
        theme = theme.theme(root.clone());
    }
    with_env(
        ui,
        |scope| scope.size = Some(ControlSize::Md),
        |ui| {
            stack.theme(theme).show(ui, |ui, _| contents(ui));
        },
    );
}

/// Keep the menu's column alignment when its caption already matches the rows.
/// Otherwise use a non-interactive group heading with an explicit body role.
pub(crate) fn heading(ui: &mut Ui, label: &'static str) {
    let typography = &Env::of(ui).tokens.typography;
    if typography.caption.size == typography.body.size {
        MenuItem::heading(label).show(ui);
    } else {
        ListRow::new(label).caption_head().role(craft_ui::style::TypeRole::Body).show(ui);
    }
}

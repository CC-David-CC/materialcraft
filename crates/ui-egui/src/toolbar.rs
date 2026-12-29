//! Shared toolbar controls and the status bar at the bottom of the window.

mod button_navigation;
pub(crate) mod checkbox;
pub(crate) mod dialog_tabs;
pub(crate) mod dropdown;
pub(crate) mod table;

use button_navigation::ButtonNavigation;
pub(crate) use button_navigation::{collection_cursor, finish, navigation, remember_dock_focus, request_hand};
use craft_theme::{ControlSize, CustomVariant, Variant, variant::Tone};
use craft_ui::bars::{Bar, BarKind, StatusMessage};
use craft_ui::buttons::{ActiveLook, Button, IconButton, ToggleButton};
use craft_ui::contract::{Bind, BodyCx, Component as _, Looks, Meta, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Shade, Spinner, Text};
use craft_ui::primitives::IconSpec;
use craft_ui::style::{GlyphRole, StyleCx, SurfaceKind, UiTokens};
use craft_ui::value_drag::AngleDial;
use egui::Ui;

use crate::MaterialCraftApp;
use crate::appearance::graphite::ACTIVE_GLYPH;
use crate::i18n::tr;

/// Delay only the paint, so fast clicks go straight from hover to the committed state.
/// The control still handles input immediately and decides whether it owns the press.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
pub(crate) struct ButtonHeld {
    down: bool,
    animated: bool,
}

impl ButtonHeld {
    const DELAY: std::time::Duration = std::time::Duration::from_millis(crate::appearance::motion::CONTROLS.press_delay as u64);

    pub(crate) fn from_input(ctx: &egui::Context, raw: &egui::RawInput) -> Self {
        let animated = ctx.global_style().animation_time > 0.0 && craft_ui::runtime::env::system_appearance(ctx).appearance.reduced_motion != Some(true);
        Self { down: Self::held(ctx, raw), animated }
    }

    fn held(ctx: &egui::Context, raw: &egui::RawInput) -> bool {
        // Before egui processes the events its pointer still describes the previous frame.
        // A new press, a release and a same-frame click all start with the ordinary face.
        if !raw.focused
            || raw
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::PointerButton { button: egui::PointerButton::Primary, .. } | egui::Event::WindowFocused(false)))
        {
            return false;
        }
        ctx.input(|i| {
            let now = raw.time.unwrap_or(i.time + f64::from(raw.predicted_dt));
            i.pointer.primary_down() && i.pointer.press_start_time().is_some_and(|start| now - start >= Self::DELAY.as_secs_f64())
        })
    }

    /// A stationary pointer produces no events to wake a long press.
    pub(crate) fn repaint_when_due(ctx: &egui::Context) {
        let remaining = ctx.input(|i| {
            if !i.pointer.primary_down() {
                return None;
            }
            let elapsed = i.time - i.pointer.press_start_time()?;
            Some(Self::DELAY.as_secs_f64() - elapsed)
        });
        if let Some(delay) = remaining.filter(|delay| *delay > 0.0 && *delay <= Self::DELAY.as_secs_f64()) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(delay));
        }
    }

    pub(crate) fn visible(env: &craft_ui::runtime::env::Env) -> bool {
        env.view().get::<Self>().down
    }
}

#[derive(Clone, Copy)]
enum Face {
    Action,
    Glyph,
    Menu,
    Toggle,
}

/// A held accent button keeps its light label or glyph. Use the darker of the
/// two neutrals so the mark stays legible when the canvas is light.
pub(crate) fn held_accent_fill(colors: &craft_theme::ColorTokens) -> craft_theme::Rgba {
    let neutral = colors.surface.title;
    let muted = colors.text.muted;
    if craft_theme::relative_luminance(neutral) < craft_theme::relative_luminance(muted) { neutral } else { muted }
}

fn button_style<C: craft_ui::contract::Component>(cx: &StyleCx<'_>, key: C::StyleKey, face: Face) -> C::Style {
    let mut tokens = cx.tokens.tokens().as_ref().clone();
    let colors = &mut tokens.color;
    if cx.env::<ButtonNavigation>().0 {
        colors.line.focus = craft_theme::Rgba::TRANSPARENT;
    }
    let mut styled = *cx;
    if matches!(face, Face::Glyph | Face::Menu | Face::Toggle) {
        colors.text.on_accent_fill = ACTIVE_GLYPH;
        if matches!(face, Face::Menu) {
            colors.text.faint = if cx.variant == SELECTED_MENU_TOOL { ACTIVE_GLYPH } else { colors.accent.fill };
        }
        if matches!(face, Face::Toggle) {
            tokens.space.gap.inline = 0.0;
        }
        styled.size = ControlSize::Sm;
        colors.state.pressed = craft_theme::Rgba::TRANSPARENT;
    } else {
        if cx.variant == Variant::SECONDARY {
            styled = cx.with_variant(Variant::look(craft_theme::variant::Emphasis::Filled, Tone::Neutral));
            colors.line.control_edge = craft_theme::Rgba::TRANSPARENT;
            colors.accent.border = craft_theme::Rgba::TRANSPARENT;
            colors.state.hover = colors.state.pressed;
        }
        // Keep the label at its regular weight and size the face independently of the text
        if cx.variant == Variant::SECONDARY || cx.variant == Variant::PRIMARY || cx.variant == ACCENT_TOGGLE || cx.variant == Variant::DANGER {
            tokens.space.pad.control = tokens.size.button * 0.5;
        }
        colors.state.pressed = colors.state.hover;
    }
    // Keep the pressed color available during release. The animation driver owns the dwell
    // for action buttons, while a static face needs the clock gate for fast clicks.
    let held = cx.env::<ButtonHeld>();
    if held.down || (held.animated && matches!(face, Face::Action)) {
        // Neutral buttons keep the panel's ink. Selected buttons keep the accent's ink.
        colors.state.pressed = colors.surface.title;
        colors.accent.fill_pressed = held_accent_fill(colors);
        colors.surface.primary_pressed = colors.accent.fill_pressed;
        if cx.variant == Variant::DANGER {
            // Pair the neutral held face with its own ink instead of the status ink.
            styled = cx.with_variant(HELD_DANGER);
        }
    } else {
        // A quick click keeps the hover shade until the button commits.
        colors.accent.fill_pressed = colors.accent.fill_hover;
        colors.surface.primary_pressed = colors.surface.primary_hover;
        if cx.variant == Variant::DANGER {
            colors.status.bad.solid_pressed = colors.status.bad.solid_hover;
        }
    }
    if cx.variant == DOCK_BUTTON {
        let accent = crate::appearance::graphite::style_palette(cx).accent;
        colors.line.grip = accent.dock_glyph;
        if cx.mode() == craft_theme::Mode::Light {
            // Keep the pinned state distinct from the title bar
            colors.surface.title = accent.fill;
            colors.accent.fill = accent.pinned;
            colors.accent.fill_hover = accent.pinned_hover;
            colors.accent.fill_pressed = accent.pinned_hover;
            colors.text.disabled = accent.dock_disabled;
        }
    } else if matches!(face, Face::Glyph | Face::Menu | Face::Toggle) {
        let palette = crate::appearance::graphite::style_palette(cx);
        colors.line.grip = palette.toolbar_glyph;
        colors.text.disabled = palette.toolbar_disabled;
        if matches!(face, Face::Glyph) {
            colors.text.faint = palette.toolbar_disabled;
        }
    }
    let tokens = UiTokens::new(tokens.into(), cx.mode(), cx.contrast(), cx.density());
    styled.tokens = &tokens;
    C::style(&styled, key)
}

// ToggleButton only accepts secondary and ghost by name. Bind the existing
// primary palette to the toggle style so the off face keeps the button accent.
pub(crate) const ACCENT_TOGGLE: Variant =
    Variant::Custom(CustomVariant::new::<<ToggleButton<'static> as Meta>::StyleKey>("materialcraft.accent-toggle", |tokens| Variant::PRIMARY.resolve(tokens)));

const HELD_DANGER: Variant = Variant::Custom(CustomVariant::new::<<Button<'static> as Meta>::StyleKey>("materialcraft.held-danger", |tokens| {
    let mut look = Variant::DANGER.resolve(tokens);
    look.fill.pressed = tokens.color.surface.title;
    look.text.pressed = tokens.color.text.normal;
    look
}));

/// Use a single glyph treatment even for command buttons created by BarItems.
fn glyph_look(tokens: &craft_theme::Tokens) -> craft_theme::VariantLook {
    let mut look = Variant::GHOST.resolve(tokens);
    look.fill.hover = look.fill.rest;
    look.fill.pressed = tokens.color.state.pressed;
    look.text.rest = tokens.color.line.grip;
    look.text.hover = crate::appearance::graphite::toolbar_highlight_ink(tokens);
    look.text.pressed = look.text.hover;
    look.edge = None;
    look
}

fn dock_look(tokens: &craft_theme::Tokens) -> craft_theme::VariantLook {
    let mut look = glyph_look(tokens);
    look.text.hover = ACTIVE_GLYPH;
    look.text.pressed = ACTIVE_GLYPH;
    look
}

const TOOL_BUTTON: Variant = Variant::Custom(CustomVariant::new::<<IconButton<'static> as Meta>::StyleKey>("materialcraft.tool", glyph_look));
pub(crate) const DOCK_BUTTON: Variant = Variant::Custom(CustomVariant::new::<<IconButton<'static> as Meta>::StyleKey>("materialcraft.dock", dock_look));
const MENU_TOOL: Variant = Variant::Custom(CustomVariant::new::<<IconButton<'static> as Meta>::StyleKey>("materialcraft.menu-tool", glyph_look));
const SELECTED_MENU_TOOL: Variant = Variant::Custom(CustomVariant::new::<<IconButton<'static> as Meta>::StyleKey>("materialcraft.menu-tool-on", glyph_look));

/// Keep the trailing menu indicator separate from the icon's hover treatment.
pub(crate) fn menu_tool<'a>(ui: &Ui, button: IconButton<'a>) -> IconButton<'a> {
    let marked = button.popup(craft_ui::contract::PopupKind::Menu).popup_mark(craft_ui::buttons::PopupMark::Menu);
    if crate::appearance::is_graphite(&craft_ui::runtime::env::Env::of(ui)) { marked.variant(MENU_TOOL) } else { marked }
}

/// The menu chevron has a fixed ink. Select it with the button so it stays visible on blue.
pub(crate) fn selectable_menu_tool<'a>(ui: &Ui, button: IconButton<'a>, selected: bool) -> IconButton<'a> {
    let button = menu_tool(ui, button.selected(selected));
    if selected && crate::appearance::is_graphite(&craft_ui::runtime::env::Env::of(ui)) { button.variant(SELECTED_MENU_TOOL) } else { button }
}

/// Search, text edits and dropdowns draw two hairlines inside their frames.
/// Use one toolbar button for their inner height and for the trailing slot.
pub(crate) fn field_height(tokens: &craft_theme::Tokens) -> f32 {
    tokens.size.control.sm + 2.0 * tokens.stroke.thin
}

fn field<C: craft_ui::contract::Component>(looks: &mut Looks) {
    looks.style::<C>(|cx, key| {
        if !crate::appearance::is_graphite_style(cx) {
            return C::style(cx, key);
        }
        let mut tokens = cx.tokens.tokens().as_ref().clone();
        let height = field_height(&tokens);
        tokens.size.control.sm = height;
        tokens.size.control.md = height;
        let tokens = craft_ui::style::UiTokens::new(tokens.into(), cx.mode(), cx.contrast(), cx.density());
        let mut field = *cx;
        field.tokens = &tokens;
        C::style(&field, key)
    });
}

/// The shared dial keeps the same muted hub in every state. Brighten it with the pointer
/// while leaving the native needle, focus ring and circular drag target intact
pub(crate) fn angle_dial<'a>(ui: &mut Ui, build: impl Fn() -> AngleDial<'a>) -> Option<craft_ui::contract::EditResponse<f64>> {
    use crate::appearance::motion::{Trigger, fade};
    use craft_ui::{layout::RowAlign, layout_components::Row};
    // When the grid stacks, its cell fills the panel. Let the row take that width
    // so the dial keeps its square face and matching circular hit area.
    let shown = Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| build().show(ui)).inner?;
    let env = craft_ui::runtime::env::Env::of(ui);
    let response = &shown.response;
    if !response.enabled() || env.read_only || craft_ui::runtime::measure::active(ui.ctx()) {
        return Some(shown);
    }
    // Only the round face takes a press. The corners of the square also receive wheel events.
    let on_face = response.hovered()
        && ui.ctx().pointer_hover_pos().and_then(|at| craft_ui::runtime::pointer::press_winner_at(ui.ctx(), at)).is_some_and(|(id, _)| id == response.id);
    if on_face || response.is_pointer_button_down_on() {
        request_hand(ui.ctx());
    }
    if crate::appearance::is_graphite(&env) {
        let hover = fade(ui.ctx(), &env, response.id.with("dial-hover"), response.hovered(), Trigger::Hover);
        if hover > 0.0 {
            let ink = craft_ui::style::rgba_color(ACTIVE_GLYPH).gamma_multiply(hover);
            ui.painter().circle_filled(response.rect.center(), env.tokens.size.handle.sm * 0.5, ink);
        }
    }
    Some(shown)
}

pub(crate) fn looks() -> Looks {
    let mut looks = Looks::new();
    crate::widgets::install_slider_looks(&mut looks);
    crate::properties::install_button_choices(&mut looks);
    checkbox::install(&mut looks);
    dropdown::install(&mut looks);
    looks.style::<AngleDial<'_>>(|cx, key| {
        if !crate::appearance::is_graphite_style(cx) {
            return AngleDial::style(cx, key);
        }
        // The dial takes its hover and press outlines from the normal text ink
        let mut tokens = cx.tokens.tokens().as_ref().clone();
        tokens.color.text.normal = tokens.color.line.focus;
        let tokens = UiTokens::new(tokens.into(), cx.mode(), cx.contrast(), cx.density());
        let mut dial = *cx;
        dial.tokens = &tokens;
        AngleDial::style(&dial, key)
    });
    // Keycaps use chip padding above and below the caption. Leave a gap between adjacent shortcut rows.
    looks.style::<craft_ui::display::Kbd>(|cx, key| {
        use craft_ui::display::Kbd;
        if !crate::appearance::is_graphite_style(cx) {
            return Kbd::style(cx, key);
        }
        let mut tokens = cx.tokens.tokens().as_ref().clone();
        tokens.space.pad.chip *= 0.5;
        let tokens = UiTokens::new(tokens.into(), cx.mode(), cx.contrast(), cx.density());
        let mut compact = *cx;
        compact.tokens = &tokens;
        Kbd::style(&compact, key)
    });
    looks.style::<craft_ui::tile_grid::Tile<'_>>(|cx, key| {
        use craft_ui::tile_grid::Tile;
        if !crate::appearance::is_graphite_style(cx) {
            return Tile::style(cx, key);
        }
        let mut tokens = cx.tokens.tokens().as_ref().clone();
        let hover = crate::appearance::graphite::style_palette(cx).asset_hover;
        let tint = craft_ui::list::HoverTint::new(craft_ui::style::rgba_color(hover).into());
        tokens.color.state.hover = if cx.env::<craft_ui::list::HoverTint>() == tint { hover } else { tokens.color.state.pressed };
        tokens.color.status.bad.on_neutral = tokens.color.text.normal;
        if key.caption == craft_ui::tile_grid::CaptionPlace::None {
            tokens.shape.radius.control = 0.0;
        }
        let tokens = UiTokens::new(tokens.into(), cx.mode(), cx.contrast(), cx.density());
        let mut tile = *cx;
        tile.tokens = &tokens;
        Tile::style(&tile, key)
    });
    field::<craft_ui::text::TextField<'_>>(&mut looks);
    field::<craft_ui::pickers::SelectFace<'_>>(&mut looks);
    field::<craft_ui::pickers::ComboBox<'_>>(&mut looks);
    // An inactive dock tab delegates its close target to the shared panel tab.
    looks.style::<craft_ui::tabs::Tab<'_>>(|cx, key| {
        use craft_ui::tabs::{Tab, TabKind};
        if key.kind != TabKind::Panel || !crate::appearance::is_graphite_style(cx) {
            return Tab::style(cx, key);
        }
        let mut tokens = cx.tokens.tokens().as_ref().clone();
        tokens.size.icon.md = cx.control_of(ControlSize::Sm).height;
        let tokens = craft_ui::style::UiTokens::new(tokens.into(), cx.mode(), cx.contrast(), cx.density());
        let mut sized = *cx;
        sized.tokens = &tokens;
        Tab::style(&sized, key)
    });
    looks.style::<Button<'_>>(|cx, key| {
        if crate::appearance::is_graphite_style(cx) { button_style::<Button<'_>>(cx, key, Face::Action) } else { Button::style(cx, key) }
    });
    looks.style::<IconButton<'_>>(|cx, key| {
        if !crate::appearance::is_graphite_style(cx) {
            return IconButton::style(cx, key);
        }
        if cx.variant == MENU_TOOL || cx.variant == SELECTED_MENU_TOOL {
            return button_style::<IconButton<'_>>(cx, key, Face::Menu);
        }
        if cx.variant == Variant::GHOST || cx.variant == DOCK_BUTTON {
            let variant = if cx.variant == DOCK_BUTTON { DOCK_BUTTON } else { TOOL_BUTTON };
            return button_style::<IconButton<'_>>(&cx.with_variant(variant), key, Face::Glyph);
        }
        // Graph insertion buttons and the Search arrow supply their own faces.
        if !cx.env::<ButtonNavigation>().0 {
            return IconButton::style(cx, key);
        }

        let mut tokens = cx.tokens.tokens().as_ref().clone();
        tokens.color.line.focus = craft_theme::Rgba::TRANSPARENT;
        let tokens = UiTokens::new(tokens.into(), cx.mode(), cx.contrast(), cx.density());
        let mut styled = *cx;
        styled.tokens = &tokens;
        IconButton::style(&styled, key)
    });
    looks.style::<ToggleButton<'_>>(|cx, mut key| {
        if !crate::appearance::is_graphite_style(cx) {
            return ToggleButton::style(cx, key);
        }
        if !key.icon_only {
            return button_style::<ToggleButton<'_>>(cx, key, Face::Action);
        }
        // Style as a square tile to avoid the kit's built-in icon hover fill.
        key.icon_only = false;
        key.active_look = Some(ActiveLook::Solid);
        let variant = CustomVariant::new::<<ToggleButton<'static> as Meta>::StyleKey>("materialcraft.toggle", glyph_look);
        button_style::<ToggleButton<'_>>(&cx.with_variant(Variant::Custom(variant)), key, Face::Toggle)
    });
    looks
}

/// Common tool row. Let Craft measure the padding with the button, including at larger densities.
pub(crate) fn tools<'a>(label: &'static str) -> Bar<'a> {
    Bar::new(tr(label), BarKind::Tool).control_size(ControlSize::Sm)
}

/// Graphite toolbars share the panel fill, including the first toolbar in a dock.
pub(crate) fn section<'a>(ui: &Ui, label: &'static str) -> Bar<'a> {
    let bar = tools(label);
    if crate::appearance::is_graphite(&craft_ui::runtime::env::Env::of(ui)) { bar } else { bar.surface(SurfaceKind::Background) }
}

/// Finish the last toolbar row inside its own padding, without shifting the content below it.
pub(crate) fn content_divider(ui: &Ui, content: egui::Rect) {
    if content.is_positive() {
        let tokens = &craft_ui::runtime::env::Env::of(ui).tokens;
        let rule = egui::Rect::from_x_y_ranges(content.x_range(), content.top() - tokens.stroke.thin..=content.top());
        ui.painter().rect_filled(rule, 0, craft_ui::style::rgba_color(tokens.color.line.divider));
    }
}

/// The same centered glyph and square for compact toolbar actions.
/// Keep the host's hover, keyboard focus, selection and disabled behavior.
pub(crate) fn option_button<'a>(icon: impl Into<IconSpec<'a>>) -> IconButton<'a> {
    IconButton::new(icon).size(ControlSize::Sm).glyphs(GlyphRole::Tool)
}

pub(crate) fn option_toggle<'a>(label: &'static str, value: &'a mut bool, icon: IconSpec<'a>) -> ToggleButton<'a> {
    ToggleButton::new(label, Bind::bound(value)).icon(icon).icon_only().size(ControlSize::Sm).glyphs(GlyphRole::Tool)
}

/// The body of the shell's status slot: the engine state or the last status message, and the engine readout at the
/// end.
pub fn status_bar(app: &mut MaterialCraftApp, ui: &mut Ui, _cx: &mut BodyCx<'_>) {
    let busy = !app.cooker.suspended && app.cooker.busy();
    let exporting = crate::graph::view_export::progress(app);
    let message = if exporting.is_some() {
        StatusMessage::new(tr("Exporting graph view..."))
    } else if app.cooker.suspended {
        StatusMessage::new(tr("Engine suspended: choose Suspend engine in the Tools menu again (Shift+Escape) to resume")).tone(Tone::Warn)
    } else if busy && let Some(progress) = crate::cook::progress(app) {
        let [width, height] = progress.size;
        let gpu = progress.gpu_operations.load(std::sync::atomic::Ordering::Relaxed);
        StatusMessage::new(crate::i18n::trf(
            "Computing {width} × {height} · {done}/{total} nodes · {gpu} GPU operations",
            &[("width", &width), ("height", &height), ("done", &progress.count()), ("total", &progress.total), ("gpu", &gpu)],
        ))
    } else if busy {
        StatusMessage::new(tr("Computing..."))
    } else {
        StatusMessage::new(app.status.clone())
    };

    let readout = readout(app);
    Bar::new(tr("Status bar"), BarKind::Status)
        .trailing(move |ui, _| {
            if let Some(done) = exporting {
                craft_ui::display::Progress::new(done).label(tr("Exporting graph view")).show(ui);
            }
            Text::new(readout.clone()).shade(Shade::Faint).show(ui);
        })
        .show(ui, |ui, _| {
            if busy {
                Spinner::new().show(ui);
            }
            message.show(ui);
        });
}

/// Show the available CPU capacity and the route of the selected node's displayed result.
pub(crate) fn readout(app: &MaterialCraftApp) -> String {
    let cache = match app.session.cache.try_lock() {
        Ok(cache) => format!("{} MiB", cache.bytes() >> 20),
        Err(std::sync::TryLockError::WouldBlock) => tr("Updating").to_owned(),
        Err(std::sync::TryLockError::Poisoned(_)) => tr("Unavailable").to_owned(),
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let route = if let [id] = app.session.selection.as_slice() {
        let result = crate::view2d::displayed_node(app, *id);
        let backend = match result {
            Some(node) if node.error.is_some() => tr("Error"),
            Some(node) => match node.backend() {
                "gpu" => tr("GPU"),
                "cache" => tr("Cache"),
                _ => tr("CPU"),
            },
            None => tr("Awaiting result"),
        };
        format!("  |  {}: {backend}", tr("Selected node"))
    } else {
        String::new()
    };
    let graph_gpu = if app.cooker.busy() || app.session.dirty || app.session.cooked.nodes.is_empty() {
        String::new()
    } else {
        let gpu: usize = app.session.cooked.gpu_work.operations.values().sum();
        format!(" · {}", crate::i18n::trf("{count} GPU operations", &[("count", &gpu)]))
    };
    format!(
        "{}: {threads}  |  {}: {:.0} ms{graph_gpu}{route}  |  {}: {cache}  |  {} {}",
        tr("Available CPU threads"),
        tr("Last compute"),
        app.session.cooked.ms,
        tr("Cache"),
        tr("Version"),
        materialcraft_engine::VERSION,
    )
}

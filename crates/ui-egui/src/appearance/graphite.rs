//! Graphite shares control styles, metrics and color roles across all palettes.

mod accent_colors;
mod palette;

use craft_theme::{ColorToken::*, Contrast, Mode, Rgba, ThemeDef};
use craft_ui::contract::{MemoProps, ThemeScope};
use craft_ui::runtime::env::{Env, EnvValue};
use craft_ui::style::StyleCx;
use std::sync::{Arc, LazyLock, OnceLock};

use crate::state::Prefs;
use crate::theme::{Accent, Brightness};

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
#[env(style)]
pub(super) struct Graphite(pub Option<(Brightness, Accent)>);

pub(crate) fn is_graphite(env: &Env) -> bool {
    let view = env.view();
    view.contrast() == Contrast::Standard && view.get::<Graphite>().0.is_some()
}

pub(crate) fn is_graphite_style(cx: &StyleCx<'_>) -> bool {
    cx.contrast() == Contrast::Standard && cx.env::<Graphite>().0.is_some()
}

pub(crate) fn brightness(env: &Env) -> Brightness {
    let view = env.view();
    match view.get::<Graphite>().0 {
        Some((level, _)) => level,
        None if view.mode() == Mode::Light => Brightness::Light,
        None => Brightness::Dark,
    }
}

pub(crate) fn custom_accent(cx: &StyleCx<'_>) -> bool {
    cx.env::<Graphite>().0.is_some_and(|(_, accent)| accent != Accent::Theme)
}

pub(crate) const DARK_INK: Rgba = Brightness::Dark.palette().window;
pub(crate) const ACTIVE_GLYPH: Rgba = Rgba::WHITE;
pub(crate) const ACCENT: Rgba = Brightness::Dark.palette().accent.fill;

/// Hover ink on neutral surfaces follows the polarity of the label and the canvas.
pub(crate) fn highlight_ink(tokens: &craft_theme::Tokens) -> Rgba {
    if tokens.color.text.normal.0[0] > tokens.color.surface.canvas.0[0] { ACTIVE_GLYPH } else { DARK_INK }
}

/// Tool glyphs use maximum contrast over the neutral toolbar and dock title.
pub(crate) fn toolbar_highlight_ink(tokens: &craft_theme::Tokens) -> Rgba {
    if highlight_ink(tokens) == DARK_INK { Rgba::BLACK } else { Rgba::WHITE }
}

/// Native text edits read the egui cursor, including on a new pop-up layer.
/// Update both the root already created for this pass and the style new layers inherit.
pub(crate) fn sync_text_cursor(ui: &mut egui::Ui) {
    let env = Env::of(ui);
    if !is_graphite(&env) {
        return;
    }
    let color = craft_ui::style::rgba_color(env.tokens.color.overlay.caret);
    if ui.visuals().text_cursor.stroke.color != color {
        ui.visuals_mut().text_cursor.stroke.color = color;
        ui.ctx().global_style_mut(|style| style.visuals.text_cursor.stroke.color = color);
    }
}

/// Reserve dark lettering for pale swatches. HSL falls just below this boundary
/// and Directional Blur just above it. Keep the same hue in the header and its tool.
pub(crate) fn node_fill(tone: Rgba) -> Rgba {
    const PALE_LUMINANCE: f64 = 0.5;
    let luminance = craft_theme::relative_luminance(tone);

    // Solve the contrast ratio for the brightest background under white text.
    let limit = 1.05 / craft_theme::text_contrast_min(Contrast::Standard) - 0.05;
    if luminance >= PALE_LUMINANCE || luminance <= limit {
        return tone;
    }

    // Scale linear channels together and round down so quantization keeps the contrast.
    let scale = limit / luminance;
    let [r, g, b] = tone.to_linear().map(|channel| (craft_theme::color::linear_to_srgb(channel * scale) * 255.0) as u8);
    Rgba::rgb(r, g, b).with_alpha(tone.a())
}

/// Read the active palette independently of local overrides to a panel or toolbar.
pub(crate) fn palette(env: &Env) -> palette::Palette {
    let (level, accent) = env.view().get::<Graphite>().0.unwrap_or_default();
    level.palette_for(accent)
}

pub(crate) fn style_palette(cx: &StyleCx<'_>) -> palette::Palette {
    let (level, accent) = cx.env::<Graphite>().0.unwrap_or_default();
    level.palette_for(accent)
}

/// Keep density, text scaling and the suite themes independent of the compact preset sizes.
pub(crate) fn sizes() -> &'static Arc<craft_theme::AppSizes> {
    use craft_theme::SizeValue::Number;
    static SIZES: LazyLock<Arc<craft_theme::AppSizes>> = LazyLock::new(|| {
        let mut sizes = craft_theme::AppSizes::clone(super::app_sizes());
        sizes.compact.extend([
            ("typography.page_title.size".into(), Number(14.0)),
            ("typography.page_title.line_height".into(), Number(20.0)),
            ("typography.heading.size".into(), Number(14.0)),
            ("typography.heading.line_height".into(), Number(20.0)),
            ("size.button".into(), Number(28.0)),
            ("size.dialog.button".into(), Number(111.0)),
            ("size.dialog.button_height".into(), Number(26.0)),
            ("space.pad.dialog".into(), Number(12.0)),
            ("space.pad.message_x".into(), Number(12.0)),
            ("space.pad.message_y".into(), Number(12.0)),
        ]);
        Arc::new(sizes)
    });
    &SIZES
}

/// Always start from the same suite definition, even for IDs that used to select another style.
fn build(level: Brightness, accent: Accent) -> Arc<ThemeDef> {
    let defaults = super::app_defaults();
    let (mut theme, _) =
        craft_theme::theme_for(&defaults.theme, level.mode(), &defaults, &mut |id| craft_theme::builtins().iter().find(|t| &t.id == id).cloned());
    theme.id = super::theme(level.id());
    let pins = theme.pins.get_mut(level.mode());
    let palette::Palette { window, canvas, panel, raised, pressed, muted, text, accent, .. } = level.palette_for(accent);
    let fill = accent.fill;
    let on_accent = level.on_accent();
    // A white track and a pale outline disappear on the Light panel. Keep the same
    // neutral edge on raised rows, the slider groove and unchecked boxes.
    let (control_edge, track) = if level.mode() == Mode::Light {
        let edge = craft_theme::identifiable_outline(raised, window, &[panel, raised], false);
        (edge, edge)
    } else {
        (raised, window)
    };
    if level.mode() == Mode::Light {
        // A single ink must also read on the darkest neutral row while it is pressed
        for (role, ink) in [
            (StatusGoodText, Rgba::rgb(0x19, 0x5a, 0x40)),
            (StatusWarnText, Rgba::rgb(0x73, 0x48, 0x0e)),
            (StatusBadText, Rgba::rgb(0x94, 0x2c, 0x38)),
            (StatusInfoText, Rgba::rgb(0x23, 0x4d, 0x80)),
        ] {
            pins.colors.insert(role, craft_theme::ensure_contrast(ink, pressed, craft_theme::text_contrast_min(Contrast::Standard)));
        }
    }
    pins.colors.extend([
        (SurfaceBackground, window),
        (SurfaceChrome, window),
        (SurfaceTitle, level.title_surface()),
        (SurfacePanel, panel),
        (SurfaceCanvas, canvas),
        (SurfaceRaised, raised),
        (SurfaceControl, raised),
        (SurfaceSunken, window),
        (SurfaceInverse, text),
        // Use the same black and opacity as the standard compact knob shadow
        (SurfaceShadow, Rgba([0, 0, 0, 90])),
        (SurfacePrimaryDisabled, raised),
        // Full-width chrome replaces the inset header rule
        (LineDivider, Rgba::TRANSPARENT),
        (LineBorder, raised),
        (LineControlEdge, control_edge),
        // The accent slider uses the button edge for its unfilled rail
        (LineButtonEdge, track),
        (LineKnobEdge, window),
        (LineFrame, window),
        (LineGrip, muted),
        (LineMark, muted),
        (TextNormal, text),
        (OverlayCaret, text),
        (TextMuted, muted),
        (TextFaint, muted),
        (TextDisabled, muted),
        (TextOnSelected, on_accent),
        (TextOnPicture, on_accent),
        (TextOnPrimary, on_accent),
        (TextOnAccentFill, on_accent),
        (TextOnAccentIndicator, on_accent),
        (TextOnInverse, window),
        (TextOnStatus, window),
        (CaptionCloseText, window),
        (StateHover, raised),
        (StatePressed, pressed),
        (AccentIndicator, fill),
        (AccentFill, fill),
        (AccentFillHover, accent.hover),
        (AccentOnSoft, on_accent),
        (AccentText, text),
    ]);

    // Keep every control on one accent, even in scopes with a separate selection indicator
    pins.refs.extend([
        (LineFocus, AccentFill),
        (SurfaceKnob, AccentFill),
        (AccentSoft, AccentFill),
        (StateSelected, AccentFill),
        (StateSelectedHover, AccentFill),
        (StateMatch, StateHover),
        (StateMatchCurrent, StateSelected),
        (AccentIndicatorHover, TextNormal),
        (AccentIndicatorPressed, AccentIndicator),
        (AccentFillPressed, AccentFill),
        (SurfacePrimaryHover, AccentFillHover),
        (SurfacePrimaryPressed, AccentFillPressed),
        (CaptionCloseHover, StatusBadText),
    ]);

    // One ink per status, on the panel or as a solid button with inverse lettering
    for [ink, soft, border, solid, hover, pressed] in [
        [StatusGoodText, StatusGoodSoft, StatusGoodBorder, StatusGoodSolid, StatusGoodSolidHover, StatusGoodSolidPressed],
        [StatusWarnText, StatusWarnSoft, StatusWarnBorder, StatusWarnSolid, StatusWarnSolidHover, StatusWarnSolidPressed],
        [StatusBadText, StatusBadSoft, StatusBadBorder, StatusBadSolid, StatusBadSolidHover, StatusBadSolidPressed],
        [StatusInfoText, StatusInfoSoft, StatusInfoBorder, StatusInfoSolid, StatusInfoSolidHover, StatusInfoSolidPressed],
    ] {
        pins.refs.extend([(soft, SurfacePanel), (border, ink), (solid, ink), (hover, TextNormal), (pressed, TextFaint)]);
    }
    Arc::new(theme)
}

pub(crate) const fn accent_fill(level: Brightness, accent: Accent) -> Rgba {
    level.palette_for(accent).accent.fill
}

/// Keep one stable identity per palette and hue for the framework's theme cache.
pub(crate) fn root(level: Brightness, accent: Accent) -> &'static Arc<ThemeDef> {
    type Accents = [OnceLock<Arc<ThemeDef>>; Accent::ALL.len()];
    static THEMES: [Accents; Brightness::ALL.len()] = [const { [const { OnceLock::new() }; Accent::ALL.len()] }; Brightness::ALL.len()];
    THEMES[level as usize][accent as usize].get_or_init(|| build(level, accent))
}

/// Menus leave the graph and inspector scopes but keep their palette and accent.
pub(crate) fn menu_theme(env: &Env) -> Option<&'static Arc<ThemeDef>> {
    if !is_graphite(env) {
        return None;
    }
    let (level, accent) = env.view().get::<Graphite>().0?;
    Some(root(level, accent))
}

/// Limit the selected wire and node card paints to the canvas, away from controls and menus.
pub(crate) fn graph_theme(ui: &egui::Ui, prefs: &Prefs) -> ThemeScope {
    let env = Env::of(ui);
    if !is_graphite(&env) {
        return ThemeScope::new();
    }

    let mode = env.view().mode();
    let ink = env.tokens.color.text.normal;
    let key = egui::Id::unique(("graphite-canvas", env.tokens.key()));
    ui.data_mut(|data| {
        if let Some(scope) = data.get_temp::<ThemeScope>(key) {
            return Some(scope);
        }

        // Accents are tuned for field wells. A wire must also stand out on the canvas.
        let colors = &env.tokens.color;
        let wire = craft_theme::ensure_contrast(colors.accent.fill, colors.surface.canvas, craft_theme::non_text_contrast_min(env.view().contrast()));
        let mut theme = super::app_theme(&super::selection(prefs).0, mode, prefs.accent)?;
        theme.pins.get_mut(mode).colors.extend([(LineMark, wire), (AccentIndicator, ink), (LineBorder, Rgba::TRANSPARENT), (TextMuted, ink)]);
        let scope = ThemeScope::new().theme(Arc::new(theme));
        data.insert_temp(key, scope.clone());
        Some(scope)
    })
    .unwrap_or_default()
}

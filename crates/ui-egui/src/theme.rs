//! Design tokens and egui styling: the Craft look shared with the sibling apps (cool slate greys in
//! three brightness levels, flat faces with soft corners, panels as rounded cards and one accent
//! colour). Our own palette and widgets; no third-party assets.

use egui::{Color32, CornerRadius};

/// The brightness names used by legacy preferences and the control channel.
/// Keep the fallback last so unknown values load with the app's Dark appearance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::contract::MemoProps, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Brightness {
    MediumDark,
    #[serde(alias = "mediumLight")]
    Light,
    #[default]
    #[serde(other)]
    Dark,
}

impl Brightness {
    pub(crate) const ALL: [Self; 3] = [Self::Dark, Self::MediumDark, Self::Light];
}

/// Preferences › General › Accent color. The theme supplies the accent unless the user selects a colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::contract::MemoProps, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Accent {
    Graphite,
    Cyan,
    Copper,
    Coral,
    Blue,
    Violet,
    Green,
    Amber,
    Pink,
    /// An unknown value (a newer settings file) loads as this (serde wants it last).
    #[default]
    #[serde(other)]
    Theme,
}

impl Accent {
    /// The choices in the order the Preferences list shows them.
    pub const ALL: [Accent; 10] = [
        Accent::Theme,
        Accent::Graphite,
        Accent::Cyan,
        Accent::Copper,
        Accent::Coral,
        Accent::Blue,
        Accent::Violet,
        Accent::Green,
        Accent::Amber,
        Accent::Pink,
    ];

    /// The English label (translated where it is shown).
    pub fn label(self) -> &'static str {
        match self {
            Accent::Theme => "Theme default",
            Accent::Graphite => "Graphite blue",
            Accent::Cyan => "Cyan",
            Accent::Copper => "Copper",
            Accent::Coral => "Coral",
            Accent::Blue => "Blue",
            Accent::Violet => "Violet",
            Accent::Green => "Green",
            Accent::Amber => "Amber",
            Accent::Pink => "Pink",
        }
    }

    /// Leave the theme's own pins intact for the default choice. Explicit colours still
    /// reseed both modes, including Cyan in settings saved by earlier versions.
    pub(crate) fn seeds(self) -> Option<craft_theme::AccentSeeds> {
        if self == Self::Theme {
            return None;
        }
        Some(craft_theme::AccentSeeds { light: self.fallback(false), dark: self.fallback(true) })
    }

    /// Only themes outside the four built-in palettes need fallback accent seeds.
    pub(crate) fn fallback(self, dark: bool) -> craft_theme::Rgba {
        let (light, night) = match self {
            Self::Graphite => return crate::appearance::graphite::ACCENT,
            Self::Cyan | Self::Theme => (0x0e7489, 0x4cc6de),
            Self::Copper => (0xae5419, 0xe58a4e),
            Self::Coral => (0xd9472f, 0xf06a52),
            Self::Blue => (0x2563eb, 0x5b96ff),
            Self::Violet => (0x7146dc, 0xa98bff),
            Self::Green => (0x16955a, 0x3fcf8e),
            Self::Amber => (0xb06d06, 0xf5b544),
            Self::Pink => (0xcc3672, 0xf36aa3),
        };
        rgb(if dark { night } else { light })
    }
}

pub(crate) const fn rgb(hex: u32) -> craft_theme::Rgba {
    craft_theme::Rgba::rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Colors and metrics used across the UI, fetched each frame with [`Tokens::get`]. Never
/// hard-code a colour elsewhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tokens {
    /// Preset used when applying an accent outside the running workspace.
    pub brightness: Brightness,
    /// Light lettering on dark faces.
    pub dark: bool,
    /// The window's frame: menu bar, status bar and the margins around the cards.
    pub chrome: Color32,
    /// Card faces: dock panels, tool bar, tool shelf, rail.
    pub panel: Color32,
    /// Insets on a card: list rows, output templates.
    pub row: Color32,
    pub row_hover: Color32,
    /// Selected row background.
    pub row_selected: Color32,
    /// Hairlines inside cards.
    pub separator: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_strong: Color32,
    /// What is on, chosen or focused.
    pub accent: Color32,
    /// Buttons filled with the accent (white lettering).
    pub accent_strong: Color32,
    /// Selection and drop target fills.
    pub accent_dim: Color32,
    /// Text fields.
    pub field: Color32,
    pub field_border: Color32,
    /// Flat button faces.
    pub button: Color32,
    /// Slider rails and outlines that must show on a card.
    pub button_border: Color32,
    /// The well behind an active tool or a toggled button.
    pub tool_active: Color32,
    pub danger: Color32,
    /// Warnings and the mask-view marker.
    pub warning: Color32,
    /// Background shared by the canvas and both previews.
    pub viewport: Color32,
    /// Lettering drawn over the views.
    pub viewport_text: Color32,
    /// The accent drawn over the views.
    pub viewport_accent: Color32,
    pub radius: u8,
}

impl Default for Tokens {
    fn default() -> Self {
        Self::for_brightness(Brightness::default())
    }
}

impl Tokens {
    /// Adapt the resolved theme for hand-painted controls and graph markers.
    fn resolved(tokens: &craft_theme::Tokens, brightness: Brightness) -> Self {
        use craft_ui::style::rgba_color as ink;
        let c = &tokens.color;
        Self {
            brightness,
            dark: brightness.mode() == craft_theme::Mode::Dark,
            chrome: ink(c.surface.chrome),
            panel: ink(c.surface.panel),
            row: ink(c.surface.panel),
            row_hover: ink(c.state.hover),
            row_selected: ink(c.state.selected),
            separator: ink(c.line.divider),
            text: ink(c.text.normal),
            text_dim: ink(c.text.muted),
            text_strong: ink(c.text.normal),
            accent: ink(c.accent.indicator),
            accent_strong: ink(c.accent.fill),
            accent_dim: ink(c.accent.soft),
            field: ink(c.surface.sunken),
            field_border: ink(c.line.control_edge),
            button: ink(c.surface.control),
            button_border: ink(c.line.button_edge),
            tool_active: ink(c.state.selected),
            danger: ink(c.status.bad.text),
            warning: ink(c.status.warn.text),
            viewport: ink(c.surface.canvas),
            viewport_text: ink(c.text.normal),
            viewport_accent: ink(c.accent.indicator),
            radius: tokens.shape.radius.control.round() as u8,
        }
    }

    /// Headless views and the running app draw from the same definitions.
    pub fn for_brightness(level: Brightness) -> Self {
        use crate::appearance::graphite;
        use craft_theme::{Appearance, Contrast, Size};
        use std::sync::OnceLock;
        static TOKENS: [OnceLock<Tokens>; Brightness::ALL.len()] = [const { OnceLock::new() }; Brightness::ALL.len()];
        *TOKENS[level as usize].get_or_init(|| {
            let mode = level.mode();
            let theme = graphite::root(level, Accent::Theme);
            let appearance = Appearance { mode, contrast: Contrast::Standard, size: Size::Compact, text_size: Default::default(), reduced_motion: false };
            Self::resolved(&craft_theme::resolve_sized(theme, appearance, None, graphite::sizes()).tokens, level)
        })
    }

    /// Apply an explicit accent to the same controls as the running app.
    pub fn with_accent(self, accent: Accent) -> Self {
        if accent == Accent::Theme {
            return self;
        }
        let fill = craft_ui::style::rgba_color(crate::appearance::graphite::accent_fill(self.brightness, accent));
        Self { accent: fill, accent_strong: fill, accent_dim: fill, row_selected: fill, tool_active: fill, viewport_accent: fill, ..self }
    }

    /// Follow the running app's accent, including a change applied in Preferences.
    pub fn get(ctx: &egui::Context) -> Tokens {
        if let Some(tokens) = ctx.data(|d| d.get_temp::<Tokens>(egui::Id::NULL)) {
            return tokens;
        }
        let env = craft_ui::runtime::env::Env::of_root(ctx);
        Self::resolved(env.tokens.tokens(), crate::appearance::graphite::brightness(&env))
    }

    pub fn cr(&self) -> CornerRadius {
        CornerRadius::same(self.radius)
    }
}

/// The corner radius of [`card`]s.
pub const CARD_RADIUS: u8 = 8;

/// The tool bar, the tool shelf, the rail and side panels are cards: `body` drawn `padding` inside
/// the panel colour with soft corners, `margin` of the window's frame colour around it.
pub fn card<R>(ui: &mut egui::Ui, t: &Tokens, margin: egui::Margin, padding: egui::Margin, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::NONE
        .fill(t.chrome)
        .inner_margin(margin)
        .show(ui, |ui| {
            egui::Frame::NONE
                .fill(t.panel)
                .corner_radius(CARD_RADIUS)
                .inner_margin(padding)
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    body(ui)
                })
                .inner
        })
        .inner
}

/// The app's fonts: egui's defaults (craft-ui's deflated copies in the browser build) and the Phosphor icon font.
pub fn font_definitions() -> egui::FontDefinitions {
    #[cfg(not(target_arch = "wasm32"))]
    let mut fonts = egui::FontDefinitions::default();
    // The web build takes egui's faces from craft-ui's deflated copies (the wasm is under a download budget), with
    // Ubuntu-Light first in the proportional family as egui's defaults and the desktop build have it.
    #[cfg(target_arch = "wasm32")]
    let mut fonts = {
        let mut fonts = craft_ui::fonts::deflated_default_definitions();
        if let Some(proportional) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            proportional.retain(|name| name != "Ubuntu-Light");
            proportional.insert(0, "Ubuntu-Light".to_owned());
        }
        fonts
    };
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    fonts
}

/// The Phosphor icon faces the app's glyph labels draw from, by font name.
pub fn icon_faces() -> std::collections::BTreeMap<String, std::sync::Arc<egui::FontData>> {
    let mut fonts = egui::FontDefinitions { font_data: Default::default(), families: Default::default() };
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    fonts.font_data
}

/// Install the fonts.
pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(font_definitions());
}

/// Uppercase panel caption (the strong text colour).
pub fn caption(text: &str) -> egui::RichText {
    egui::RichText::new(text.to_uppercase()).size(10.5).strong()
}

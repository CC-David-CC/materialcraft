//! Only paint changes with brightness. Surfaces run from the field well to the pressed control.

use craft_theme::Rgba;

use super::accent_colors::AccentColors;
use crate::theme::{Accent, Brightness, rgb};

pub(crate) struct Palette {
    pub window: Rgba,
    pub canvas: Rgba,
    pub panel: Rgba,
    pub raised: Rgba,
    pub pressed: Rgba,
    pub muted: Rgba,
    pub text: Rgba,
    pub toolbar_glyph: Rgba,
    pub toolbar_disabled: Rgba,
    pub asset_hover: Rgba,
    pub accent: AccentColors,
}

impl Brightness {
    pub(crate) const fn palette(self) -> Palette {
        self.palette_for(Accent::Theme)
    }

    pub(crate) const fn palette_for(self, choice: Accent) -> Palette {
        const DARK_RAISED: Rgba = rgb(0x33353c);
        const DARK_MUTED: Rgba = rgb(0xa8a8ac);
        const MEDIUM_DARK_RAISED: Rgba = rgb(0x434750);
        const MEDIUM_DARK_MUTED: Rgba = rgb(0xb7bbc4);
        const LIGHT_RAISED: Rgba = rgb(0xd2d7df);
        const LIGHT_MUTED: Rgba = rgb(0x525967);

        match self {
            Self::Dark => Palette {
                window: rgb(0x111215),
                canvas: rgb(0x1b1c20),
                panel: rgb(0x222328),
                raised: DARK_RAISED,
                pressed: rgb(0x494b53),
                muted: DARK_MUTED,
                text: rgb(0xe8e8eb),
                toolbar_glyph: DARK_MUTED,
                toolbar_disabled: rgb(0x6f7178),
                asset_hover: DARK_RAISED,
                accent: AccentColors::dark(choice, DARK_MUTED, DARK_RAISED),
            },
            Self::MediumDark => Palette {
                window: rgb(0x1f2127),
                canvas: rgb(0x2b2e35),
                panel: rgb(0x33363e),
                raised: MEDIUM_DARK_RAISED,
                pressed: rgb(0x565b67),
                muted: MEDIUM_DARK_MUTED,
                text: Rgba::WHITE,
                toolbar_glyph: MEDIUM_DARK_MUTED,
                toolbar_disabled: rgb(0x80848e),
                asset_hover: MEDIUM_DARK_RAISED,
                accent: AccentColors::medium_dark(choice, MEDIUM_DARK_MUTED, MEDIUM_DARK_RAISED),
            },
            Self::Light => Palette {
                window: Rgba::WHITE,
                canvas: rgb(0xc9ced4),
                panel: rgb(0xe6e9ee),
                raised: LIGHT_RAISED,
                pressed: rgb(0xb6bfcd),
                muted: LIGHT_MUTED,
                text: rgb(0x22262e),
                toolbar_glyph: LIGHT_MUTED,
                toolbar_disabled: rgb(0x7c8491),
                asset_hover: LIGHT_RAISED,
                accent: AccentColors::light(choice),
            },
        }
    }

    /// Light titles share the window surface. Dark titles share the canvas.
    pub(super) const fn title_surface(self) -> Rgba {
        match self {
            Self::Light => self.palette().window,
            Self::Dark | Self::MediumDark => self.palette().canvas,
        }
    }

    /// All selected rows and buttons use a deep accent, including on pale panels.
    pub(super) fn on_accent(self) -> Rgba {
        match self.mode() {
            craft_theme::Mode::Dark => self.palette().text,
            craft_theme::Mode::Light => Self::Light.palette().window,
        }
    }
}

//! Theme colours for material node types and the graph toolbar.

use craft_theme::{Rgba, Tokens};
use craft_ui::style::{StyleCx, TokenGroup};

// Definitions on the same line share a default swatch and keep their individual theme tokens.
macro_rules! node_palette {
    ($($($field:ident)|+: ($r:literal, $g:literal, $b:literal) => $graphite:literal),+ $(,)?) => {
        #[derive(Clone, Debug, TokenGroup)]
        #[group(path = "materialcraft.graph_toolbar")]
        pub(crate) struct MaterialColors {
            ink_light: Rgba,
            pub(super) unknown: Rgba,
            ink_dark: Rgba,
            pub(super) title_dark: Rgba,
            pub(super) link: Rgba,
            $($($field: Rgba,)+)+
        }

        impl MaterialColors {
            fn derive(_: &Tokens) -> Self {
                Self {
                    ink_light: Rgba::WHITE,
                    unknown: Rgba::rgb(83, 86, 94),
                    ink_dark: Rgba::rgb(0x33, 0x33, 0x33),
                    title_dark: Rgba::rgb(0x33, 0x33, 0x33),
                    link: Rgba::rgb(0xff, 0xc1, 0x2e),
                    $($($field: Rgba::rgb($r, $g, $b),)+)+
                }
            }

            pub(super) fn of(cx: &StyleCx<'_>) -> Self {
                if !crate::appearance::is_graphite_style(cx) {
                    return cx.token_group();
                }

                let mut palette = Self {
                    ink_light: crate::appearance::graphite::ACTIVE_GLYPH,
                    ink_dark: crate::appearance::graphite::DARK_INK,
                    title_dark: crate::appearance::graphite::DARK_INK,
                    $($($field: rgb($graphite),)+)+
                    ..Self::derive(cx.tokens)
                };
                if cx.mode() == craft_theme::Mode::Light {
                    // Give the input and output bands a distinct violet against the light canvas.
                    let violet = rgb(0x7847ad);
                    palette.input_color = violet;
                    palette.input_grayscale = violet;
                    palette.input_value = violet;
                    palette.output = violet;
                }
                if cx.tokens.groups().entries().next().is_some() {
                    craft_theme::TokenGroup::overlay(&mut palette, cx.tokens.groups());
                }
                palette
            }

            pub(super) fn tone(&self, def: &str) -> Rgba {
                match def {
                    $($(stringify!($field) => self.$field,)+)+
                    _ => self.unknown,
                }
            }
        }
    };
}

const fn rgb(value: u32) -> Rgba {
    Rgba::rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

// Material swatches in toolbar order, with the corresponding Graphite colours
node_palette! {
    pixel_processor | value_processor: (70, 70, 70) => 0x606062,
    fx_map: (136, 136, 136) => 0x9a9a9b,
    channels_shuffle | grayscale_conversion | blend: (248, 248, 247) => 0xf7f7f7,
    curve: (185, 227, 60) => 0xbce34a,
    levels: (196, 224, 118) => 0xc4e07e,
    hsl: (100, 207, 79) => 0x66cf59,
    gradient_map: (44, 179, 110) => 0x49bd83,
    gradient_dynamic: (38, 119, 78) => 0x41a578,
    warp: (32, 179, 156) => 0x2ab29e,
    directional_warp: (55, 186, 204) => 0x45baca,
    transformation: (160, 208, 237) => 0x416b98,
    normal: (132, 155, 231) => 0x416b98,
    bitmap | text | svg: (232, 152, 193) => 0xe69bc1,
    uniform: (226, 103, 151) => 0xdf729b,
    emboss: (237, 133, 116) => 0xeb877f,
    blur: (240, 151, 65) => 0xeb9d46,
    directional_blur: (249, 182, 116) => 0xf8b87d,
    sharpen: (248, 218, 82) => 0xf9da5c,
    distance: (253, 231, 111) => 0xfde674,
    input_color | input_grayscale | input_value | output: (184, 152, 217) => 0xb69dd4,
    dot: (85, 110, 112) => 0x556e70,
    graph_instance: (147, 71, 95) => 0xf481a0,
}

impl MaterialColors {
    pub(super) fn glyph_ink(&self, tone: Rgba, contrast: craft_theme::Contrast) -> Rgba {
        let ink =
            if craft_theme::contrast_ratio(self.ink_light, tone) > craft_theme::contrast_ratio(self.ink_dark, tone) { self.ink_light } else { self.ink_dark };
        craft_theme::ensure_contrast(ink, tone, craft_theme::non_text_contrast_min(contrast))
    }

    /// Prefer white for both a node title and its glyph until the fill gets too bright for text.
    pub(super) fn swatch_ink(&self, tone: Rgba, minimum: f64) -> Rgba {
        if craft_theme::contrast_ratio(self.ink_light, tone) >= minimum { self.ink_light } else { craft_theme::ensure_contrast(self.ink_dark, tone, minimum) }
    }
}

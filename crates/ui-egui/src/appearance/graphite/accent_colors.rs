//! Explicit Graphite swatches. The default and Graphite blue share one entry in each theme.

use crate::theme::{Accent, rgb};
use craft_theme::Rgba;

pub(crate) struct AccentColors {
    pub fill: Rgba,
    pub hover: Rgba,
    pub dock_glyph: Rgba,
    pub dock_disabled: Rgba,
    pub pinned: Rgba,
    pub pinned_hover: Rgba,
    pub tab_hover: Rgba,
    pub tree_selection: Rgba,
}

impl AccentColors {
    // Neutral title bars keep the same glyphs for every accent
    const fn neutral([fill, hover]: [u32; 2], glyph: u32, muted: Rgba, raised: Rgba) -> Self {
        Self {
            fill: rgb(fill),
            hover: rgb(hover),
            dock_glyph: rgb(glyph),
            dock_disabled: muted,
            pinned: rgb(fill),
            pinned_hover: rgb(hover),
            tab_hover: raised,
            tree_selection: rgb(fill),
        }
    }

    pub(super) const fn dark(choice: Accent, muted: Rgba, raised: Rgba) -> Self {
        let colors = match choice {
            Accent::Theme | Accent::Graphite => [0x416b98, 0x375a80],
            Accent::Cyan => [0x31717f, 0x295f6b],
            Accent::Copper => [0x885d42, 0x724e37],
            Accent::Coral => [0x8b594f, 0x754b42],
            Accent::Blue => [0x526890, 0x455779],
            Accent::Violet => [0x6a618c, 0x595176],
            Accent::Green => [0x427259, 0x37604b],
            Accent::Amber => [0x7e6339, 0x6a5330],
            Accent::Pink => [0x885769, 0x724958],
        };
        Self::neutral(colors, 0x7e7e82, muted, raised)
    }

    pub(super) const fn medium_dark(choice: Accent, muted: Rgba, raised: Rgba) -> Self {
        let colors = match choice {
            Accent::Theme | Accent::Graphite => [0x46719e, 0x3b5f85],
            Accent::Cyan => [0x387886, 0x2f6571],
            Accent::Copper => [0x8e6348, 0x77533c],
            Accent::Coral => [0x915f55, 0x7a5047],
            Accent::Blue => [0x576e96, 0x495c7e],
            Accent::Violet => [0x706692, 0x5e567b],
            Accent::Green => [0x497a60, 0x3d6651],
            Accent::Amber => [0x84693e, 0x6f5834],
            Accent::Pink => [0x8e5d6f, 0x774e5d],
        };
        Self::neutral(colors, 0x8d9199, muted, raised)
    }

    // On accent title bars, pins and tree rows have their own selected colors
    const fn colored([fill, hover, dock_glyph, dock_disabled, pinned, pinned_hover, tab_hover, tree_selection]: [u32; 8]) -> Self {
        Self {
            fill: rgb(fill),
            hover: rgb(hover),
            dock_glyph: rgb(dock_glyph),
            dock_disabled: rgb(dock_disabled),
            pinned: rgb(pinned),
            pinned_hover: rgb(pinned_hover),
            tab_hover: rgb(tab_hover),
            tree_selection: rgb(tree_selection),
        }
    }

    pub(super) const fn light(choice: Accent) -> Self {
        let colors = match choice {
            Accent::Theme | Accent::Graphite => [0x345f8d, 0x2c5076, 0x9bb1c8, 0x7b97b5, 0x213c59, 0x1c324b, 0x305882, 0xb1c0d1],
            Accent::Cyan => [0x206774, 0x1b5761, 0x94b7be, 0x6e9ca5, 0x144149, 0x11373d, 0x1e5f6b, 0xabc2c9],
            Accent::Copper => [0x7c5135, 0x68442d, 0xbea89a, 0xaa8e7c, 0x4e3322, 0x422b1d, 0x724b31, 0xc6bbb7],
            Accent::Coral => [0x804d43, 0x6c4138, 0xc0a6a1, 0xac8b85, 0x51312a, 0x442923, 0x76473e, 0xc7babb],
            Accent::Blue => [0x465d85, 0x3b4e70, 0xa4afc3, 0x8796b0, 0x2c3b54, 0x253247, 0x41567b, 0xb6bfcf],
            Accent::Violet => [0x5e5581, 0x4f476c, 0xafaac0, 0x9691ad, 0x3b3551, 0x322d44, 0x574e77, 0xbdbdcd],
            Accent::Green => [0x35694e, 0x2d5842, 0x9db8aa, 0x7c9e8c, 0x224232, 0x1d372a, 0x316148, 0xb1c3be],
            Accent::Amber => [0x73572b, 0x614924, 0xbaac95, 0xa49275, 0x49371b, 0x3d2e17, 0x6a5028, 0xc4bdb4],
            Accent::Pink => [0x7d4b5d, 0x693f4e, 0xbea5ae, 0xab8a96, 0x4f2f3b, 0x422732, 0x734556, 0xc7bac3],
        };
        Self::colored(colors)
    }
}

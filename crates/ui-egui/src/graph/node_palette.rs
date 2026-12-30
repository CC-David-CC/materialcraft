//! Material, Function and FX-Map node colours for the active UI theme.

use super::{material_colors::MaterialColors, node_colors::NodeColors, node_type::NodeType};
use craft_theme::Rgba;
use craft_ui::{runtime::env::Env, style::StyleCx};

/// Resolves each editor's type from the same token groups used on its canvas.
pub(crate) struct NodePalette {
    pub(super) material: MaterialColors,
    graph: NodeColors,
    graphite: bool,
}

impl NodePalette {
    pub(crate) fn of(ui: &egui::Ui) -> Self {
        Self::from_style(&StyleCx::of_env(ui.ctx(), &Env::of(ui)))
    }

    pub(crate) fn from_style(cx: &StyleCx<'_>) -> Self {
        Self { material: MaterialColors::of(cx), graph: cx.token_group::<NodeColors>(), graphite: crate::appearance::is_graphite_style(cx) }
    }

    pub(crate) fn tone(&self, node: NodeType<'_>) -> Rgba {
        let tone = match node {
            NodeType::Function("passthrough") => self.material.tone("dot"),
            NodeType::Material(def) => self.material.tone(def),
            NodeType::Function("instance") => self.graph.function_instance(),
            NodeType::Function(op) => self.graph.function_category(materialcraft_engine::nodes::function::definition(op).map_or("", |def| def.category)),
            NodeType::Pattern(kind) => self.graph.fx_kind(kind),
        };
        if self.graphite { crate::appearance::graphite::node_fill(tone) } else { tone }
    }

    /// A colored tile, menu badge and node title share one foreground at every Graphite brightness.
    /// Resolve against the final band, including theme overrides and missing operations.
    pub(crate) fn swatch_ink(&self, tone: Rgba, cx: &StyleCx<'_>) -> Rgba {
        if self.graphite { self.material.swatch_ink(tone, craft_theme::text_contrast_min(cx.contrast())) } else { self.material.glyph_ink(tone, cx.contrast()) }
    }

    /// An operation without a preview sits on the neutral card, independent of its title band.
    pub(crate) fn card_ink(cx: &StyleCx<'_>) -> Option<craft_ui::style::StyleColor> {
        crate::appearance::is_graphite_style(cx).then(|| {
            let palette = Self::from_style(cx);
            cx.color(palette.swatch_ink(palette.graph.card_fill, cx))
        })
    }

    pub(crate) fn header_ink(&self, tone: Rgba, cx: &StyleCx<'_>) -> Rgba {
        if self.graphite { self.swatch_ink(tone, cx) } else { self.graph.header_title() }
    }

    pub(super) fn material_title_ink(&self, tone: Rgba, contrast: craft_theme::Contrast) -> Rgba {
        let preferred = self.graph.header_title();
        let minimum = craft_theme::text_contrast_min(contrast);
        if craft_theme::contrast_ratio(preferred, tone) >= minimum { preferred } else { craft_theme::ensure_contrast(self.material.title_dark, tone, minimum) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_theme::TokenGroup;
    use craft_theme::{Appearance, Contrast, Mode, Size, TextSize, builtins, contrast_ratio, resolve, text_contrast_min};
    use materialcraft_engine::core::PatternNodeKind;
    use materialcraft_engine::nodes;

    #[test]
    fn function_families_share_their_header_tone_and_material_definitions_have_readable_faces() {
        for mode in [Mode::Light, Mode::Dark] {
            let appearance = Appearance { mode, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
            let tokens = resolve(&builtins()[0], appearance, None).tokens;
            let palette =
                NodePalette { material: <MaterialColors as TokenGroup>::derive(&tokens), graph: <NodeColors as TokenGroup>::derive(&tokens), graphite: false };

            let tone = |id| palette.tone(NodeType::Function(id));
            assert_eq!(tone("const_float1"), tone("const_int4"));
            assert_eq!(tone("add"), tone("mul"));
            assert_eq!(tone("and"), tone("eq"));
            assert_ne!(tone("add"), tone("const_float1"));
            assert_eq!(tone("passthrough"), palette.tone(NodeType::Material("dot")));
            for op in nodes::function::FUNCTIONS {
                if op.id != "passthrough" {
                    assert_eq!(tone(op.id), palette.graph.function_category(op.category));
                }
            }

            for kind in PatternNodeKind::ALL {
                assert_eq!(palette.tone(NodeType::Pattern(kind)), palette.graph.fx_kind(kind));
            }

            let material = |id| palette.tone(NodeType::Material(id));
            for family in [
                &["pixel_processor", "value_processor"][..],
                &["channels_shuffle", "grayscale_conversion", "blend"],
                &["bitmap", "text", "svg"],
                &["input_color", "input_grayscale", "input_value", "output"],
            ] {
                assert!(family.iter().all(|id| material(id) == material(family[0])), "{family:?}");
            }
            let fx_lightness = material("fx_map").to_oklch().l;
            assert!(material("pixel_processor").to_oklch().l < fx_lightness && fx_lightness < material("blend").to_oklch().l);

            let nodes = nodes::catalog().iter().map(|def| NodeType::Material(def.id));
            for node in nodes {
                let tone = palette.tone(node);
                assert_ne!(tone, palette.material.unknown);
                let title = palette.material_title_ink(tone, appearance.contrast);
                assert!(contrast_ratio(tone, title) >= text_contrast_min(appearance.contrast), "header contrast for {tone:?} in {mode:?}");
            }
        }
    }
    #[test]
    fn a_function_header_override_reaches_every_operation_in_its_family() {
        let appearance =
            Appearance { mode: Mode::Light, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
        let tokens = resolve(&builtins()[0], appearance, None).tokens;
        let mut palette =
            NodePalette { material: <MaterialColors as TokenGroup>::derive(&tokens), graph: <NodeColors as TokenGroup>::derive(&tokens), graphite: false };
        let edited = Rgba::rgb(85, 70, 124);
        let mut values = craft_theme::GroupValues::new();
        values.set_color(NodeColors::PATH, "function_operator", edited);
        let routing_dot = Rgba::rgb(96, 98, 101);
        values.set_color(MaterialColors::PATH, "dot", routing_dot);
        palette.graph.overlay(&values);
        palette.material.overlay(&values);

        for op in ["add", "mul", "dot"] {
            assert_eq!(palette.tone(NodeType::Function(op)), edited);
        }

        assert_eq!(palette.tone(NodeType::Material("dot")), routing_dot);
        assert_eq!(palette.tone(NodeType::Function("passthrough")), routing_dot);
    }

    #[test]
    fn node_labels_prefer_white_until_it_loses_text_contrast() {
        let appearance =
            Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
        let tokens = resolve(&builtins()[0], appearance, None).tokens;
        let mut colors = <MaterialColors as TokenGroup>::derive(&tokens);
        let mut overrides = craft_theme::GroupValues::new();
        overrides.set_color(MaterialColors::PATH, "ink_dark", Rgba::BLACK);
        colors.overlay(&overrides);
        let minimum = text_contrast_min(appearance.contrast);

        // With this override both inks can pass on the same grey
        for level in 0..=255 {
            let tone = Rgba::rgb(level, level, level);
            let ink = colors.swatch_ink(tone, minimum);

            assert_eq!(ink == Rgba::WHITE, contrast_ratio(Rgba::WHITE, tone) >= minimum, "{tone:?}");
            assert!(contrast_ratio(ink, tone) >= minimum);
        }
    }

    #[test]
    fn quick_node_glyphs_have_control_contrast_in_both_modes() {
        let minimum = craft_theme::non_text_contrast_min(Contrast::Standard);
        for mode in [Mode::Light, Mode::Dark] {
            let appearance = Appearance { mode, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
            let tokens = resolve(&builtins()[0], appearance, None).tokens;
            let palette =
                NodePalette { material: <MaterialColors as TokenGroup>::derive(&tokens), graph: <NodeColors as TokenGroup>::derive(&tokens), graphite: false };

            let material = super::super::toolbar::ATOMIC_QUICK.iter().flat_map(|group| group.iter()).map(|(def, _)| NodeType::Material(def));
            let function = std::iter::once(NodeType::Function("passthrough"));
            for node in material.chain(function).chain(PatternNodeKind::ALL.into_iter().map(NodeType::Pattern)) {
                let tone = palette.tone(node);
                let ratio = contrast_ratio(tone, palette.material.glyph_ink(tone, appearance.contrast));
                assert!(ratio >= minimum, "{tone:?} in {mode:?}: {ratio} below {minimum}");
            }
        }
    }
}

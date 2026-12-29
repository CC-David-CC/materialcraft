//! Data colours used by the material graph.

use crate::appearance::graphite;
use craft_theme::{Rgba, Tokens};
use craft_ui::style::TokenGroup;
use materialcraft_engine::{
    core::{PatternNodeKind, ValueType},
    nodes::PortKind,
};

/// Data colours used by material, Function and FX-Map nodes.
#[derive(Clone, Debug, TokenGroup)]
#[group(path = "materialcraft.node")]
pub(crate) struct NodeColors {
    header_instance: Rgba,
    /// Every node header's title, whatever the band's colour.
    header_title: Rgba,
    port_gray: Rgba,
    port_color: Rgba,
    port_value: Rgba,
    port_any: Rgba,
    port_integer: Rgba,
    port_boolean: Rgba,
    port_text: Rgba,
    pub(super) port_rim: Rgba,
    pub(super) port_primary: Rgba,
    pub(super) dot_body: Rgba,
    pub(super) dot_hover: Rgba,
    function_float_port: Rgba,
    function_integer_port: Rgba,
    function_constant: Rgba,
    function_variables: Rgba,
    function_samplers: Rgba,
    function_vector: Rgba,
    function_operator: Rgba,
    function_logical: Rgba,
    function_fallback: Rgba,
    function_output_color: Rgba,
    function_missing_color: Rgba,
    fx_quadrant: Rgba,
    fx_switch: Rgba,
    fx_iterate: Rgba,
    fx_dot: Rgba,
    fx_symbol_color: Rgba,
    fx_port_color: Rgba,
    fx_root_color: Rgba,
    /// The graph grid's major lines, faint over the canvas; the minor lines take a share of their alpha.
    grid_line: Rgba,
    pub(super) grid_dot: Rgba,
    pub(super) major_dot: Rgba,
    pub(super) wire_selected: Rgba,
    pub(super) wire: Rgba,
    pub(super) selected_caption: Rgba,
    pub(super) card_fill: Rgba,
    pub(super) card_shadow: Rgba,
    /// The graph editors' ground: match the theme's canvas surround unless overridden.
    ground_color: Rgba,
    /// The pointer identifies the card independently of its type or selection.
    hover_outline: Rgba,
}

impl NodeColors {
    fn derive(tokens: &Tokens) -> Self {
        let highlight = graphite::highlight_ink(tokens);
        Self {
            header_instance: Rgba::rgb(0xa2, 0x3f, 0x4a),
            header_title: tokens.color.text.on_picture,
            port_gray: Rgba::rgb(217, 217, 217),
            port_color: tokens.color.accent.indicator,
            port_value: Rgba::rgb(102, 255, 102),
            port_any: Rgba::rgb(183, 189, 196),
            port_integer: Rgba::rgb(112, 160, 253),
            port_boolean: Rgba::rgb(241, 105, 130),
            port_text: Rgba::rgb(250, 196, 86),
            port_rim: tokens.color.surface.canvas,
            port_primary: Rgba::rgb(105, 105, 105),
            dot_body: Rgba::rgb(85, 85, 85),
            dot_hover: Rgba::rgb(127, 127, 127),
            function_float_port: Rgba::rgb(94, 141, 188),
            function_integer_port: Rgba::rgb(255, 206, 117),
            function_constant: Rgba::rgb(0x5c, 0x62, 0x6e),
            function_variables: Rgba::rgb(0x6d, 0x52, 0xb5),
            function_samplers: Rgba::rgb(0xa8, 0x3c, 0x34),
            function_vector: Rgba::rgb(0x3a, 0x66, 0xb0),
            function_operator: Rgba::rgb(0x3b, 0x7f, 0x4c),
            function_logical: Rgba::rgb(0xb3, 0x5a, 0x2c),
            function_fallback: Rgba::rgb(0x1e, 0x8a, 0xa0),
            function_output_color: Rgba::rgb(255, 163, 26),
            function_missing_color: Rgba::rgb(210, 35, 125),
            fx_quadrant: Rgba::rgb(230, 157, 31),
            fx_switch: Rgba::rgb(75, 153, 109),
            fx_iterate: Rgba::rgb(79, 131, 185),
            fx_dot: Rgba::rgb(180, 180, 180),
            fx_symbol_color: Rgba::rgb(35, 35, 35),
            fx_port_color: Rgba::rgb(172, 175, 255),
            fx_root_color: Rgba::rgb(255, 215, 0),
            grid_line: highlight.with_alpha(22),
            // Graphite keeps the palette's muted ink on TextFaint while the canvas promotes TextMuted to primary
            grid_dot: tokens.color.text.faint.with_alpha(87),
            major_dot: tokens.color.text.faint.with_alpha(112),
            wire_selected: tokens.color.accent.indicator,
            wire: tokens.color.line.mark,
            selected_caption: tokens.color.text.normal,
            card_fill: tokens.color.surface.raised,
            card_shadow: tokens.color.surface.shadow,
            ground_color: tokens.color.surface.canvas,
            hover_outline: highlight,
        }
    }

    pub(super) fn hover_outline(&self) -> Rgba {
        self.hover_outline
    }

    pub(crate) fn function_instance(&self) -> Rgba {
        self.header_instance
    }

    /// The ink of every node header's title.
    pub(crate) fn header_title(&self) -> Rgba {
        self.header_title
    }

    /// Keep the image-type blue independent of the canvas palette and selected wire.
    /// A user-selected accent and explicit node colours still take precedence.
    pub(super) fn for_ports(cx: &craft_ui::style::StyleCx<'_>) -> Self {
        if !crate::appearance::is_graphite_style(cx) {
            return cx.token_group();
        }

        let port_color = if graphite::custom_accent(cx) { cx.tokens.color.accent.fill } else { Rgba::rgb(0x37, 0x8e, 0xf0) };
        // A light canvas would hide the outline around pale sockets, especially grayscale inputs.
        let port_rim = if cx.mode() == craft_theme::Mode::Light { cx.tokens.color.text.normal } else { cx.tokens.color.surface.canvas };
        let mut colors = Self { port_color, port_rim, ..Self::derive(cx.tokens) };
        if cx.tokens.groups().entries().next().is_some() {
            craft_theme::TokenGroup::overlay(&mut colors, cx.tokens.groups());
        }
        colors
    }

    /// The colour of a material port.
    pub(crate) fn port(&self, kind: PortKind) -> Rgba {
        match kind {
            PortKind::Gray => self.port_gray,
            PortKind::Color => self.port_color,
            PortKind::Value => self.port_value,
            PortKind::Any => self.port_any,
        }
    }

    /// Value sockets use the declared data type. Function graphs distinguish their numeric
    /// operands from values crossing a material graph boundary.
    pub(crate) fn value_port(&self, kind: Option<ValueType>, function: bool) -> Rgba {
        match kind {
            Some(ValueType::Boolean) => self.port_boolean,
            Some(ValueType::String) => self.port_text,
            Some(ValueType::Integer | ValueType::Integer2 | ValueType::Integer3 | ValueType::Integer4) => {
                if function {
                    self.function_integer_port
                } else {
                    self.port_integer
                }
            }
            Some(_) if function => self.function_float_port,
            _ => self.port_value,
        }
    }

    /// The header colour for a Function category.
    pub(crate) fn function_category(&self, category: &str) -> Rgba {
        match category {
            "Constant" => self.function_constant,
            "Variables" => self.function_variables,
            "Samplers" => self.function_samplers,
            "Vector" | "Cast" => self.function_vector,
            "Operator" => self.function_operator,
            "Logical" | "Comparison" | "Control" => self.function_logical,
            _ => self.function_fallback,
        }
    }

    /// The colour of a Function output node.
    pub(crate) fn function_output(&self) -> Rgba {
        self.function_output_color
    }
    /// The colour of a missing Function operation.
    pub(crate) fn function_missing(&self) -> Rgba {
        self.function_missing_color
    }
    /// The colour of an FX-Map node kind.
    pub(crate) fn fx_kind(&self, kind: PatternNodeKind) -> Rgba {
        match kind {
            PatternNodeKind::Quadrant => self.fx_quadrant,
            PatternNodeKind::Switch => self.fx_switch,
            PatternNodeKind::Iterate => self.fx_iterate,
            PatternNodeKind::Dot => self.fx_dot,
        }
    }
    /// The colour of an FX-Map symbol.
    pub(crate) fn fx_symbol(&self) -> Rgba {
        self.fx_symbol_color
    }
    /// The colour of an FX-Map root.
    pub(crate) fn fx_root(&self) -> Rgba {
        self.fx_root_color
    }
    /// The colour of an FX-Map port.
    pub(crate) fn fx_port(&self) -> Rgba {
        self.fx_port_color
    }
    /// The colour of the graph grid's major lines.
    pub(crate) fn grid(&self) -> Rgba {
        self.grid_line
    }
    /// The colour the graph editors' canvas lies on.
    pub(crate) fn ground(&self) -> Rgba {
        self.ground_color
    }
}

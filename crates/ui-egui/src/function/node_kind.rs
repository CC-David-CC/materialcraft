//! The Function graph's node kind: the card the framework node graph draws for a Function node.

use craft_ui::graph::{NodeHeader, NodeKind, NodeShape, PortDirection};
use craft_ui::primitives::{Draw, IconSpec, PaintShape};
use craft_ui::style::{DataColor, StyleCx, rgba_color};
use egui::{CornerRadius, Rect, Vec2, pos2, vec2};
use materialcraft_engine::core::{FunctionNode, ValueType};
use materialcraft_engine::nodes::function as functions;
use std::borrow::Cow;

use super::node_face;
use super::port_label::port_label;
use crate::graph::node_colors::NodeColors;
use crate::graph::{NODE_W, port_y};
use crate::graph::{NodePalette, NodeType};

/// The side of a Dot, centred on its position.
const DOT_SIDE: f32 = materialcraft_engine::DOT_NODE_DIAMETER;

/// A Function node as the framework node graph draws it: a card that shows its value or its operation's
/// symbol. Values are edited in the Properties panel, not on the node.
pub(crate) struct FunctionKind<'a> {
    pub(super) face: crate::graph::CardFace,
    node: &'a FunctionNode,
    title: &'a str,
    inputs: Cow<'a, [&'a str]>,
    /// The node is the graph's output node: its body takes the output colour.
    output: bool,
}

impl<'a> FunctionKind<'a> {
    /// The kind of `node`; `output` when it is its graph's output node.
    pub(super) fn new(node: &'a FunctionNode, output: bool) -> Self {
        // Native cards can borrow both the title and the complete input list from the
        // catalog. Instances and missing operations have their own authored ports.
        let (title, inputs) = if node.instance.is_none()
            && node.missing.is_none()
            && let Some(definition) = functions::definition(&node.op)
        {
            (definition.label, Cow::Borrowed(definition.inputs))
        } else {
            (functions::node_label(node), Cow::Owned(functions::input_identifiers(node).collect()))
        };
        FunctionKind { face: crate::graph::CardFace::default(), node, title, inputs, output }
    }

    /// A card fits its inputs and single result. A Dot is centred on `pos`.
    pub(super) fn rect(&self, pos: [f32; 2]) -> Rect {
        let pos = pos2(pos[0], pos[1]);
        if self.dot() {
            return Rect::from_center_size(pos, Vec2::splat(DOT_SIDE));
        }
        let height = materialcraft_engine::node_card_height(self.output_port(), 1);
        Rect::from_min_size(pos, vec2(NODE_W, height))
    }

    fn dot(&self) -> bool {
        self.node.op == "passthrough"
    }

    /// The output port follows every declared input, including unconnected inputs.
    pub(super) fn output_port(&self) -> usize {
        self.inputs.len()
    }

    fn header_tone(&self, palette: &NodePalette, cx: &StyleCx<'_>) -> craft_theme::Rgba {
        if self.missing() {
            return cx.token_group::<NodeColors>().function_missing();
        }
        let op = if self.node.instance.is_some() { "instance" } else { &self.node.op };
        palette.tone(NodeType::Function(op))
    }

    /// An unknown operation, or an instance whose source graph did not load.
    fn missing(&self) -> bool {
        self.node.missing.is_some() || (self.node.instance.is_some() && !matches!(self.node.source, Some(Ok(_))))
    }
}

impl NodeKind<()> for FunctionKind<'_> {
    fn title(&self) -> &str {
        self.title
    }

    fn port_count(&self) -> usize {
        self.inputs.len() + 1
    }

    fn port_name(&self, port: usize) -> String {
        port_label(self.inputs.get(port).copied().unwrap_or("output")).to_owned()
    }

    /// Inputs down the left edge, centred on the body; the output on the right; a Dot's two ports at its middle.
    fn port_offset(&self, port: usize, node_size: Vec2) -> Vec2 {
        let output = port == self.output_port();
        let x = if output { node_size.x } else { 0.0 };
        if self.dot() {
            let gap = crate::graph::DOT_PORT_OFFSET;
            return vec2(if output { x + gap } else { -gap }, node_size.y / 2.0);
        }
        let (index, count) = if output { (0, 1) } else { (port, self.inputs.len()) };
        vec2(x, port_y(index, count, node_size.y))
    }

    fn port_direction(&self, port: usize) -> PortDirection {
        if port == self.output_port() { PortDirection::Output } else { PortDirection::Input }
    }

    /// A press on a connected input leaves its wire alone, as the function canvas always did.
    fn port_detaches(&self, _port: usize) -> bool {
        false
    }

    fn paint_body(&self, draw: &Draw<'_>, rect: Rect, cx: &StyleCx<'_>) {
        if self.dot() {
            crate::graph::paint_dot(draw, rect, &self.face, cx, self);
            return;
        }

        let colors = cx.token_group::<NodeColors>();
        let body = rect;
        let mut ink = None;
        if self.output {
            let tone = DataColor::new(rgba_color(colors.function_output()));
            draw.data_fill(&PaintShape::Rect(body, CornerRadius::ZERO), tone);
            ink = Some(if crate::appearance::is_graphite_style(cx) {
                cx.color(NodePalette::from_style(cx).swatch_ink(colors.function_output(), cx))
            } else {
                cx.ink_on(tone)
            });
        } else if self.node.value.is_none() && !self.missing() {
            ink = NodePalette::card_ink(cx);
        }

        let shown: Option<String> = if self.missing() {
            Some(crate::i18n::tr("MISSING").to_owned())
        } else if let Some(value) = &self.node.value {
            Some(crate::graph::value_text::value_text(value))
        } else if self.node.instance.is_some() {
            Some("ƒ".to_owned())
        } else if let Some(id) = crate::app_icons::operation(&self.node.op) {
            let operation = node_face::OperationGlyph(craft_behavior::IconId::new(id));
            let glyph = IconSpec::glyph(&operation);
            let glyph = if let Some(ink) = ink { glyph.color(ink) } else { glyph };
            let side = cx.tokens.size.control.md.min(body.width()).min(body.height());
            draw.icon(Rect::from_center_size(body.center(), Vec2::splat(side)), &glyph);
            None
        } else {
            Some(node_face::symbol(&self.node.op).to_owned())
        };

        if let Some(shown) = shown {
            crate::graph::value_text::paint_card_text(draw, body, cx, &shown, ink);
        }
    }

    fn header(&self, cx: &StyleCx<'_>) -> Option<NodeHeader> {
        if self.dot() {
            return None;
        }

        Some(crate::graph::node_header(self.header_tone(&NodePalette::from_style(cx), cx)))
    }

    fn controls(&self, ui: &mut craft_ui::contract::PaintUi<'_>, rect: Rect) -> Option<()> {
        self.face.finish(ui, rect, self);
        self.face.paint_title(ui, rect, self.title(), |cx| {
            let palette = NodePalette::from_style(cx);
            palette.header_ink(self.header_tone(&palette, cx), cx)
        });
        None
    }

    fn port_tone(&self, port: usize, cx: &StyleCx<'_>) -> Option<DataColor> {
        let colors = cx.token_group::<NodeColors>();
        if self.dot()
            && let Some(tone) = self.face.dot_tone(port)
        {
            return Some(tone);
        }

        let output = port == self.output_port();
        let declared = self.node.instance.as_ref().and_then(|instance| if output { instance.outputs.first() } else { instance.inputs.get(port) });

        // A variable's stored value names it, so only constants get their type from a literal
        let kind = if let Some(socket) = declared {
            ValueType::from_code(socket.type_code)
        } else if output && self.node.op.starts_with("const_") {
            self.node.value.as_ref().and_then(ValueType::of)
        } else if output {
            ValueType::from_code(self.node.type_code)
        } else {
            None
        };
        let tone = colors.value_port(kind, true);
        Some(DataColor::new(rgba_color(tone)))
    }

    fn shape(&self) -> NodeShape {
        if self.dot() { NodeShape::Dot } else { NodeShape::Card }
    }
}

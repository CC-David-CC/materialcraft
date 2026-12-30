//! Material graph node kinds and their data colours.

mod rendered_node;
use rendered_node::RenderedNode;

use craft_behavior::IconId;
use craft_ui::{
    graph::{NodeFooter, NodeHeader, NodeKind, NodeShape, PortDirection, Wire},
    primitives::{DataStrokeWidth, DataWidth, Draw, IconSpec, PaintShape, StrokePlace, StrokeWidth, TextRun, Thumbnails},
    style::{DataColor, StyleCx, rgba_color},
};
use materialcraft_engine::{
    core::NodeId,
    eval::{NodeOutput, Port},
    nodes::PortKind,
};
use std::cell::{Cell, OnceCell};
#[cfg(test)]
use std::sync::Arc;
use std::sync::LazyLock;

use super::canvas_topology::MaterialCard;
use super::{NodePalette, NodeType};
use crate::{
    MaterialCraftApp,
    graph::node_colors::NodeColors,
    thumbs::{CardPicture, CardThumb},
};

/// The width and minimum height of a node card.
pub(crate) const NODE_W: f32 = materialcraft_engine::NODE_CARD_SIDE;
/// One point on the 144-point Graphite card, in the engine's fixed graph units.
pub(super) const GRAPH_UNIT: f32 = NODE_W / 144.0;
pub(super) const GRAPHITE_CORNERS: egui::CornerRadius = egui::CornerRadius::same(6);
pub(crate) const HEADER_HEIGHT: f32 = NODE_W / 5.0;
/// Use one silhouette for the preview, header and all edge states.
pub(super) const CARD_CORNERS: egui::CornerRadius = egui::CornerRadius::same(5);
/// The height of the resolution caption under a card.
pub(crate) const FOOTER_HEIGHT: f32 = materialcraft_engine::NODE_CAPTION_HEIGHT;
pub(crate) const DOT_DIAMETER: f32 = materialcraft_engine::DOT_NODE_DIAMETER;

/// A socket accepts either image type when its disk is split diagonally. The primary image
/// input also has a centre mark. The foreground hover repeats both independent indications.
#[derive(Clone, Copy, Default)]
pub(super) struct InputMark {
    pub(super) split: bool,
    pub(super) primary: bool,
}

impl InputMark {
    /// The accent half of the disk, shared by the card and its screen-space hover plate.
    pub(super) fn half(center: egui::Pos2, radius: f32) -> Vec<egui::Pos2> {
        static ARC: LazyLock<[egui::Vec2; 17]> = LazyLock::new(|| std::array::from_fn(|i| egui::Vec2::angled(std::f32::consts::PI * (0.25 + i as f32 / 16.0))));
        ARC.iter().map(|&v| center + v * radius).collect()
    }
}

/// The wire, target and visible socket share the same centre. Short stacks stay grouped
/// around the centre of the whole card, independent of the title's hover state.
pub(crate) fn port_y(index: usize, count: usize, height: f32) -> f32 {
    let gap = (NODE_W / 4.5).min(height / (count + 1) as f32);
    height * 0.5 + (index as f32 - (count as f32 - 1.0) * 0.5) * gap
}

/// A card has one outline. Its ink can outlive the selection while the outline disappears.
#[derive(Clone, Copy, Default)]
pub(crate) struct CardEdge {
    pub(crate) alpha: f32,
    pub(crate) selection_ink: bool,
}

impl CardEdge {
    /// Keep the width paired with the ink through the fade, even after the pointer leaves.
    pub(super) fn graphite_width(self) -> f32 {
        const SELECTION: f32 = 2.0 * GRAPH_UNIT;
        const HOVER: f32 = 2.5 * GRAPH_UNIT;
        if self.selection_ink { SELECTION } else { HOVER }
    }

    pub(super) fn ink(self, cx: &StyleCx<'_>, colors: &NodeColors) -> craft_theme::Rgba {
        if self.selection_ink { cx.tokens.color.accent.indicator } else { colors.hover_outline() }
    }
}

/// Appearance for one visible card. The graph owns hit testing, selection and the
/// accessible ports. Its row callback runs before the kind paints the card.
#[derive(Default)]
pub(crate) struct CardFace {
    over: Cell<bool>,
    selected: Cell<bool>,
    edge: Cell<CardEdge>,
    failed: Cell<bool>,
    title_size: Cell<f32>,
    dot_ports: [OnceCell<(DataColor, InputMark)>; 2],
}

impl CardFace {
    pub(crate) fn prepare(&self, over: bool, selected: bool, failed: bool, title_size: f32, edge: CardEdge) {
        self.over.set(over);
        self.selected.set(selected);
        self.edge.set(edge);
        self.failed.set(failed);
        self.title_size.set(title_size);
    }

    /// Draw the edge after the header and preview, keeping the sockets above the edge.
    /// A failed node keeps Craft's error outline even while hovered or selected.
    pub(crate) fn finish(&self, ui: &craft_ui::contract::PaintUi<'_>, controls: egui::Rect, kind: &dyn NodeKind<()>) {
        self.finish_with(ui, controls, kind, |_| InputMark::default());
    }

    fn finish_with(&self, ui: &craft_ui::contract::PaintUi<'_>, controls: egui::Rect, kind: &dyn NodeKind<()>, mark: impl Fn(usize) -> InputMark) {
        ui.with_style(craft_theme::Variant::GHOST, |cx| {
            let draw = ui.draw();
            let mut card = controls.expand(cx.control().pad_x);
            card.min.y -= HEADER_HEIGHT;
            if let Some(footer) = kind.footer().filter(|footer| !footer.below) {
                card.max.y += (footer.height - cx.control().pad_x).max(0.0);
            }

            let colors = NodeColors::for_ports(cx);
            let edge = self.edge.get();
            let active = edge.alpha > 0.0;
            let graphite = crate::appearance::is_graphite_style(cx);
            if !self.failed.get() && (active || !graphite) {
                let ink = if active { edge.ink(cx, &colors) } else { colors.ground() };
                let shape = PaintShape::Rect(card, CARD_CORNERS);
                let width: DataStrokeWidth = if graphite {
                    DataWidth::points(edge.graphite_width()).into()
                } else if active {
                    StrokeWidth::Thick.into()
                } else {
                    StrokeWidth::Medium.into()
                };
                let alpha = if active { edge.alpha } else { 1.0 };
                draw.stroke_placed(&shape, StrokePlace::Centre, width, DataColor::new(rgba_color(ink).gamma_multiply(alpha)));
            }

            paint_ports(&draw, card, kind, cx, mark);
        });
    }

    /// Each side of a reroute mirrors the socket at the far end of its wire. For a
    /// branch use the first destination in graph order. Faces last one paint pass.
    pub(crate) fn match_dot_ports<'a>(
        kinds: &[&dyn NodeKind<()>],
        wires: &[Wire],
        cx: &StyleCx<'_>,
        face: impl Fn(usize) -> &'a Self,
        material: &[MaterialKind<'_>],
    ) {
        if !kinds.iter().any(|kind| kind.shape() == NodeShape::Dot) {
            return;
        }

        // Follow the first destination upstream for output tones and every branch downstream for inputs
        let mut next = vec![Vec::new(); kinds.len()];
        let mut first = vec![false; kinds.len()];
        let mut previous = vec![Vec::new(); kinds.len()];
        let mut pending = Vec::new();
        for wire in wires {
            let from = wire.from.node.0 as usize;
            let to = wire.to.node.0 as usize;
            let (Some(source), Some(target)) = (kinds.get(from), kinds.get(to)) else { continue };

            let source_dot = source.shape() == NodeShape::Dot;
            let target_dot = target.shape() == NodeShape::Dot;
            if target_dot {
                if source_dot {
                    next[from].push(to);
                } else if let Some(tone) = source.port_tone(wire.from.port, cx) {
                    pending.push((to, 0, tone, InputMark::default()));
                }
            }

            if source_dot && !first[from] {
                first[from] = true;
                if target_dot {
                    previous[to].push(from);
                } else if let Some(tone) = target.port_tone(wire.to.port, cx) {
                    let mark = material.get(to).map_or_else(InputMark::default, |node| node.input_mark(wire.to.port));
                    pending.push((from, 1, tone, mark));
                }
            }
        }

        // A filled socket terminates a cycle and limits each branch to one visit
        while let Some((row, side, tone, mark)) = pending.pop() {
            if face(row).dot_ports[side].set((tone, mark)).is_err() {
                continue;
            }

            if side == 0 {
                pending.extend(next[row].iter().map(|&to| (to, side, tone, mark)));
            } else {
                for &from in &previous[row] {
                    pending.push((from, side, tone, mark));
                }
            }
        }
    }

    pub(crate) fn dot_tone(&self, port: usize) -> Option<DataColor> {
        self.dot_ports.get(port)?.get().map(|&(tone, _)| tone)
    }

    fn dot_mark(&self, port: usize) -> InputMark {
        self.dot_ports.get(port).and_then(OnceCell::get).map_or_else(InputMark::default, |&(_, mark)| mark)
    }
}

// Use the same rim proportion for sockets and the Dot body at every zoom
const INNER_RADIUS_SHARE: f32 = 0.75;

fn paint_ports(draw: &Draw<'_>, card: egui::Rect, kind: &dyn NodeKind<()>, cx: &StyleCx<'_>, mark: impl Fn(usize) -> InputMark) {
    let colors = NodeColors::for_ports(cx);
    let rim = DataColor::new(rgba_color(colors.port_rim));
    let radius = port_radius(cx);
    let inner = radius * INNER_RADIUS_SHARE;

    // The primary marker fits inside the socket without covering its tone
    const PRIMARY_RADIUS_SHARE: f32 = 0.25;
    for port in 0..kind.port_count() {
        let Some(tone) = kind.port_tone(port, cx) else { continue };
        let at = card.min + kind.port_offset(port, card.size());
        let mark = mark(port);
        draw.data_fill(&PaintShape::Circle(at, radius), rim);
        draw.data_fill(&PaintShape::Circle(at, inner), tone);
        if mark.split {
            draw.data_fill(&PaintShape::Polygon(InputMark::half(at, inner)), DataColor::new(rgba_color(colors.port(PortKind::Color))));
        }
        if mark.primary {
            draw.data_fill(&PaintShape::Circle(at, radius * PRIMARY_RADIUS_SHARE), DataColor::new(rgba_color(colors.port_primary)));
        }
    }
}

/// Craft uses this handle's diameter when resolving a node's press and wire target.
pub(crate) fn port_radius(cx: &StyleCx<'_>) -> f32 {
    cx.tokens.size.handle.md * 0.5
}

/// Craft keeps the title for accessibility. The graph paints its own emphasis face.
pub(crate) fn node_header(tone: craft_theme::Rgba) -> NodeHeader {
    NodeHeader::new(DataColor::new(rgba_color(tone)), HEADER_HEIGHT).ink(DataColor::new(egui::Color32::TRANSPARENT))
}

/// Size the title and port labels once in display pixels. Craft rasterises at the
/// layer zoom, so return the corresponding size in graph units.
pub(crate) fn title_size(cx: &StyleCx<'_>, zoom: f32, material: bool) -> f32 {
    let graphite = crate::appearance::is_graphite_style(cx);
    let height = if graphite { HEADER_HEIGHT * 0.5 } else { HEADER_HEIGHT * 0.46 };
    let size = cx.tokens.typography.caption.size.min(height);
    let mut screen = size * zoom;
    if graphite {
        let pixels = cx.frame_ctx().pixels_per_point();
        if screen * pixels >= 1.0 {
            screen = (screen * pixels).round() / pixels;
        }
    }
    if material {
        let (least, most) = super::canvas::node_text(zoom).title;
        screen = screen.clamp(least, most);
    }
    screen / zoom
}

impl CardFace {
    /// Keep the title above the inline controls, with their horizontal padding.
    pub(crate) fn paint_title(
        &self,
        ui: &craft_ui::contract::PaintUi<'_>,
        controls: egui::Rect,
        title: &str,
        ink: impl FnOnce(&StyleCx<'_>) -> craft_theme::Rgba,
    ) {
        use craft_ui::style::TypeRole;
        ui.with_style(craft_theme::Variant::GHOST, |cx| {
            let bottom = controls.top() - cx.control().pad_x;
            let band = egui::Rect::from_x_y_ranges(controls.x_range(), bottom - HEADER_HEIGHT..=bottom);
            let scale = self.title_size.get() / cx.tokens.typography.body_strong.size;
            let run = TextRun::new(title).role(TypeRole::BodyStrong).size_scale(scale).elide();
            ui.draw().text(band, &run.data_color(DataColor::new(craft_ui::style::rgba_color(ink(cx)))));
        });
    }
}

/// Leave space between the move handle and each connector, including its hover rim.
/// This offset also sets the wire anchor and drag target in all three editors.
pub(crate) const DOT_PORT_OFFSET: f32 = NODE_W * 0.1;

/// Paints a dot inside its selection and error outlines.
pub(crate) fn paint_dot(draw: &Draw<'_>, rect: egui::Rect, face: &CardFace, cx: &StyleCx<'_>, kind: &dyn NodeKind<()>) {
    let colors = cx.token_group::<NodeColors>();
    let rim = if face.selected.get() { colors.hover_outline() } else { colors.ground() };
    let radius = rect.width() * 0.5;
    let center = if face.selected.get() || face.over.get() { colors.hover_outline() } else { colors.dot_body };
    draw.data_fill(&PaintShape::Circle(rect.center(), radius), DataColor::new(rgba_color(rim)));
    draw.data_fill(&PaintShape::Circle(rect.center(), radius * INNER_RADIUS_SHARE), DataColor::new(rgba_color(center)));
    paint_ports(draw, rect, kind, cx, |port| face.dot_mark(port));
}

/// One pass's display state. The card is shared across frames but the cook (including
/// a held preview during a new cook), its errors and the display options may change.
pub(crate) struct MaterialKind<'a> {
    card: &'a MaterialCard,
    graphite: bool,
    footer: Option<String>,
    error: Option<String>,
    pending: bool,
    rendered: Option<RenderedNode>,
    texture: OnceCell<Option<(egui::TextureId, egui::Rect)>>,
    pub(super) face: CardFace,
    pub(super) dragging: Cell<bool>,
}

impl NodeKind<()> for MaterialKind<'_> {
    fn title(&self) -> &str {
        &self.card.title
    }
    fn port_count(&self) -> usize {
        self.card.inputs.len() + self.card.outputs.len()
    }
    fn port_name(&self, port: usize) -> String {
        self.card.inputs.get(port).or_else(|| self.card.outputs.get(port.saturating_sub(self.card.inputs.len()))).map_or_else(String::new, |p| p.label.clone())
    }
    fn port_direction(&self, port: usize) -> PortDirection {
        if port < self.card.inputs.len() { PortDirection::Input } else { PortDirection::Output }
    }
    fn port_offset(&self, port: usize, size: egui::Vec2) -> egui::Vec2 {
        let input = port < self.card.inputs.len();
        let (count, index) = if input { (self.card.inputs.len(), port) } else { (self.card.outputs.len(), port - self.card.inputs.len()) };
        if self.card.dot {
            return egui::vec2(if input { -DOT_PORT_OFFSET } else { size.x + DOT_PORT_OFFSET }, size.y * 0.5);
        }

        egui::vec2(if input { 0.0 } else { size.x }, port_y(index, count, size.y))
    }

    fn port_tone(&self, port: usize, cx: &StyleCx<'_>) -> Option<DataColor> {
        if self.card.dot
            && let Some(tone) = self.face.dot_tone(port)
        {
            return Some(tone);
        }

        let socket = self.card.inputs.get(port).or_else(|| self.card.outputs.get(port.saturating_sub(self.card.inputs.len())))?;
        let colors = NodeColors::for_ports(cx);
        let tone = match socket.kind {
            PortKind::Any if port < self.card.inputs.len() => colors.port(PortKind::Gray),
            // The evaluated output disambiguates a generic image input without GPU readback
            PortKind::Any => {
                match self.rendered.as_ref().and_then(|node| node.outputs.get(port - self.card.inputs.len())).and_then(|output| output.image_info()) {
                    Some((_, materialcraft_engine::image::Kind::Gray)) => colors.port(PortKind::Gray),
                    Some(_) => colors.port(PortKind::Color),
                    None => colors.port(PortKind::Any),
                }
            }
            PortKind::Value => colors.value_port(socket.value_type, false),
            kind => colors.port(kind),
        };
        Some(DataColor::new(rgba_color(tone)))
    }

    fn header(&self, cx: &StyleCx<'_>) -> Option<NodeHeader> {
        if self.card.dot {
            return None;
        }

        let palette = NodePalette::from_style(cx);
        let tone = palette.tone(NodeType::Material(&self.card.def));
        let header = node_header(tone);
        Some(if self.dragging.get() { header } else { header.overlay() })
    }

    fn controls(&self, ui: &mut craft_ui::contract::PaintUi<'_>, rect: egui::Rect) -> Option<()> {
        if self.dragging.get() || !self.face.over.get() {
            self.face.paint_title(ui, rect, &self.card.title, |cx| {
                let palette = NodePalette::from_style(cx);
                let tone = palette.tone(NodeType::Material(&self.card.def));
                if self.graphite {
                    palette.swatch_ink(tone, cx)
                } else if matches!(self.card.def.as_ref(), "fx_map" | "pixel_processor" | "value_processor")
                    && craft_theme::contrast_ratio(tone, craft_theme::Rgba::WHITE) >= craft_theme::non_text_contrast_min(cx.contrast())
                {
                    cx.token_group::<NodeColors>().header_title()
                } else {
                    palette.material_title_ink(tone, cx.contrast())
                }
            });
        }
        self.face.finish_with(ui, rect, self, |port| self.input_mark(port));
        None
    }
    fn footer(&self) -> Option<NodeFooter<'_>> {
        self.footer.as_deref().map(|text| {
            let caption = NodeFooter::new(text, FOOTER_HEIGHT);
            if self.graphite { caption } else { caption.below() }
        })
    }
    fn shape(&self) -> NodeShape {
        if self.card.dot { NodeShape::Dot } else { NodeShape::Card }
    }
    fn tooltip(&self) -> Option<String> {
        if let Some(error) = &self.error {
            return Some(error.clone());
        }

        // The widget needs an owned hint only when it builds the visible row
        let description = self.card.description?;
        let mut tooltip = String::with_capacity(self.card.title.len() + 1 + description.len());
        tooltip.push_str(&self.card.title);
        tooltip.push('\n');
        tooltip.push_str(description);
        Some(tooltip)
    }

    fn paint_body(&self, draw: &Draw<'_>, rect: egui::Rect, cx: &StyleCx<'_>) {
        if self.card.dot {
            paint_dot(draw, rect, &self.face, cx, self);
            if self.failed() || self.pending {
                self.paint_status(draw, rect, cx);
            }
            return;
        }

        // Changing header mode during a drag must preserve the preview bounds
        let mut rect = rect;
        if self.dragging.get() {
            rect.min.y -= HEADER_HEIGHT;
        }
        if let Some((id, uv)) = self.texture.get().copied().flatten() {
            // A long list of ports can lengthen the card. Keep the thumbnail square
            let rect = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(rect.width().min(rect.height())));
            if self.card.disabled {
                draw.faded(1.0 - craft_theme::Opacity::DISABLED, |draw| draw.texture(rect, id, uv));
            } else {
                draw.texture(rect, id, uv);
            }
        } else {
            // Only thumbnails extend underneath the title band
            let mut body = rect;
            body.min.y += HEADER_HEIGHT;
            if let Some(value) = self.value() {
                super::value_text::paint_card_text(draw, body, cx, &value, None);
            } else if self.failed() || self.pending {
                self.paint_status(draw, body, cx);
            } else if let Some(icon) = NodeType::Material(&self.card.def).icon() {
                let side = cx.tokens.size.control.md.min(body.width()).min(body.height());
                let glyph = IconSpec::svg(icon);
                let glyph = if let Some(ink) = NodePalette::card_ink(cx) { glyph.color(ink) } else { glyph };
                draw.icon(egui::Rect::from_center_size(body.center(), egui::Vec2::splat(side)), &glyph);
            }
        }
    }
}

impl<'a> MaterialKind<'a> {
    pub(super) fn input_mark(&self, index: usize) -> InputMark {
        if self.card.dot {
            return self.face.dot_mark(index);
        }

        InputMark { split: self.card.inputs.get(index).is_some_and(|port| port.kind == PortKind::Any), primary: self.card.primary == Some(index) }
    }

    pub(super) fn failed(&self) -> bool {
        self.error.is_some()
    }

    fn paint_status(&self, draw: &Draw<'_>, rect: egui::Rect, cx: &StyleCx<'_>) {
        let icon = if self.failed() { "warning" } else { "hourglass-medium" };
        let side = cx.tokens.size.control.md.min(rect.width()).min(rect.height());
        draw.icon(egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(side)), &IconSpec::svg(IconId::new(icon)));
    }

    /// Card, wire and automation port indices all list inputs before outputs.
    pub(super) fn ports(&self) -> impl Iterator<Item = (&Port, bool)> {
        self.card.inputs.iter().map(|port| (port, false)).chain(self.card.outputs.iter().map(|port| (port, true)))
    }

    /// Format a value only for a painted card, never for a failed cook's fallback.
    fn value(&self) -> Option<String> {
        let node = self.rendered.as_ref().filter(|_| !self.failed())?;
        node.outputs.get(node.port)?.ready_value().map(super::value_text::value_text).filter(|text| !text.trim().is_empty())
    }

    pub(super) fn new(app: &MaterialCraftApp, id: NodeId, card: &'a MaterialCard, graphite: bool) -> Self {
        let result = crate::cook::display_node(app, id);

        // Skip leading value outputs so the caption describes the thumbnail
        let preview_port = match &card.output_slots {
            Some(slots) => slots
                .iter()
                .copied()
                .find(|&slot| result.and_then(|r| r.outputs.get(slot)).is_some_and(|output| !output.is_value()))
                .or_else(|| slots.first().copied()),
            None => Some(result.and_then(|r| r.outputs.iter().position(|output| !output.is_value())).unwrap_or(0)),
        };

        // A failed cook's fallback image or value must leave the warning visible
        let output = result.filter(|r| r.error.is_none()).and_then(|r| r.outputs.get(preview_port?));

        // Values already appear in the body. Only image outputs have a size and pixel format
        let format = output.filter(|_| app.ui.prefs.display_node_format).and_then(|output| {
            let ([w, h], kind) = output.image_info()?;
            let bits = result?.output_base(preview_port?)?.format.bits();
            let channels = if kind == materialcraft_engine::image::Kind::Gray { "L" } else { "C" };
            Some(format!("{w}x{h} - {channels}{bits}"))
        });

        // Lead with the last cook time so it survives caption clipping
        let timing = result.filter(|_| app.ui.prefs.display_timings).map(|r| format!("{:.1} ms", r.ms));
        let footer = match (format, timing) {
            (Some(format), Some(timing)) => Some(format!("{timing} · {format}")),
            (format, timing) => format.or(timing),
        };

        Self {
            card,
            graphite,
            footer,
            error: result.and_then(|r| r.error.clone()),
            pending: result.is_none(),
            rendered: result.zip(preview_port).map(|(r, port)| RenderedNode { cook: r.key, port, outputs: r.outputs.clone() }),
            texture: OnceCell::new(),
            face: CardFace::default(),
            dragging: Cell::new(false),
        }
    }

    /// Request a node picture only when the graph builds its visible row.
    pub(crate) fn prepare_thumbnail(
        &self,
        app: &MaterialCraftApp,
        ctx: &egui::Context,
        graph: &crate::native_dialogs::GraphRef,
        id: NodeId,
        store: &Thumbnails<CardThumb>,
    ) {
        if self.card.dot || self.failed() {
            return;
        }

        self.texture.get_or_init(|| {
            let rendered = self.rendered.as_ref()?;
            let output = rendered.outputs.get(rendered.port)?;
            if let NodeOutput::DeviceValue(value) = output {
                if app.ui.prefs.display_node_format || app.graph.inspected_node == Some(id) {
                    let ctx = ctx.clone();
                    value.request_host(move || ctx.request_repaint());
                }
                return None;
            }

            if !super::node_style::shows_preview(&self.card.outputs) {
                return None;
            }

            output.image_info()?;
            let node = app.thumbs.card_key(&app.session, graph, id).with(&self.card.def);
            let key = CardThumb { node, port: rendered.port };
            let state = app.thumbs.node_face(ctx, store, &key, CardPicture { image: output, cook: rendered.cook });
            state.shown().map(|texture| (texture.id, texture.uv()))
        });
    }

    /// A card starts at `pos` and grows down to fit its interface. A Dot is centred on `pos`.
    pub(crate) fn rect(&self, pos: [f32; 2]) -> egui::Rect {
        let position = egui::pos2(pos[0], pos[1]);
        if self.card.dot {
            return egui::Rect::from_center_size(position, egui::vec2(DOT_DIAMETER, DOT_DIAMETER));
        }

        // The alignment commands already reserve a caption below every card. Bring it inside the
        // outline even before the cook completes, so a caption appearing never moves a socket
        let caption = if self.graphite { FOOTER_HEIGHT } else { 0.0 };
        let height = materialcraft_engine::node_card_height(self.card.inputs.len(), self.card.outputs.len()) + caption;
        egui::Rect::from_min_size(position, egui::vec2(NODE_W, height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn instance_conditions_keep_wires_and_preview_the_first_visible_output() {
        use crate::graph::canvas_topology::CanvasTopology;
        use materialcraft_engine::core::Value;

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.session.graph_mut().unwrap().name = "Source".into();
        app.run("graph.exposed.add", json!({"id":"enabled","default":Value::Bool(true)})).unwrap();
        app.run("graph.node.add", json!({"def":"input_value","params":{"identifier":"mode","default":Value::Int(0)}})).unwrap();
        for (def, name) in [("input_color", "tint"), ("input_grayscale", "height"), ("output", "detail"), ("output", "mask")] {
            let id = app.run("graph.node.add", json!({"def":def,"params":{"identifier":name}})).unwrap()["id"].clone();
            app.run("graph.node.port_settings", json!({"id":id,"visibleIf":"input.enabled && input.mode == 1"})).unwrap();
        }
        app.run("graph.node.add", json!({"def":"output","params":{"identifier":"base"}})).unwrap();
        app.run("file.new", json!({"name":"Parent","template":"empty","size":16})).unwrap();
        let instance = NodeId(app.run("graph.instance.add", json!({"document":0,"graph":"Source"})).unwrap()["id"].as_u64().unwrap());
        let topology = |app: &MaterialCraftApp| CanvasTopology::new(app, app.session.graph().unwrap());
        let names = |ports: &[materialcraft_engine::eval::Port]| ports.iter().map(|port| port.id.clone()).collect::<Vec<_>>();
        app.session.cook();

        let hidden = topology(&app);
        let card = &hidden.cards[hidden.rows[&instance]];

        assert_eq!(names(&card.inputs), ["mode"]);
        assert_eq!(names(&card.outputs), ["base"]);
        let kind = MaterialKind::new(&app, instance, card, true);
        let slot = kind.rendered.unwrap().port;

        assert_eq!(app.session.output_ports(instance)[slot], "base");
        assert_eq!(crate::graph::visible_node_outputs(&app, instance).collect::<Vec<_>>(), [(slot, "base".to_owned())]);

        app.session.view2d.node = Some(NodeId(u64::MAX));
        app.session.selection = vec![instance];
        crate::view2d::remember_initial_image(&mut app);

        assert_eq!(app.session.view2d_target(), Some((instance, slot)));

        app.run("graph.node.param", json!({"id":instance,"param":"mode","value":1})).unwrap();
        let shown = topology(&app);
        let card = &shown.cards[shown.rows[&instance]];

        assert_eq!(names(&card.inputs), app.session.input_ports(instance));
        assert_eq!(names(&card.outputs), app.session.output_ports(instance));
        let input = app.run("graph.node.add", json!({"def":"uniform"})).unwrap();
        let output = app.run("graph.node.add", json!({"def":"output"})).unwrap();
        app.run("graph.connect", json!({"from":input["id"],"to":instance,"toPort":"tint"})).unwrap();
        app.run("graph.connect", json!({"from":instance,"fromPort":"mask","to":output["id"]})).unwrap();
        app.run("graph.node.param", json!({"id":instance,"param":"enabled","value":false})).unwrap();

        let connected = topology(&app);
        let card = &connected.cards[connected.rows[&instance]];

        assert_eq!(names(&card.inputs), ["mode", "tint"]);
        assert_eq!(names(&card.outputs), ["mask", "base"]);
        assert_eq!(connected.wires.len(), app.session.graph().unwrap().connections.len());
        assert_eq!(crate::graph::visible_node_outputs(&app, instance).collect::<Vec<_>>(), [(slot, "base".to_owned())]);
    }

    #[test]
    fn dangling_wires_leave_a_reroute_free_for_the_next_valid_connection() {
        use crate::graph::canvas_topology::CanvasTopology;
        use craft_ui::graph::{NodeId as Row, PortRef};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let graph = app.session.graph_mut().unwrap();
        let source = graph.add_node("uniform", [0.0; 2]);
        let dot = graph.add_node("dot", [0.0; 2]);
        let topology = CanvasTopology::new(&app, app.session.graph().unwrap());
        let material = [source, dot].map(|id| MaterialKind::new(&app, id, &topology.cards[topology.rows[&id]], true));
        let port = |row| PortRef::new(Row::new(row), 0);
        let wires = [Wire::new(1, port(1), port(2)), Wire::new(2, port(2), port(1)), Wire::new(3, port(0), port(1))];
        let ctx = egui::Context::default();
        MaterialCraftApp::install_headless_runtime(&ctx, None).unwrap();
        let env = craft_ui::runtime::env::Env::of_root(&ctx);
        let style = StyleCx::of_env(&ctx, &env);

        CardFace::match_dot_ports(&[&material[0], &material[1]], &wires, &style, |row| &material[row].face, &material);

        assert!(material[1].face.dot_tone(0).is_some());
        assert!(material[1].face.dot_tone(1).is_none());
    }

    #[test]
    fn thumbnail_fallback_stays_with_its_graph_and_package() {
        use materialcraft_engine::core::Value;

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let graph = app.session.graph_mut().unwrap();
        graph.size = [6; 2];
        let name = graph.name.clone();
        let id = graph.add_node("uniform", [0.0; 2]);
        let ctx = egui::Context::default();
        let store = app.thumbs.cards(&ctx);
        let draw_node = |app: &mut MaterialCraftApp, id| {
            app.session.cook();
            let topology = crate::graph::canvas_topology::CanvasTopology::new(app, app.session.graph().unwrap());
            let kind = MaterialKind::new(app, id, &topology.cards[topology.rows[&id]], true);
            let mut frame = ctx.run_ui(Default::default(), |ui| kind.prepare_thumbnail(app, ui.ctx(), &topology.thumbnail_graph, id, &store));

            // The headless frame has no renderer to apply texture updates
            frame.textures_delta.clear();
            kind.texture.get().copied().flatten()
        };

        let draw = |app: &mut MaterialCraftApp| draw_node(app, id);
        let initial = draw(&mut app).unwrap();
        app.run("graph.node.param", json!({"id":id,"param":"color","value":[0.0,1.0,0.0,1.0]})).unwrap();
        store.hold(true);
        assert_eq!(draw(&mut app), Some(initial));
        app.run("graph.comment.add", json!({"at":[12, 24]})).unwrap();

        for command in ["edit.undo", "edit.redo"] {
            app.run(command, json!({})).unwrap();

            assert_eq!(draw(&mut app), Some(initial), "{command}");
        }

        store.hold(false);
        app.run("graph.node.add", json!({"def":"uniform"})).unwrap();
        let reused = app.session.selection[0];
        assert!(draw_node(&mut app, reused).is_some());
        app.run("edit.undo", json!({})).unwrap();
        app.run("graph.node.add", json!({"def":"uniform","params":{"color":[0.0,0.0,1.0,1.0]}})).unwrap();
        assert_eq!(app.session.selection, [reused]);
        store.hold(true);

        assert!(draw(&mut app).is_some());
        assert!(draw_node(&mut app, reused).is_none());
        store.hold(false);
        app.run("graph.duplicate", json!({})).unwrap();
        app.run("graph.node.param", json!({"id":id,"param":"color","value":[1.0,0.0,0.0,1.0]})).unwrap();
        app.run("graph.delete", json!({"graph":0})).unwrap();
        app.run("graph.rename", json!({"name":name})).unwrap();
        store.hold(true);

        assert!(draw(&mut app).is_none(), "the deleted graph must not supply the replacement picture");

        store.hold(false);

        assert!(draw(&mut app).is_some());
        let mut replacement = app.session.pkg.clone();
        replacement.graphs[0].node_mut(id).unwrap().params.insert("color".into(), Value::Color([0.0, 0.0, 1.0, 1.0]));
        materialcraft_engine::file_cmds::replace_package(&mut app.session, replacement, None);
        store.hold(true);

        assert!(draw(&mut app).is_none(), "a reloaded package must not show discarded edits");

        store.hold(false);
        assert!(draw(&mut app).is_some());

        // Reuse the original path and local node id before the moved graph gives up its index
        app.run("folder.create", json!({"name":"Archive"})).unwrap();
        app.run("explorer.move", json!({"graph":0,"parent":"Archive"})).unwrap();
        app.run("file.new", json!({"name":name,"template":"empty","size":64})).unwrap();
        app.run("graph.node.add", json!({"def":"uniform"})).unwrap();
        assert_eq!(app.session.selection, [id]);
        app.run("graph.delete", json!({"graph":0})).unwrap();
        assert_eq!(app.session.graph().unwrap().sbs_path(), name);
        store.hold(true);

        assert!(draw(&mut app).is_none(), "a moved graph must not supply the replacement picture");
    }

    #[test]
    fn node_format_omits_empty_values_and_failed_image_fallbacks() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let text = json!({"def": "input_value", "params": {"default": {"t": "text", "v": ""}}});
        let empty = NodeId(app.run("graph.node.add", text).unwrap()["id"].as_u64().unwrap());
        let image = NodeId(app.run("graph.node.add", json!({"def": "uniform"})).unwrap()["id"].as_u64().unwrap());
        app.session.cook();
        let topology = crate::graph::canvas_topology::CanvasTopology::new(&app, app.session.graph().unwrap());
        let card = |app: &MaterialCraftApp, id| MaterialKind::new(app, id, &topology.cards[topology.rows[&id]], true);

        assert!(app.session.cooked.nodes[&empty].outputs[0].is_value());
        assert!(card(&app, empty).footer().is_none());
        let result = &app.session.cooked.nodes[&image];
        let ([w, h], _) = result.outputs[0].image_info().unwrap();
        let bits = result.output_base(0).unwrap().format.bits();
        assert_eq!(card(&app, image).footer().unwrap().text, format!("{w}x{h} - C{bits}"));
        let hint = card(&app, image).tooltip().unwrap();
        assert!(hint.starts_with(card(&app, image).title()));

        // Timings remain available independently of an image format.
        app.ui.prefs.display_timings = true;
        assert!(card(&app, empty).footer().unwrap().text.ends_with(" ms"));
        app.ui.prefs.display_timings = false;

        // Simulate a failed cook retaining an earlier image or scalar
        app.session.cooked.nodes.get_mut(&empty).unwrap().outputs = Arc::new(vec![NodeOutput::Value(materialcraft_engine::core::Value::Float(1.0))]);
        for id in [image, empty] {
            app.session.cooked.nodes.get_mut(&id).unwrap().error = Some("Cook failed".into());
            let failed = card(&app, id);
            assert!(failed.footer().is_none() && failed.value().is_none());
            assert_eq!(failed.tooltip().as_deref(), Some("Cook failed"));
        }

        // A successful recook replaces the warning without touching authored data
        for id in [image, empty] {
            app.session.cooked.nodes.get_mut(&id).unwrap().error = None;
        }
        assert_eq!(card(&app, image).tooltip().as_deref(), Some(hint.as_str()));
        assert!(card(&app, image).footer().is_some());
        assert!(card(&app, empty).value().is_some());
    }
}

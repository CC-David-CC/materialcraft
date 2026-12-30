use super::{NodePalette, NodeType};
use craft_behavior::IconId;
use craft_i18n::Direction;
use craft_ui::{
    primitives::{Draw, Glyph, IconSpec, PaintShape, paint_icon},
    style::{StyleCx, UiTokens, rgba_color},
};
use egui::{Color32, CornerRadius, Painter, Rect};

/// The toolbar's coloured node square and glyph fitted to a menu or list's leading icon slot.
#[derive(craft_ui::contract::MemoProps)]
pub(crate) struct NodeBadge {
    glyph: Option<IconId>,
    routing_dot: Option<IconSpec<'static>>,
    tone: Color32,
    ink: Color32,
}

impl NodeBadge {
    pub(super) fn new(node: NodeType<'_>, palette: &NodePalette, cx: &StyleCx<'_>) -> Self {
        let tone = palette.tone(node);
        let ink = palette.swatch_ink(tone, cx);

        // Each vector includes its optical margins. Give it the entire leading slot.
        let glyph = node.icon();
        let routing_dot = glyph.as_ref().filter(|_| node.is_routing_dot()).map(|id| Self::dot_icon(id.clone(), palette, cx));
        Self { glyph, routing_dot, tone: rgba_color(tone), ink: rgba_color(ink) }
    }

    /// Routing dots have no coloured square, so contrast them against the panel itself.
    pub(super) fn dot_icon(id: IconId, palette: &NodePalette, cx: &StyleCx<'_>) -> IconSpec<'static> {
        let icon = IconSpec::svg(id);
        if crate::appearance::is_graphite_style(cx) { icon.data_color(rgba_color(palette.swatch_ink(cx.tokens.color.surface.panel, cx)).into()) } else { icon }
    }

    pub(super) fn icon(&self) -> IconSpec<'_> {
        match &self.routing_dot {
            Some(icon) => icon.clone(),
            None => IconSpec::glyph(self),
        }
    }
}

impl Glyph for NodeBadge {
    fn directional(&self) -> bool {
        true
    }

    fn paint(&self, painter: &Painter, tokens: &UiTokens, rect: Rect, _color: Color32, mirrored: bool) {
        painter.rect_filled(rect, 0.0, self.tone);
        if let Some(glyph) = &self.glyph {
            let direction = if mirrored { Direction::Rtl } else { Direction::Ltr };
            let icon = IconSpec::svg(glyph.clone()).data_color(self.ink.into());
            paint_icon(painter, tokens, direction, rect, &icon);
        }
    }

    fn paint_draw(&self, draw: &Draw<'_>, rect: Rect, _color: Color32, _mirrored: bool) {
        draw.data_fill(&PaintShape::Rect(rect, CornerRadius::ZERO), self.tone.into());
        if let Some(glyph) = &self.glyph {
            draw.data_icon(rect, &IconSpec::svg(glyph.clone()), self.ink.into());
        }
    }
}

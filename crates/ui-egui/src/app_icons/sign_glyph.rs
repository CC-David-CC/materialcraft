use craft_behavior::IconId;
use craft_ui::primitives::{Glyph, IconSpec};
use craft_ui::runtime::env::Env;
use craft_ui::style::UiTokens;
use egui::emath::GuiRounding as _;
use egui::{Color32, Painter, Rect, Ui, vec2};

/// Draw signs at the final display scale so small SVG strokes cannot blur across pixels.
#[derive(craft_ui::contract::MemoProps)]
enum SignGlyph {
    Add,
    ZoomIn,
    ZoomOut,
}

impl Glyph for SignGlyph {
    fn paint(&self, painter: &Painter, tokens: &UiTokens, rect: Rect, ink: Color32, _: bool) {
        let scale = painter.pixels_per_point();
        let center = rect.center().round_to_pixels(scale);
        let side = tokens.size.icon.lg;
        let thickness = tokens.stroke.thick;
        let span = if matches!(self, Self::Add) {
            // A bare plus has room for one more stroke across its width
            side * 0.5 + thickness
        } else {
            let edge = tokens.stroke.medium;
            painter.circle_stroke(center, (side - edge) * 0.5, egui::Stroke::new(edge, ink));
            side * 0.5
        };
        let bar = |size| Rect::from_center_size(center, size).round_to_pixels(scale);
        painter.rect_filled(bar(vec2(span, thickness)), 0, ink);
        if !matches!(self, Self::ZoomOut) {
            painter.rect_filled(bar(vec2(thickness, span)), 0, ink);
        }
    }
}

pub(crate) fn add_icon(ui: &Ui, fallback: &'static str) -> IconSpec<'static> {
    if crate::appearance::is_graphite(&Env::of(ui)) { IconSpec::glyph(&SignGlyph::Add) } else { IconSpec::svg(IconId::new(fallback)) }
}

pub(crate) fn zoom_icon(ui: &Ui, plus: bool) -> IconSpec<'static> {
    if crate::appearance::is_graphite(&Env::of(ui)) {
        IconSpec::glyph(if plus { &SignGlyph::ZoomIn } else { &SignGlyph::ZoomOut })
    } else {
        IconSpec::svg(IconId::new(if plus { "plus-circle" } else { "minus-circle" }))
    }
}

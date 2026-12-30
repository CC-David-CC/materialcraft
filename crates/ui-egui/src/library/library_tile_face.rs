//! Resource tiles in the Library, including compact rows with a name beside the picture.

use craft_behavior::IconId;
use craft_theme::Mix as _;
use craft_ui::primitives::{CachedTexture, Checker, ContentPainterCx, IconSpec, PaintShape, TextRun, Wrap, fit_rect};
use craft_ui::style::{DataColor, TypeRole, rgba_color};
use egui::emath::GuiRounding as _;
use egui::{CornerRadius, Rect, pos2, vec2};

/// The width of the stripe along a cell's start edge.
const STRIPE: f32 = 2.0;

/// The room between the stripe and the picture, and between the picture and the name.
const GAP: f32 = 5.0;

/// The room above and below the picture of a two-line cell.
const INSET: f32 = 2.0;

/// Leave a margin on each side so a fallback glyph fits inside the thumbnail.
const GLYPH_MARGIN_FRACTION: f32 = 0.15;

/// What a Small or Tiny cell paints beside its picture.
pub(super) struct LibraryTileFace {
    /// The entry's name.
    pub(super) name: String,
    /// The lines the name may take before it is cut: two in Small, one in Tiny.
    pub(super) lines: u8,
    /// Category stripe in themes that use one.
    pub(super) hue: Option<DataColor>,
    /// The glyph shown when the entry has no picture.
    pub(super) icon: IconId,
    pub(super) dimmed: bool,
    pub(super) selection: f32,
}

/// Paint the thumbnail or icon in a square and centre the name in the remaining room.
pub(super) fn paint(cx: &ContentPainterCx, rect: Rect, face: &LibraryTileFace, picture: Option<super::ThumbPainter>) {
    let side = rect.height();
    let start = if let Some(hue) = face.hue {
        let stripe = Rect::from_min_size(rect.min, vec2(STRIPE, side));
        cx.with_draw(|draw| draw.data_fill(&PaintShape::Rect(stripe, CornerRadius::ZERO), hue));
        stripe.right()
    } else {
        rect.left()
    };
    let inset = if face.lines > 1 {
        INSET
    } else if face.hue.is_none() {
        ((side - super::TINY_PICTURE_POINTS) * 0.5).max(0.0)
    } else {
        0.0
    };
    let square = Rect::from_min_size(pos2(start + GAP, rect.top() + inset), vec2(side - 2.0 * inset, side - 2.0 * inset));

    match picture {
        Some(paint) => paint(cx, square),
        None if face.hue.is_none() => glyph(cx, square, face.icon.clone()),
        None => cx.with_draw(|draw| draw.icon(square.shrink(side * GLYPH_MARGIN_FRACTION), &IconSpec::svg(face.icon.clone()))),
    }
    if face.hue.is_none() && face.dimmed {
        dim_picture(cx, square);
    }

    let room = Rect::from_min_max(pos2(square.right() + GAP, rect.top()), rect.max);
    if room.width() <= 0.0 {
        return;
    }

    let wrap = if face.lines > 1 { Wrap::Clamp(face.lines) } else { Wrap::Elide };
    let run = TextRun::new(face.name.as_str()).role(TypeRole::Label).wrap(wrap);
    let run = if face.hue.is_none() {
        let style = cx.style_cx();
        let text = &style.tokens.color.text;
        run.color(style.color(text.normal).mix(style.color(text.on_selected), face.selection))
    } else {
        run
    };
    cx.with_draw(|draw| {
        let layout = draw.layout(&run, room.width());
        let top = room.center().y - layout.size().y / 2.0;
        draw.galley(pos2(room.left(), top), &layout);
    });
}

const TILE_RADIUS: u8 = 7;

/// Keep source alpha over the template surface. Library previews show transparency with a checker.
pub(crate) fn picture(cx: &ContentPainterCx, rect: Rect, texture: CachedTexture, checker: Option<&Checker>) {
    let target = fit_rect(rect, texture.size_vec2()).round_to_pixels(cx.painter.pixels_per_point());
    if let Some(checker) = checker {
        cx.checker_with(checker, target, CornerRadius::same(TILE_RADIUS));
    }
    cx.picture(texture.id, target, texture.uv(), f32::from(TILE_RADIUS));
}

fn icon_surface(cx: &ContentPainterCx, rect: Rect) {
    cx.painter.rect_filled(rect, CornerRadius::same(TILE_RADIUS), rgba_color(cx.style_cx().tokens.color.surface.raised));
}

fn picture_veil(colors: &craft_theme::ColorTokens) -> egui::Color32 {
    const VEIL: f32 = 0.45;
    rgba_color(colors.surface.scrim.faded(VEIL))
}

/// The gray behind subdued Library icons, with no dimming of the template art or caption.
pub(crate) fn template_fill(colors: &craft_theme::ColorTokens) -> egui::Color32 {
    rgba_color(colors.surface.raised).blend(picture_veil(colors))
}

pub(super) fn glyph(cx: &ContentPainterCx, rect: Rect, icon: IconId) {
    icon_surface(cx, rect);
    icon_art(cx, rect, icon);
}

pub(crate) fn icon_art(cx: &ContentPainterCx, rect: Rect, icon: IconId) {
    let side = cx.style_cx().tokens.size.control.sm.min(rect.size().min_elem() * (1.0 - 2.0 * GLYPH_MARGIN_FRACTION));
    let glyph = Rect::from_center_size(rect.center(), egui::Vec2::splat(side));
    cx.with_draw(|draw| draw.icon(glyph, &IconSpec::svg(icon)));
}

/// Match the kit's dimmed thumbnail, keeping the name, hover fill and border outside the veil.
pub(super) fn dim_picture(cx: &ContentPainterCx, rect: Rect) {
    cx.painter.rect_filled(rect, CornerRadius::same(TILE_RADIUS), picture_veil(&cx.style_cx().tokens.color));
}

pub(super) fn square(cx: &ContentPainterCx, rect: Rect, texture: Option<CachedTexture>, icon: IconId, compact: bool, dimmed: bool) {
    let target = if compact { rect.shrink(INSET) } else { rect };
    if let Some(texture) = texture {
        picture(cx, target, texture, Some(&Checker::new()));
    } else {
        glyph(cx, target, icon);
    }
    if dimmed {
        dim_picture(cx, target);
    }
}

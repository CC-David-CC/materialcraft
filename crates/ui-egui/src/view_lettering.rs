//! Lettering over the 2D and 3D pictures.

use craft_theme::TypeStyle;
use craft_ui::fonts::FontRef;
use craft_ui::primitives::{ContentPainterCx, DocRun, DocText, HAlign};
use craft_ui::style::DataColor;
use egui::{Align2, Color32, Pos2, Shape, vec2};

use crate::data_colors::{ViewportInk, color32};

/// Centre wrapped notices inside the visible viewport. Never paint part of a line in a collapsed panel.
pub(crate) fn notices(painter: &ContentPainterCx<'_>, ink: &ViewportInk, notices: &[(&str, TypeStyle, Option<&str>)], margin: f32) {
    let bounds = painter.painter.clip_rect();
    let width = bounds.width() - margin * 2.0;
    if width <= 0.0 || !bounds.is_positive() {
        return;
    }

    let color = color32(ink.text);
    let mut top = bounds.top();
    for &(text, style, compact) in notices {
        let layout = |text: &str| {
            let runs = [DocRun::new(text, FontRef::proportional(), style.size, DataColor::new(color))];
            let mut doc = DocText::new(&runs);
            doc.wrap = Some(width);
            doc.align = HAlign::Center;
            painter.layout(&doc).galley
        };
        let mut galley = layout(text);
        if top + galley.size().y > bounds.bottom()
            && let Some(short) = compact
        {
            galley = layout(short);
        }
        let size = galley.size();
        if top + size.y > bounds.bottom() || size.x > bounds.width() {
            break;
        }

        if top == bounds.top() {
            top += margin.min((bounds.height() - size.y) / 2.0);
        }
        let at = egui::pos2(bounds.center().x - size.x / 2.0, top);
        painter.data_shapes([Shape::galley(at, galley, color)]);
        top += size.y.max(style.line_height);
    }
}

/// Writes `text` at `at` in `style` and `ink.text`, with a one-point shadow copy first when `shadow`: the one path
/// for lettering over both pictures.
pub(crate) fn write(painter: &ContentPainterCx<'_>, ink: &ViewportInk, at: Pos2, anchor: Align2, text: &str, style: TypeStyle, shadow: bool) {
    let lay = |color: Color32| {
        let runs = [DocRun::new(text, FontRef::proportional(), style.size, DataColor::new(color))];
        painter.layout(&DocText::new(&runs)).galley
    };

    let letters = color32(ink.text);
    let galley = lay(letters);
    let min = anchor.anchor_size(at, galley.size()).min;
    let mut shapes = Vec::with_capacity(2);
    if shadow {
        let dark = color32(ink.text_shadow);
        shapes.push(Shape::galley(min + vec2(1.0, 1.0), lay(dark), dark));
    }
    shapes.push(Shape::galley(min, galley, letters));
    painter.data_shapes(shapes);
}

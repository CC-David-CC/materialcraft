//! What a function node shows in its body: the symbol of its operation

use craft_behavior::IconId;
use craft_i18n::Direction;
use craft_ui::primitives::{Glyph, IconSpec, paint_icon};
use craft_ui::style::UiTokens;
use egui::emath::{GuiRounding as _, TSTransform};
use egui::{Color32, Painter, Rect, Vec2};
use egui_phosphor::regular as icon;

/// A function symbol such as the Dot product's letters is an SVG. Craft keys
/// its raster by the size passed to the painter, before egui zooms the graph.
#[derive(craft_ui::contract::MemoProps)]
pub(super) struct OperationGlyph(pub(super) IconId);

impl Glyph for OperationGlyph {
    fn directional(&self) -> bool {
        true
    }

    fn paint(&self, painter: &Painter, tokens: &UiTokens, rect: Rect, color: Color32, mirrored: bool) {
        let ctx = painter.ctx();
        let layer = painter.layer_id();
        let screen = ctx.layer_transform_to_global(layer).unwrap_or(TSTransform::IDENTITY);
        let square = screen * rect;
        let pixels = painter.pixels_per_point();
        if !square.is_finite() || square.width() * pixels < 0.5 {
            return;
        }

        // Round the size independently of the origin. Panning by a fraction
        // of a pixel should keep the same raster in the Craft icon atlas.
        let size = Vec2::splat((square.width() * pixels).round() / pixels);
        let at = (square.center() - size * 0.5).round_to_pixels(pixels);
        let mut projected = painter.clone();
        projected.set_clip_rect(screen * painter.clip_rect());
        let start = ctx.graphics_mut(|layers| layers.entry(layer).next_idx());
        let direction = if mirrored { Direction::Rtl } else { Direction::Ltr };
        let icon = IconSpec::svg(self.0.clone()).data_color(color.into());
        paint_icon(&projected, tokens, direction, Rect::from_min_size(at, size), &icon);

        // Return just this icon and its clip to graph coordinates. The layer
        // transform puts it back on the device pixel grid alongside the card.
        ctx.graphics_mut(|layers| {
            let list = layers.entry(layer);
            list.transform_range(start, list.next_idx(), screen.inverse());
        });
    }
}

/// The sign or short word that stands for `operation` on its node
pub(super) fn symbol(operation: &str) -> &'static str {
    match operation {
        "add" => "+",
        "sub" => "\u{2212}",
        "mul" => "\u{d7}",
        "mulscalar" => "k\u{d7}",
        "div" => "\u{f7}",
        "neg" => "\u{2212}a",
        "mod" => icon::PERCENT,
        "dot" => "a\u{b7}b",
        "and" => "AND",
        "or" => "OR",
        "not" => "NOT",
        "eq" => icon::EQUALS,
        "noteq" => icon::NOT_EQUALS,
        "gt" => icon::GREATER_THAN,
        "gteq" => icon::GREATER_THAN_OR_EQUAL,
        "lr" => icon::LESS_THAN,
        "lreq" => icon::LESS_THAN_OR_EQUAL,
        "abs" => "|x|",
        "floor" => "floor",
        "ceil" => "ceil",
        "cos" => "cos",
        "sin" => "sin",
        "tan" => "tan",
        "atan2" => "atan2",
        "cartesian" => "polar",
        "sqrt" => icon::RADICAL,
        "log" => "log",
        "exp" => "exp",
        "log2" => "log2",
        "pow2" => "2^x",
        "pow" => "a^b",
        "lerp" => "lerp",
        "min" => "min",
        "max" => "max",
        "rand" => icon::DICE_FIVE,
        "sequence" => icon::LIST_NUMBERS,
        "ifelse" => "if",
        "while" => icon::REPEAT,
        "vector2" | "ivector2" => "xy",
        "vector3" | "ivector3" => "xyz",
        "vector4" | "ivector4" => "xyzw",
        "tofloat" => "float",
        "tofloat2" => "float2",
        "tofloat3" => "float3",
        "tofloat4" => "float4",
        "toint1" => "int",
        "toint2" => "int2",
        "toint3" => "int3",
        "toint4" => "int4",
        "samplelum" => icon::EYEDROPPER,
        "samplecol" => icon::EYEDROPPER_SAMPLE,
        _ => icon::FUNCTION,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_engine::nodes::function::{FUNCTIONS, default_value};

    #[test]
    fn zoomed_dot_product_keeps_one_texel_per_screen_pixel() {
        let ctx = egui::Context::default();
        crate::MaterialCraftApp::install_headless_runtime(&ctx, None).unwrap();
        let glyph = OperationGlyph(IconId::new(crate::app_icons::operation("dot").unwrap()));
        let layer = egui::LayerId::new(egui::Order::Debug, egui::Id::unique("function preview"));
        let screen = TSTransform::new(egui::vec2(1.4, 2.7), 2.75);
        let rect = Rect::from_center_size(egui::pos2(60.0, 80.0), Vec2::splat(20.0));
        let mut frame = ctx.run_ui(Default::default(), |ui| {
            ctx.set_transform_layer(layer, screen);
            let env = craft_ui::runtime::env::Env::of(ui);
            paint_icon(&ctx.layer_painter(layer), &env.tokens, env.direction, rect, &IconSpec::glyph(&glyph));
        });
        // Inspect the mesh and atlas dimensions without uploading a frame to the GPU.
        frame.textures_delta.clear();
        let mesh = frame
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.calc_bounds().contains(screen * rect.center()) => Some(mesh),
                _ => None,
            })
            .expect("Dot product glyph over the zoomed node");
        let width = ctx.tex_manager().read().meta(mesh.texture_id).unwrap().size[0];
        let uv = Rect::from_points(&mesh.vertices.iter().map(|v| v.uv).collect::<Vec<_>>());
        let pixels = mesh.calc_bounds().width() * ctx.pixels_per_point();
        assert!((pixels - uv.width() * width as f32).abs() < 0.01, "the zoom would stretch the glyph texture");
        let origin = mesh.calc_bounds().min;
        assert!(origin.distance(origin.round_to_pixels(ctx.pixels_per_point())) < 0.01);
    }

    #[test]
    fn every_operation_without_a_value_has_its_own_symbol() {
        for definition in FUNCTIONS {
            if definition.id == "passthrough" || default_value(definition.id).is_some() {
                continue;
            }

            assert_ne!(symbol(definition.id), icon::FUNCTION, "{} has no symbol", definition.id);
        }
    }
}

//! Pixel reduction for the small, square graph node faces.

use craft_behavior::PixelSize;
use craft_ui::primitives::thumb_image;
use egui::{Color32, ColorImage};
use materialcraft_engine::image::Image;

use crate::graph_pixels::stored_byte;

/// The card stretches its texture at paint time. A small source needs only its own texels.
pub(super) fn native_size(image: &Image) -> ColorImage {
    let size = [image.width() as usize, image.height() as usize];
    let mut pixels = Vec::with_capacity(size[0] * size[1]);
    for y in 0..image.height() {
        for x in 0..image.width() {
            let [r, g, b, a] = image.get(i64::from(x), i64::from(y), false).map(stored_byte);
            pixels.push(Color32::from_rgba_unmultiplied(r, g, b, a));
        }
    }
    ColorImage::new(size, pixels)
}

/// The graph image in its stored display space, stretched to a square face.
pub fn color_image(image: &Image, side: u32) -> ColorImage {
    let (side, _) = materialcraft_engine::image::clamp_size(side, side);
    let (width, height) = (image.width(), image.height());
    // Magnification uses the same wrapped bilinear samples as the graph preview
    if width.min(height) < side && width.max(height) < side.saturating_mul(2) {
        let scale = 1.0 / side as f32;
        return thumb_image(PixelSize::new(side, side), side, |x, y| image.sample((x as f32 + 0.5) * scale, (y as f32 + 0.5) * scale, true).map(stored_byte));
    }
    reduce(image, [side; 2], &|| false).unwrap_or_default()
}

pub(super) fn render(image: &Image, side: u32, cancelled: &(dyn Fn() -> bool + Sync)) -> Option<ColorImage> {
    reduce(image, [image.width().min(side), image.height().min(side)], cancelled)
}

fn reduce(image: &Image, size: [u32; 2], cancelled: &(dyn Fn() -> bool + Sync)) -> Option<ColorImage> {
    let pixels = materialcraft_engine::nodes::thumbnail::rgba8(image, size, cancelled)?;
    Some(ColorImage::from_rgba_unmultiplied(size.map(|n| n as usize), &pixels))
}

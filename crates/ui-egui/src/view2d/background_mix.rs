use std::cell::OnceCell;
use std::sync::Arc;

use materialcraft_engine::image::Image;

/// The background that contributed to the last displayed picture
pub(super) struct BackgroundMix {
    pub(super) image: Arc<Image>,
    pub(super) share: u32,
    pub(super) black_backdrop: bool,
    display: OnceCell<Vec<u8>>,
}

impl BackgroundMix {
    /// Host tiles and captures share the conversion for the active image
    pub(super) fn new(image: Arc<Image>, share: u32, black_backdrop: bool) -> Self {
        Self { image, share, black_backdrop, display: OnceCell::new() }
    }

    pub(super) fn display_pixels(&self) -> &[u8] {
        self.display.get_or_init(|| self.image.to_rgba8_display())
    }

    /// Composite at the displayed extent, with straight alpha for PNG or premultiplied alpha for the clipboard
    pub(super) fn pixels(&self, source_size: [u32; 2], size: [u32; 2], pixels: &[u8], premultiplied: bool, straight: bool) -> Option<Vec<u8>> {
        let bytes = |[width, height]: [u32; 2]| usize::try_from(u64::from(width).checked_mul(u64::from(height))?.checked_mul(4)?).ok();
        if source_size.contains(&0) || size.contains(&0) || bytes(source_size)? != pixels.len() {
            return None;
        }

        let backdrop = if self.black_backdrop { super::image_source::Backdrop::Black } else { super::image_source::Backdrop::Clear };
        let source = super::image_source::ImageSource::new(source_size, pixels, premultiplied, backdrop, craft_ui::primitives::Revision::new(0))
            .resized(size)
            .mixed_with(Some(self));

        let mut output = Vec::with_capacity(bytes(size)?);
        for y in 0..size[1] {
            for x in 0..size[0] {
                let [r, g, b, a] = source.texel(x, y).map(|channel| channel as u8);
                let color = egui::Color32::from_rgba_premultiplied(r, g, b, a);
                output.extend_from_slice(&if straight { color.to_srgba_unmultiplied() } else { color.to_array() });
            }
        }

        Some(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_ui::canvas::{PixelRect, RasterSource};
    use craft_ui::primitives::Revision;
    use materialcraft_engine::image::Kind;

    #[test]
    fn the_composite_uses_the_display_grid_and_preserves_alpha() {
        let foreground = [255, 0, 0, 128, 0, 255, 0, 255];
        let background = Arc::new(Image::generate(3, 2, Kind::Color, |x, y| [x as f32 / 2.0, y as f32, 0.5, 1.0]));
        let source_size = [2, 1];
        let size = [5, 3];

        for black_backdrop in [false, true] {
            let backdrop = if black_backdrop { super::super::image_source::Backdrop::Black } else { super::super::image_source::Backdrop::Clear };
            let mix = BackgroundMix::new(Arc::clone(&background), 500, black_backdrop);
            let source =
                super::super::image_source::ImageSource::new(source_size, &foreground, false, backdrop, Revision::new(0)).resized(size).mixed_with(Some(&mix));
            let mut expected = egui::ColorImage::filled(size.map(|side| side as usize), egui::Color32::TRANSPARENT);
            source.read(PixelRect::of_size(source.size()), 1, &mut expected);

            let copied = mix.pixels(source_size, size, &foreground, false, false).unwrap();
            let screenshot = mix.pixels(source_size, size, &foreground, false, true).unwrap();

            assert_eq!(copied, expected.pixels.iter().flat_map(|pixel| pixel.to_array()).collect::<Vec<_>>());
            assert_eq!(screenshot, expected.pixels.iter().flat_map(|pixel| pixel.to_srgba_unmultiplied()).collect::<Vec<_>>());
            assert!(mix.pixels(source_size, size, &foreground[..4], false, false).is_none());
        }
    }
}

//! The 2D view's picture as the raster display reads it: the shown image's display pixels over what shows through
//! their transparency.

use craft_behavior::PixelSize;
use craft_ui::canvas::{PixelRect, RasterSource};
use craft_ui::primitives::Revision;
use egui::{Color32, ColorImage};

use super::background_mix::BackgroundMix;

/// Shares use the same thousandths as the device shader
pub(super) const MIX_ONE: u32 = 1000;

/// What lies under the image's transparent pixels in the texels themselves.
pub(super) enum Backdrop {
    /// Nothing: the texels keep their alpha, and the canvas (or the display's checkerboard) shows through.
    Clear,
    /// Opaque black.
    Black,
}

/// The shown image's display pixels (8-bit RGBA, as the view's settings show them) of a `width` by `height` image.
pub(super) struct ImageSource<'a> {
    source: [u32; 2],
    width: u32,
    height: u32,
    pixels: &'a [u8],
    /// The pixels already carry their colour multiplied by their alpha.
    premultiplied: bool,
    backdrop: Backdrop,
    mixed: Option<&'a BackgroundMix>,
    revision: Revision,
}

impl<'a> ImageSource<'a> {
    /// The source of `pixels` with `backdrop` under them, at `revision`.
    pub(super) fn new(size: [u32; 2], pixels: &'a [u8], premultiplied: bool, backdrop: Backdrop, revision: Revision) -> Self {
        ImageSource { source: size, width: size[0], height: size[1], pixels, premultiplied, backdrop, mixed: None, revision }
    }

    /// Cross-fade with the background of the displayed frame
    pub(super) fn mixed_with(mut self, background: Option<&'a BackgroundMix>) -> Self {
        self.mixed = background.filter(|mix| mix.share > 0);
        self
    }

    /// A different sampling grid changes the contents of detail tiles at the same coordinates
    pub(super) fn resized(mut self, size: [u32; 2]) -> Self {
        if self.source != size {
            [self.width, self.height] = size;
            self.revision = Revision::of(&(self.revision, size));
        }

        self
    }

    /// The premultiplied colour of the image pixel `(x, y)` over the backdrop, cross-faded with the background.
    pub(super) fn texel(&self, x: u32, y: u32) -> [u32; 4] {
        let Some(mix) = self.mixed else { return self.picture_texel(x, y) };
        let [r, g, b] = self.background_at(mix, x, y);
        let under = [r, g, b, 255];
        if mix.share >= MIX_ONE {
            return under;
        }

        let picture = self.picture_texel(x, y);
        std::array::from_fn(|channel| (picture[channel] * (MIX_ONE - mix.share) + under[channel] * mix.share + MIX_ONE / 2) / MIX_ONE)
    }

    /// The premultiplied colour of the image pixel `(x, y)` over the backdrop.
    fn picture_texel(&self, x: u32, y: u32) -> [u32; 4] {
        let [sx, sy] = if self.source == [self.width, self.height] {
            [x, y]
        } else {
            [super::display::source_pixel(x, self.source[0], self.width), super::display::source_pixel(y, self.source[1], self.height)]
        };
        let at = (sy as usize * self.source[0] as usize + sx as usize) * 4;
        let Some(&[r, g, b, a]) = self.pixels.get(at..at + 4) else { return [0; 4] };
        if a == u8::MAX {
            return [r, g, b, a].map(u32::from);
        }

        self.color([r, g, b, a]).to_array().map(u32::from)
    }

    fn color(&self, [r, g, b, a]: [u8; 4]) -> Color32 {
        let [r, g, b] = if self.premultiplied { [r, g, b] } else { [r, g, b].map(|channel| premultiply(channel, a) as u8) };
        let alpha = match self.backdrop {
            Backdrop::Clear => a,
            Backdrop::Black => u8::MAX,
        };
        Color32::from_rgba_premultiplied(r, g, b, alpha)
    }

    /// The background image's premultiplied colour (over black) under the image pixel `(x, y)`: the background is
    /// stretched over the whole image.
    fn background_at(&self, mix: &BackgroundMix, x: u32, y: u32) -> [u32; 3] {
        let (width, height) = (mix.image.width(), mix.image.height());
        if width == 0 || height == 0 || self.width == 0 || self.height == 0 {
            return [0; 3];
        }

        let pixels = mix.display_pixels();
        let bx = (u64::from(x) * u64::from(width) / u64::from(self.width)).min(u64::from(width - 1));
        let by = (u64::from(y) * u64::from(height) / u64::from(self.height)).min(u64::from(height - 1));
        let at = ((by * u64::from(width) + bx) * 4) as usize;
        match pixels.get(at..at + 4) {
            Some(&[r, g, b, a]) => [r, g, b].map(|c| premultiply(c, a)),
            _ => [0; 3],
        }
    }
}

/// `channel` multiplied by `alpha`, both 8-bit.
fn premultiply(channel: u8, alpha: u8) -> u32 {
    (u32::from(channel) * u32::from(alpha) + 127) / 255
}

impl RasterSource for ImageSource<'_> {
    fn size(&self) -> PixelSize {
        PixelSize::new(self.width, self.height)
    }

    fn revision(&self) -> Revision {
        self.revision
    }

    fn damage(&self, _since: Revision) -> Option<PixelRect> {
        None
    }

    /// Each texel is the mean of the `factor` by `factor` image pixels it covers; past the image it is transparent.
    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        let factor = factor.max(1) as i32;
        let [columns, rows] = out.size;
        let (width, height) = (self.width as i32, self.height as i32);

        // The ordinary full-resolution upload reads one stored pixel per texel
        if factor == 1
            && columns > 0
            && region == region.intersect(&PixelRect::of_size(self.size()))
            && out.size == [region.width() as usize, region.height() as usize]
        {
            // Read native rows directly so the inner loop can convert several pixels at once
            let stride = self.width as usize;
            if self.mixed.is_none() && self.source == [self.width, self.height] && stride > 0 && self.pixels.len() / 4 / stride == self.height as usize {
                let input = self.pixels.as_chunks::<4>().0.chunks_exact(stride).skip(region.y0 as usize);
                for (source, row) in input.zip(out.pixels.chunks_mut(columns)) {
                    for (&pixel, destination) in source[region.x0 as usize..].iter().zip(row) {
                        *destination = self.color(pixel);
                    }
                }
                return;
            }

            for (y, row) in out.pixels.chunks_mut(columns).enumerate() {
                for (x, destination) in row.iter_mut().enumerate() {
                    let [r, g, b, a] = self.texel(region.x0 as u32 + x as u32, region.y0 as u32 + y as u32).map(|channel| channel as u8);
                    *destination = Color32::from_rgba_premultiplied(r, g, b, a);
                }
            }
            return;
        }

        for row in 0..rows {
            for column in 0..columns {
                let x0 = region.x0 + column as i32 * factor;
                let y0 = region.y0 + row as i32 * factor;
                let (xs, ys) = (x0.max(0)..(x0 + factor).min(region.x1).min(width), y0.max(0)..(y0 + factor).min(region.y1).min(height));
                let mut sum = [0u64; 4];
                let mut count = 0u64;
                for y in ys {
                    for x in xs.clone() {
                        let texel = self.texel(x as u32, y as u32);
                        for (total, value) in sum.iter_mut().zip(texel) {
                            *total += u64::from(value);
                        }
                        count += 1;
                    }
                }
                let color = if count == 0 {
                    Color32::TRANSPARENT
                } else {
                    let [r, g, b, a] = sum.map(|total| ((total + count / 2) / count).min(255) as u8);
                    Color32::from_rgba_premultiplied(r, g, b, a)
                };
                if let Some(slot) = out.pixels.get_mut(row * columns + column) {
                    *slot = color;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_engine::image::Image;

    #[test]
    fn the_detail_tile_revision_follows_the_grid_it_samples() {
        let pixels = [255, 0, 0, 255, 0, 0, 255, 255];
        let source = || ImageSource::new([2, 1], &pixels, false, Backdrop::Clear, Revision::new(17));
        let narrow = source().resized([4, 1]);
        let wide = source().resized([8, 1]);

        assert_ne!(narrow.texel(2, 0), wide.texel(2, 0));
        assert_ne!(narrow.revision(), wide.revision());
        assert_eq!(source().revision(), source().resized([2, 1]).revision());
    }

    #[test]
    fn native_tiles_preserve_premultiplied_colors_and_both_offsets() {
        let pixels = [[0; 4], [0; 4], [0; 4], [5, 10, 15, 16], [0; 4], [20, 30, 40, 64]];
        for black in [false, true] {
            let backdrop = if black { Backdrop::Black } else { Backdrop::Clear };
            let source = ImageSource::new([2, 3], pixels.as_flattened(), true, backdrop, Revision::new(1));
            let mut tile = ColorImage::filled([1, 2], Color32::TRANSPARENT);

            source.read(PixelRect::new(1, 1, 2, 3), 1, &mut tile);

            let expected = [pixels[3], pixels[5]].map(|[r, g, b, a]| Color32::from_rgba_premultiplied(r, g, b, if black { u8::MAX } else { a }));
            assert_eq!(tile.pixels, expected);
        }
    }

    #[test]
    fn full_resolution_uploads_match_the_clipped_read_on_the_same_source_pixels() {
        let pixels = [255, 0, 0, 255, 90, 60, 20, 128, 30, 90, 80, 255, 10, 20, 30, 0];
        let image = Image::filled(1, 1, materialcraft_engine::image::Kind::Color, [0.3, 0.6, 0.8, 0.5]);
        let background = BackgroundMix::new(image.into(), 500, false);

        for (backdrop, mixed) in [(Backdrop::Clear, None), (Backdrop::Black, None), (Backdrop::Black, Some(&background)), (Backdrop::Clear, Some(&background))]
        {
            let source = ImageSource::new([2, 2], &pixels, false, backdrop, Revision::new(1)).mixed_with(mixed);
            let mut tile = ColorImage::filled([1, 2], Color32::WHITE);
            let mut clipped = ColorImage::filled([2, 2], Color32::WHITE);

            source.read(PixelRect::new(1, 0, 2, 2), 1, &mut tile);
            source.read(PixelRect::new(1, 0, 3, 2), 1, &mut clipped);

            assert_eq!(clipped.pixels, [tile.pixels[0], Color32::TRANSPARENT, tile.pixels[1], Color32::TRANSPARENT]);
        }
    }
}

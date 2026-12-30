//! Display levels of cooked graph images and node thumbnails.

use crate::image::{Image, StoredSamples, linear_to_srgb};

pub use materialcraft_nodes::thumbnail::stored_byte;

/// Interpret a graph channel as sRGB or linear light before displaying it.
pub fn display_byte(value: f32, srgb: bool) -> u8 {
    stored_byte(if srgb { value } else { linear_to_srgb(value) })
}

/// Read native samples so a display request never pins an expanded float plane in the cook cache.
pub fn rgba8(image: &Image, srgb: bool) -> Vec<u8> {
    // Craft's display conversion applies a transfer to RGB only. The 2D view also
    // applies it to grayscale when the source is interpreted as linear light
    let gray = image.is_gray();
    if !srgb && !gray {
        return image.to_rgba8_display();
    }

    match image.stored_samples() {
        StoredSamples::U8(bytes) if srgb && !gray => bytes.to_vec(),
        StoredSamples::U8(bytes) if srgb => convert(bytes, gray, |code| code),
        StoredSamples::U16(codes) if srgb => {
            // Each byte step spans 257 normalized 16-bit codes. Round to the nearest step
            convert(codes, gray, |code| ((u32::from(code) + 128) / 257) as u8)
        }
        StoredSamples::U8(bytes) => convert(bytes, gray, |code| display_byte(f32::from(code) / f32::from(u8::MAX), false)),
        StoredSamples::U16(codes) => convert(codes, gray, |code| display_byte(f32::from(code) / f32::from(u16::MAX), false)),
        StoredSamples::Float(values) if srgb => convert(values, gray, stored_byte),
        StoredSamples::Float(values) => convert(values, gray, |value| display_byte(value, false)),
        _ => {
            let mut pixels = Vec::with_capacity(image.width() as usize * image.height() as usize * 4);
            image.visit_float_samples(|values| pixels.extend(convert(values, gray, |value| display_byte(value, srgb))));
            pixels
        }
    }
}

/// Keep small pictures inline, splitting larger conversions into contiguous blocks
/// on the same workers used by the material cook
fn map_samples<T: Copy + Sync, U: Send>(samples: &[T], encode: impl Fn(T) -> U + Sync) -> Vec<U> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        const MIN_SAMPLES_PER_JOB: usize = 16 * 1024;
        if samples.len() >= MIN_SAMPLES_PER_JOB * 2 {
            return samples.par_iter().with_min_len(MIN_SAMPLES_PER_JOB).map(|&value| encode(value)).collect();
        }
    }
    samples.iter().copied().map(encode).collect()
}

fn convert<T: Copy + Sync>(samples: &[T], gray: bool, byte: impl Fn(T) -> u8 + Sync) -> Vec<u8> {
    if !gray {
        return map_samples(samples, byte);
    }

    map_samples(samples, |value| {
        let level = byte(value);
        [level, level, level, u8::MAX]
    })
    .into_flattened()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::{Kind, Limits};

    #[test]
    fn packed_previews_keep_their_storage_and_match_float_display_levels() {
        let limits = Limits::default();
        for kind in [Kind::Gray, Kind::Color] {
            // Offset the color channels so an accidental RGB swap or transfer on alpha is visible
            let codes = (0..=u16::MAX).flat_map(|code| [code, code.rotate_left(5), !code, code.reverse_bits()].into_iter().take(kind.channels()));
            let bytes = codes.clone().map(|code| code as u8).collect();
            let images = [Image::from_unorm8(256, 256, kind, bytes, &limits).unwrap(), Image::from_unorm16(256, 256, kind, codes.collect(), &limits).unwrap()];
            for image in images {
                let backing = image.backing();
                let retained = image.storage_bytes();
                for srgb in [true, false] {
                    let display = rgba8(&image, srgb);
                    assert_eq!(display.len(), image.width() as usize * image.height() as usize * 4);
                    assert_eq!(image.storage_bytes(), retained, "display should not attach a float copy to the cook cache");
                    for (index, &pixel) in display.as_chunks::<4>().0.iter().enumerate() {
                        let width = image.width() as usize;
                        let [r, g, b, a] = image.get((index % width) as i64, (index / width) as i64, false);
                        assert_eq!(pixel, [display_byte(r, srgb), display_byte(g, srgb), display_byte(b, srgb), stored_byte(a)]);
                    }
                }
                drop(image);
                assert!(!backing.is_live());
            }
        }
    }
}

//! Area filtering shared by live node faces and compact editor previews
use craft_texture::{Image, StoredSamples};
#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;

/// Quantize a stored channel, including alpha, to its displayed byte.
pub fn stored_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Reduce to straight RGBA bytes without expanding packed inputs to a float image
pub fn rgba8(image: &Image, [cols, rows]: [u32; 2], cancelled: &(dyn Fn() -> bool + Sync)) -> Option<Vec<u8>> {
    if cancelled() || cols == 0 || rows == 0 || cols.max(rows) > craft_texture::MAX_SIDE {
        return None;
    }

    let (width, height) = (image.width(), image.height());
    let horizontal: Vec<_> = (0..cols).map(|x| weights(x, width, cols)).collect();
    let channels = image.channels();
    let scratch = || vec![0.0_f64; width as usize * channels];
    let stride = cols as usize * 4;
    let mut pixels = vec![0; stride * rows as usize];
    let reduce = |columns: &mut Vec<f64>, (y, row): (usize, &mut [u8])| {
        columns.fill(0.0);
        for (sy, weight) in weights(y as u32, height, rows) {
            if cancelled() {
                return None;
            }

            let start = sy * columns.len();
            let range = start..start + columns.len();
            match image.stored_samples() {
                StoredSamples::Float(values) => accumulate(columns, &values[range], weight, |v| v),
                StoredSamples::U8(values) => accumulate(columns, &values[range], weight, |v| f32::from(v) / f32::from(u8::MAX)),
                StoredSamples::U16(values) => accumulate(columns, &values[range], weight, |v| f32::from(v) / f32::from(u16::MAX)),
                _ => {
                    for (x, sum) in columns.chunks_exact_mut(channels).enumerate() {
                        let pixel = image.get(x as i64, sy as i64, false);
                        accumulate(sum, &pixel[..channels], weight, |value| value);
                    }
                }
            }
        }

        for (pixel, span) in row.as_chunks_mut::<4>().0.iter_mut().zip(&horizontal) {
            let mut sum = [0.0; 4];
            for &(sx, weight) in span {
                let start = sx * channels;
                for (total, &value) in sum.iter_mut().zip(&columns[start..start + channels]) {
                    *total += value * weight;
                }
            }
            let rgba = sum.map(|value| stored_byte(value as f32));
            *pixel = if image.is_gray() { [rgba[0], rgba[0], rgba[0], u8::MAX] } else { rgba };
        }
        Some(())
    };

    // Split large reductions by destination row while keeping each sum in source order
    #[cfg(not(target_arch = "wasm32"))]
    {
        const PARALLEL_PIXELS: u64 = 1024 * 1024;
        if u64::from(width) * u64::from(height) >= PARALLEL_PIXELS {
            pixels.par_chunks_mut(stride).enumerate().try_for_each_init(scratch, reduce)?;
            return Some(pixels);
        }
    }

    let mut columns = scratch();
    for row in pixels.chunks_mut(stride).enumerate() {
        reduce(&mut columns, row)?;
    }
    Some(pixels)
}

fn accumulate<T: Copy>(columns: &mut [f64], values: &[T], weight: f64, decode: impl Fn(T) -> f32) {
    for (sum, &value) in columns.iter_mut().zip(values) {
        *sum += f64::from(decode(value)) * weight;
    }
}

fn weights(at: u32, length: u32, side: u32) -> Vec<(usize, f64)> {
    if length < side {
        // An enlarged axis uses the two wrapped texel centres, even when the other axis shrinks
        let center = (f64::from(at) + 0.5) * f64::from(length) / f64::from(side) - 0.5;
        let left = center.floor() as i64;
        let fraction = center - center.floor();
        return [(left, 1.0 - fraction), (left + 1, fraction)]
            .into_iter()
            .filter(|(_, weight)| *weight > 0.0)
            .map(|(index, weight)| (index.rem_euclid(i64::from(length)) as usize, weight))
            .collect();
    }

    // Integer bounds partition boundary texels exactly between neighboring destination cells
    let unit = u64::from(side);
    let start = u64::from(at) * u64::from(length);
    let end = (u64::from(at) + 1) * u64::from(length);
    (start / unit..end.div_ceil(unit))
        .map(|index| {
            let overlap = end.min((index + 1) * unit) - start.max(index * unit);
            (index as usize, overlap as f64 / f64::from(length))
        })
        .collect()
}

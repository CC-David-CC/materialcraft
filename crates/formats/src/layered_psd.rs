//! Layered PSD files: node images as layers, in folders, written as 8-bit RGB with craft-psd.

use craft_psd::{GroupSpec, LayerSpec, PixelData, PsdBuilder};
use craft_texture::{Image, Kind, linear_to_srgb};

use crate::{FormatError, PsdItem, Result};

/// A layered PSD of `items`, top first as a layers list shows them, as large as the largest layer. Colour images are
/// written through the sRGB curve, grayscale ones as stored; the merged image is the layers over each other.
pub fn encode_layered_psd(items: &[PsdItem<'_>]) -> Result<Vec<u8>> {
    let (width, height) = extent(items);
    if width == 0 || height == 0 {
        return Err(FormatError::Image("a layered PSD needs at least one layer".into()));
    }

    let mut builder = PsdBuilder::new(width, height);
    let mut merged = vec![[0.0_f32; 4]; width as usize * height as usize];
    push(&mut builder, items, &mut merged, width as usize)?;

    let quantize = |value: f32| (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;

    // Release the float canvas before the encoder builds its channel buffers
    builder.composite(PixelData::Rgba8(merged.into_iter().flat_map(|pixel| pixel.map(quantize)).collect()));
    builder.to_bytes().map_err(|error| FormatError::Image(error.to_string()))
}

/// The largest layer's width and height.
fn extent(items: &[PsdItem<'_>]) -> (u32, u32) {
    items.iter().fold((0, 0), |(width, height), item| {
        let (w, h) = match item {
            PsdItem::Layer { image, .. } => (image.width(), image.height()),
            PsdItem::Group { items, .. } => extent(items),
        };
        (width.max(w), height.max(h))
    })
}

/// Pushes `items` bottom to top, as the builder takes them, and lays each layer over `merged`.
fn push(builder: &mut PsdBuilder, items: &[PsdItem<'_>], merged: &mut [[f32; 4]], stride: usize) -> Result<()> {
    for item in items.iter().rev() {
        match item {
            PsdItem::Layer { name, image } => {
                let pixels = rgba8(image);
                over(merged, stride, &pixels, image.width() as usize);
                builder.push_layer(LayerSpec::new(name.clone(), 0, 0, image.width(), image.height(), PixelData::Rgba8(pixels)));
            }
            PsdItem::Group { name, items } => {
                builder.begin_group(GroupSpec::new(name.clone()));
                push(builder, items, merged, stride)?;
                builder.end_group().map_err(|error| FormatError::Image(error.to_string()))?;
            }
        }
    }

    Ok(())
}

/// `image` as straight 8-bit RGBA: colour through the sRGB curve, gray repeated into the three channels.
fn rgba8(image: &Image) -> Vec<u8> {
    let quantize = |value: f32| (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let data = image.data();
    match image.kind() {
        Kind::Color => data
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|pixel| [quantize(linear_to_srgb(pixel[0])), quantize(linear_to_srgb(pixel[1])), quantize(linear_to_srgb(pixel[2])), quantize(pixel[3])])
            .collect(),
        Kind::Gray => data
            .iter()
            .flat_map(|&value| {
                let value = quantize(value);
                [value, value, value, 255]
            })
            .collect(),
    }
}

/// Lays the straight RGBA `pixels`, `width` wide, over the top left of `merged` (straight colour, 0..=1).
fn over(merged: &mut [[f32; 4]], stride: usize, pixels: &[u8], width: usize) {
    for (index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (index % width, index / width);
        let Some(below) = merged.get_mut(y * stride + x) else { continue };
        let [r, g, b, a] = pixel.map(|value| f32::from(value) / 255.0);
        let alpha = a + below[3] * (1.0 - a);
        if alpha <= 0.0 {
            continue;
        }

        let mix = |top: f32, bottom: f32| (top * a + bottom * below[3] * (1.0 - a)) / alpha;
        *below = [mix(r, below[0]), mix(g, below[1]), mix(b, below[2]), alpha];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_in_a_group_read_back_from_the_file() {
        let limits = craft_texture::Limits::default();
        let red = Image::from_data(2, 1, Kind::Color, vec![1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0], &limits).unwrap();
        let gray = Image::from_data(1, 1, Kind::Gray, vec![0.5], &limits).unwrap();
        let items = [
            PsdItem::Group { name: "Maps".into(), items: vec![PsdItem::Layer { name: "Height".into(), image: &gray }] },
            PsdItem::Layer { name: "Base color".into(), image: &red },
        ];
        let bytes = encode_layered_psd(&items).unwrap();
        let file = craft_psd::PsdFile::from_bytes(&bytes).unwrap();
        assert_eq!((file.header.width, file.header.height), (2, 1));
        let names: Vec<String> = file.layers().iter().map(|layer| layer.name()).collect();
        assert!(names.contains(&"Base color".to_string()) && names.contains(&"Height".to_string()) && names.contains(&"Maps".to_string()), "{names:?}");
    }
}

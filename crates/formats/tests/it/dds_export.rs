//! Read back the actual DDS surfaces generated from in-memory images.
use craft_texture::{Image, Kind, linear_to_srgb};
use dds::{ColorFormat, Decoder, Format, ImageViewMut, Size};
use materialcraft_core::{Node, NodeId, OutputFormat, Value};
use materialcraft_formats::DdsExport;

fn output(format: u32, levels: u32) -> Node {
    let mut node = Node::new(NodeId(1), "output", [0.0; 2]);
    node.params.insert("export_format".into(), Value::Enum(format));
    node.params.insert("mipmaps".into(), Value::Enum(levels));
    node
}

fn read_surface(decoder: &mut Decoder<&[u8]>, size: Size) -> Vec<f32> {
    let mut pixels = vec![0.0_f32; size.pixels() as usize * 4];
    let view = ImageViewMut::new(bytemuck::cast_slice_mut(&mut pixels), size, ColorFormat::RGBA_F32).unwrap();
    decoder.read_surface(view).unwrap();
    pixels
}

#[test]
fn each_output_format_encodes_the_selected_channels_depth_and_alpha() {
    let formats = [
        Format::R16G16B16A16_FLOAT,
        Format::R8G8B8A8_UNORM,
        Format::R8_UNORM,
        Format::R16G16B16A16_UNORM,
        Format::R16_UNORM,
        Format::BC1_UNORM,
        Format::BC2_UNORM_PREMULTIPLIED_ALPHA,
        Format::BC2_UNORM,
        Format::BC3_UNORM_PREMULTIPLIED_ALPHA,
        Format::BC3_UNORM,
        Format::R16G16B16A16_FLOAT,
        Format::R16_FLOAT,
        Format::R32G32B32A32_FLOAT,
        Format::R32_FLOAT,
    ];
    let color = [0.25, 0.5, 0.75, 0.8];
    let image = Image::filled(8, 4, Kind::Color, color);
    let gray = image.to_gray().data()[0];
    for (position, format) in formats.into_iter().enumerate() {
        let settings = output(position as u32, 2);
        let bytes = DdsExport::new(&image, OutputFormat::F16).with_output(&settings).unwrap().encode(false).unwrap();

        let mut decoder = Decoder::new(bytes.as_slice()).unwrap();
        assert_eq!(decoder.format(), format, "{position}");
        for size in [Size::new(8, 4), Size::new(4, 2)] {
            let pixels = read_surface(&mut decoder, size);
            if format.channels() == dds::Channels::Grayscale {
                assert!((pixels[0] - gray).abs() < 0.003, "{format:?}");
            } else {
                // Block compression approximates RGB and BC1 only carries binary alpha
                assert!((pixels[0] - color[0]).abs() < 0.04, "{format:?}");
                assert!((pixels[2] - color[2]).abs() < 0.04, "{format:?}");
                let alpha = if format == Format::BC1_UNORM { 1.0 } else { color[3] };
                assert!((pixels[3] - alpha).abs() < 0.01, "{format:?}");
            }
        }
        assert!(decoder.is_done());
    }
}

#[test]
fn formats_without_an_srgb_variant_keep_linear_samples() {
    let image = Image::filled(2, 2, Kind::Color, [0.25, 0.25, 0.25, 1.0]);
    for format in [0, 2, 4, 10] {
        let settings = output(format, 0);
        let bytes = DdsExport::new(&image, OutputFormat::U16).with_output(&settings).unwrap().encode(true).unwrap();
        let mut decoder = Decoder::new(bytes.as_slice()).unwrap();

        assert!(!decoder.header().is_srgb());
        for side in [2, 1] {
            let pixels = read_surface(&mut decoder, Size::new(side, side));
            assert!((pixels[0] - 0.25).abs() < 0.003, "{format}");
        }
    }
}

#[test]
fn mipmaps_count_the_base_level_and_filter_linear_light_before_transfer() {
    let width = 8192_u32;
    let image = Image::gray(width, 1, |x, _| (x % 2) as f32);
    let full = width.ilog2() + 1;
    for levels in 0..=15 {
        let settings = output(1, levels);
        let bytes = DdsExport::new(&image, OutputFormat::U16).with_output(&settings).unwrap().encode(true).unwrap();

        let mut decoder = Decoder::new(bytes.as_slice()).unwrap();
        assert!(decoder.header().is_srgb());
        let expected = if levels == 0 { full } else { levels.min(full) };
        assert_eq!(decoder.header().mipmap_count().get(), expected);
        for level in 0..expected {
            let pixels = read_surface(&mut decoder, Size::new(width >> level, 1));
            if level == 0 {
                assert!(pixels[0] < pixels[4]);
            } else {
                assert!((pixels[0] - linear_to_srgb(0.5)).abs() < 0.003);
            }
        }
        assert!(decoder.is_done());
    }
}

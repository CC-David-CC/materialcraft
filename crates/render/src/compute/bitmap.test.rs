use super::*;
use craft_texture::Limits;
use materialcraft_core::Value;

#[test]
#[ignore = "requires an admitted compute adapter"]
fn bitmap_preserves_channels_across_clamped_levels_and_checker_output() {
    let executor = NativeFilters::new(true, None);
    let definition = find("bitmap").unwrap();
    let variables = BTreeMap::new();
    let rgba = Image::from_unorm16(64, 8, Kind::Color, (0..64 * 8 * 4).map(|i| (i * 17027 + i * i) as u16).collect(), &Limits::default()).unwrap();
    let gray = Image::from_unorm8(8, 64, Kind::Gray, (0..8 * 64).map(|i| (i * 53 + i * i) as u8).collect(), &Limits::default()).unwrap();
    for (source, [w, h], color) in [
        (Some(&rgba), [64, 8], false),
        (Some(&rgba), [8, 32], false),
        (Some(&rgba), [16, 16], true),
        (Some(&gray), [64, 16], true),
        (Some(&gray), [16, 8], false),
        (None, [64, 32], true),
        (None, [41, 7], true),
        (None, [32, 64], false),
    ] {
        let resource = if source.is_some() { "field" } else { "" };
        let params =
            resolve_params(definition, &BTreeMap::from([("resource".into(), Value::Text(resource.into())), ("color_mode".into(), Value::Bool(color))]));
        for format in [OutputFormat::U8, OutputFormat::U16] {
            let context = CookContext {
                w,
                h,
                seed: 0,
                format,
                tile: true,
                inputs: &[],
                input_formats: &[],
                params: &params,
                vars: &variables,
                resource: &|_| source.cloned(),
            };
            let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);
            let inputs = [source.map(MaterialInput::Host)];

            let (kind, plane, stats) = MaterialPass::execute("bitmap", &context, &inputs, &executor, None).unwrap();

            assert_eq!(stats.readback_bytes, 0);
            if source.is_none() {
                assert_eq!(stats.input_upload_bytes, 0);
            }
            if source.is_some_and(|image| image.width() > w * 2 || image.height() > h * 2 || w > image.width() * 2 || h > image.height() * 2) {
                assert!(stats.dispatches > 1 && stats.reused_input_bytes > 0);
            }
            let actual = plane.download().unwrap();
            assert_eq!(kind, expected.kind());
            assert_eq!(actual.data().len(), expected.data().len());
            for (i, (actual, expected)) in actual.data().iter().zip(expected.data()).enumerate() {
                assert_eq!(actual, expected, "{format:?} bitmap {w}x{h} color={color} sample {i}");
            }
        }
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn decoded_bitmap_filters_linear_samples_before_luminance() {
    let executor = NativeFilters::new(true, None);
    let definition = find("bitmap").unwrap();
    let variables = BTreeMap::new();
    let rgb = Image::generate(9, 6, Kind::Color, |x, y| {
        let channel = |k: u32| craft_texture::srgb_to_linear(((x * 53 + y * 37 + k) % 256) as f32 / 255.0);
        [channel(0), channel(43), channel(89), (x + y) as f32 / 14.0]
    });
    let gray = Image::gray(5, 7, |x, y| (x + y * 5) as f32 / 35.0);
    for (source, [w, h], color, tile) in
        [(&rgb, [9, 6], false, false), (&rgb, [3, 2], true, false), (&rgb, [16, 8], false, true), (&rgb, [16, 8], true, false), (&gray, [8, 4], true, true)]
    {
        let params = resolve_params(definition, &BTreeMap::from([("resource".into(), Value::Text("field".into())), ("color_mode".into(), Value::Bool(color))]));
        for format in [OutputFormat::U8, OutputFormat::U16] {
            let context = CookContext {
                w,
                h,
                seed: 0,
                format,
                tile,
                inputs: &[],
                input_formats: &[],
                params: &params,
                vars: &variables,
                resource: &|_| Some(source.clone()),
            };
            let inputs = [Some(MaterialInput::Host(source))];
            let (kind, plane, stats) = MaterialPass::execute("bitmap", &context, &inputs, &executor, None).unwrap();
            assert!(!source.integer_sampling());
            assert_eq!(stats.readback_bytes, 0);
            let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);
            let actual = plane.download().unwrap();
            assert_eq!(kind, expected.kind());
            assert_eq!(actual.data(), expected.data(), "{format:?} bitmap {w}x{h} color={color} tile={tile}");
        }
    }

    let params = resolve_params(definition, &BTreeMap::new());
    for source in [Image::gray(2, 2, |_, _| 1.5), Image::gray(65, 65, |_, _| 0.5)] {
        let context = CookContext {
            w: 1,
            h: 1,
            seed: 0,
            format: OutputFormat::U16,
            tile: false,
            inputs: &[],
            input_formats: &[],
            params: &params,
            vars: &variables,
            resource: &|_| Some(source.clone()),
        };
        let inputs = [Some(MaterialInput::Host(&source))];
        assert!(MaterialPass::execute("bitmap", &context, &inputs, &executor, None).is_none());
    }
}

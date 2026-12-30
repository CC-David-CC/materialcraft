use super::*;
use materialcraft_core::Value;

#[test]
#[ignore = "requires an admitted compute adapter"]
fn short_blur_matches_cpu_for_direct_and_fractional_taps() {
    let executor = NativeFilters::new(true, None);
    let definition = find("blur").unwrap();
    let source = Image::gray(128, 64, |x, y| ((x * 15737 + y * 23743 + x * y * 119) % 65536) as f32 / 65535.0).with_integer_sampling(true);
    let images = [Some(source.clone())];
    let inputs = [Some(MaterialInput::Host(&source))];

    // At 64 pixels the first case has the same 0.7 texel reach as intensity 0.3 at 1024
    for (intensity, tiling, pixel_size) in [(4.8, 3, [1.0; 2]), (7.5, 0, [1.0; 2]), (10.0, 1, [1.0, 0.6]), (8.0, 2, [2.0, 1.0])] {
        let params = resolve_params(definition, &BTreeMap::from([("intensity".into(), Value::Float(intensity))]));
        let vars = BTreeMap::from([("$tiling".into(), Value::Int(tiling)), ("$pixelsize".into(), Value::Float2(pixel_size))]);
        for format in [OutputFormat::U8, OutputFormat::U16] {
            let context = CookContext {
                w: 128,
                h: 64,
                seed: 0,
                format,
                tile: true,
                inputs: &images,
                input_formats: &[OutputFormat::U16],
                params: &params,
                vars: &vars,
                resource: &|_| None,
            };
            let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);

            let (_, plane, stats) = MaterialPass::execute(definition.id, &context, &inputs, &executor, None).unwrap();

            assert_eq!(stats.readback_bytes, 0);
            if pixel_size == [1.0; 2] {
                assert_eq!(stats.dispatches, 2, "short passes need no reductions");
            }
            let actual = plane.download().unwrap();
            assert_eq!(actual.data().len(), expected.data().len());
            for (i, (actual, expected)) in actual.data().iter().zip(expected.data()).enumerate() {
                assert_eq!(actual, expected, "{format:?} intensity {intensity} tiling {tiling} sample {i}");
            }
        }
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn directional_blur_keeps_short_and_axial_filters_resident() {
    use materialcraft_nodes::atomic::MaterialImage;
    let executor = NativeFilters::new(true, None);
    let definition = find("directional_blur").unwrap();
    let size = [128, 64];
    let input =
        output_precision::apply(Image::gray(size[0], size[1], |x, y| ((x * 15737 + y * 23743 + x * y * 119) % 65536) as f32 / 65535.0), OutputFormat::U16);
    let images = [Some(input.clone())];
    let pass = MaterialPass::Copy;
    let (plane, _) = executor.material_pass(&pass, &[Some(MaterialInput::Host(&input))], size, Kind::Gray, OutputFormat::U16, None).unwrap();
    let resident = MaterialImage::new(size, Kind::Gray, OutputFormat::U16, plane, || None);
    let inputs = [Some(MaterialInput::Device(&resident))];
    for (angle, intensity, tiling) in
        [(0.0, 0.0, 3), (0.0, 4.8, 3), (0.25, 7.5, 0), (0.125, 5.0, 3), (-0.125, 4.8, 1), (0.4375, 3.0, 2), (0.0, 17.0, 3), (0.25, 32.0, 1)]
    {
        let params = resolve_params(definition, &BTreeMap::from([("angle".into(), Value::Float(angle)), ("intensity".into(), Value::Float(intensity))]));
        let vars = BTreeMap::from([("$tiling".into(), Value::Int(tiling))]);
        for format in [OutputFormat::U8, OutputFormat::U16] {
            let context = CookContext {
                w: size[0],
                h: size[1],
                seed: 0,
                format,
                tile: true,
                inputs: &images,
                input_formats: &[OutputFormat::U16],
                params: &params,
                vars: &vars,
                resource: &|_| None,
            };
            let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);

            let (_, plane, stats) = MaterialPass::execute(definition.id, &context, &inputs, &executor, None).unwrap();

            assert_eq!((stats.input_upload_bytes, stats.readback_bytes), (0, 0));
            assert!(resident.ready_host().is_none());
            let actual = plane.download().unwrap();
            assert_eq!(actual.data().len(), expected.data().len());
            for (i, (actual, expected)) in actual.data().iter().zip(expected.data()).enumerate() {
                assert_eq!(actual, expected, "{format:?} angle {angle} intensity {intensity} tiling {tiling} sample {i}");
            }
        }
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn packed_color_blurs_preserve_all_channels_without_readback() {
    use materialcraft_nodes::atomic::MaterialImage;
    let executor = NativeFilters::new(true, None);
    let size = [64, 32];
    let input = output_precision::apply(
        Image::generate(size[0], size[1], Kind::Color, |x, y| {
            let v = ((x * 719 + y * 151) % 65536) as f32 / 65535.0;
            [v, 1.0 - v, 0.3 * v, if x % 2 == 0 { 0.0 } else { v }]
        }),
        OutputFormat::U16,
    );
    let images = [Some(input.clone())];
    let (plane, _) = executor.material_pass(&MaterialPass::Copy, &[Some(MaterialInput::Host(&input))], size, Kind::Color, OutputFormat::U16, None).unwrap();
    let resident = MaterialImage::new(size, Kind::Color, OutputFormat::U16, plane, || None);
    let variables = BTreeMap::new();

    for (name, angle, intensity) in [("blur", 0.0, 9.0), ("blur", 0.0, 40.0), ("directional_blur", 0.25, 32.0), ("directional_blur", 0.125, 40.0)] {
        let definition = find(name).unwrap();
        let params = resolve_params(definition, &BTreeMap::from([("angle".into(), Value::Float(angle)), ("intensity".into(), Value::Float(intensity))]));
        for format in [OutputFormat::U8, OutputFormat::U16] {
            let context = CookContext {
                w: size[0],
                h: size[1],
                seed: 0,
                format,
                tile: true,
                inputs: &images,
                input_formats: &[OutputFormat::U16],
                params: &params,
                vars: &variables,
                resource: &|_| None,
            };
            let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);

            let (kind, plane, stats) = MaterialPass::execute(name, &context, &[Some(MaterialInput::Device(&resident))], &executor, None).unwrap();

            assert_eq!(kind, Kind::Color);
            assert_eq!((stats.input_upload_bytes, stats.readback_bytes), (0, 0));
            assert!(resident.ready_host().is_none());
            let actual = plane.download().unwrap();
            assert_eq!(actual.data().len(), expected.data().len());
            for (i, (actual, expected)) in actual.data().iter().zip(expected.data()).enumerate() {
                assert_eq!(actual, expected, "{format:?} {name} angle {angle} intensity {intensity} sample {i}");
            }
        }
    }
    assert_eq!(resident.plane.download().unwrap().data(), input.data());
}

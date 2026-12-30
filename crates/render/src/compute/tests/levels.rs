use super::*;
use materialcraft_core::Value;

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn levels_reuse_curves_across_sources_and_drop_them_under_storage_pressure() {
    let executor = NativeFilters::new(true, None);
    let definition = find("levels").unwrap();
    let size = [64, 32];
    let gray = |code: u16| Image::gray(size[0], size[1], |_, _| f32::from(code) / 65535.0).with_integer_sampling(true);
    let first = gray(10000);
    let second = gray(20000);
    let run = |source: &Image, midpoint| {
        let params = resolve_params(definition, &BTreeMap::from([("in_mid".into(), Value::Float4([midpoint; 4]))]));
        let context = CookContext {
            w: size[0],
            h: size[1],
            seed: 0,
            format: OutputFormat::U16,
            tile: false,
            inputs: &[Some(source.clone())],
            input_formats: &[OutputFormat::U16],
            params: &params,
            vars: &BTreeMap::new(),
            resource: &|_| None,
        };
        let inputs = [Some(MaterialInput::Host(source))];
        let (pass, kind) = MaterialPass::prepare(definition.id, &context, &inputs).unwrap();
        let (plane, execution) = executor.material_pass(&pass, &inputs, size, kind, context.format, None).unwrap();
        (plane.download().unwrap(), execution)
    };

    let (a, cold) = run(&first, 0.3);
    let (b, shared) = run(&second, 0.3);
    let (changed, edited) = run(&second, 0.7);
    let (revisited, warm) = run(&second, 0.3);
    executor.set_preview_storage_limit(0);
    let (rebuilt, evicted) = run(&second, 0.3);

    assert_ne!(a, b);
    assert_ne!(b, changed);
    assert_eq!(b, revisited);
    assert_eq!(b, rebuilt);
    assert!(cold.input_upload_bytes > shared.input_upload_bytes);
    assert_eq!(edited.input_upload_bytes, shared.reused_input_bytes);
    assert_eq!(warm.input_upload_bytes, 0);
    assert_eq!(evicted.input_upload_bytes, cold.input_upload_bytes);
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn reduced_levels_match_cpu_and_reuse_only_compatible_downsamples() {
    let gpu = NativeFilters::new(true, None);
    let levels = find("levels").unwrap();
    let params = resolve_params(levels, &BTreeMap::from([("in_mid".into(), Value::Float4([0.35; 4]))]));
    let input = Image::gray(128, 64, |x, y| ((x * 741 + y * 8529) % 65536) as f32 / 65535.0).with_integer_sampling(true);
    let inputs = [Some(MaterialInput::Host(&input))];
    for size in [[64, 32], [64, 64], [128, 32]] {
        let ctx = CookContext {
            w: size[0],
            h: size[1],
            seed: 0,
            format: OutputFormat::U8,
            tile: true,
            inputs: &[Some(input.clone())],
            input_formats: &[OutputFormat::U16],
            params: &params,
            vars: &BTreeMap::new(),
            resource: &|_| None,
        };
        let expected = output_precision::apply((levels.cook)(&ctx).unwrap().remove(0), ctx.format);
        let (_, plane, work) = MaterialPass::execute("levels", &ctx, &inputs, &gpu, None).unwrap();

        assert_eq!(plane.download().unwrap().data(), expected.data());
        assert_eq!(work.dispatches, 1, "resize and lookup should share a dispatch");
    }

    let reduce = |image: &Image, format| {
        let pass = MaterialPass::Transform { nearest: false, transpose: false, tile: [true; 2], source: [128, 64], scale: [1.0; 2], translation: [0.0; 2] };
        gpu.material_pass(&pass, &[Some(MaterialInput::Host(image))], [64, 32], Kind::Gray, format, None).unwrap()
    };
    let (cold, first) = reduce(&input, OutputFormat::U16);
    let (reused, second) = reduce(&input, OutputFormat::U16);

    assert!(second.dispatches < first.dispatches);
    assert!(Arc::ptr_eq(&cold, &reused));

    let (rounded, _) = reduce(&input, OutputFormat::U8);

    assert_ne!(cold.download(), rounded.download());

    let replacement = Image::filled(128, 64, Kind::Gray, [0.0; 4]).with_integer_sampling(true);
    let (changed, _) = reduce(&replacement, OutputFormat::U16);

    assert_ne!(changed.download(), cold.download());

    let resident = materialcraft_nodes::atomic::MaterialImage::new([64, 32], Kind::Gray, OutputFormat::U16, cold.clone(), || None);
    let next = || MaterialPass::resize_connected(&resident, [32, 16], OutputFormat::U16, [true; 2], &gpu, None).unwrap();
    let (level, initial) = next();
    let (same, cached) = next();

    assert!(cached.dispatches < initial.dispatches);
    assert!(Arc::ptr_eq(&level, &same));
    assert!(resident.ready_host().is_none());

    gpu.set_preview_storage_limit(0);
    let (rebuilt, last) = reduce(&input, OutputFormat::U16);

    assert!(last.dispatches > second.dispatches);
    assert_eq!(rebuilt.download(), cold.download());
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn reduced_blend_foreground_matches_two_stored_passes() {
    let gpu = NativeFilters::new(true, None);
    let blend = find("blend").unwrap();
    let params = resolve_params(blend, &BTreeMap::from([("opacity".into(), Value::Float(0.38))]));
    let width = 128;
    let height = 64;
    let source = Image::generate(width, height, Kind::Color, |x, y| {
        let v = (x * 741 + y * 8529) % 65536;
        [v, 65535 - v, v / 2, v % 49201].map(|n| n as f32 / 65535.0)
    })
    .with_integer_sampling(true);
    let format = OutputFormat::U16;
    let input = [Some(MaterialInput::Host(&source))];
    let (plane, _) = gpu.material_pass(&MaterialPass::Copy, &input, [width, height], Kind::Color, format, None).unwrap();
    let resident = materialcraft_nodes::atomic::MaterialImage::new([width, height], Kind::Color, format, plane, || None);
    let inputs = [Some(MaterialInput::Device(&resident))];
    for size in [[width / 2, height / 2], [width / 2, height], [width, height / 2]] {
        let ctx = CookContext {
            w: size[0],
            h: size[1],
            seed: 0,
            format,
            tile: true,
            inputs: &[Some(source.clone())],
            input_formats: &[format],
            params: &params,
            vars: &BTreeMap::new(),
            resource: &|_| None,
        };
        let floating = CookContext { input_formats: &[OutputFormat::F32], ..ctx };

        assert!(MaterialPass::prepare("blend", &floating, &inputs).is_none());

        let fused = || {
            let (_, plane, work) = MaterialPass::execute("blend", &ctx, &inputs, &gpu, None).unwrap();
            (plane, work.dispatches)
        };
        let separate = || {
            let (smaller, first) = MaterialPass::resize_connected(&resident, size, format, [true; 2], &gpu, None).unwrap();
            let image = materialcraft_nodes::atomic::MaterialImage::new(size, Kind::Color, format, smaller, || None);
            let (_, plane, last) = MaterialPass::execute("blend", &ctx, &[Some(MaterialInput::Device(&image))], &gpu, None).unwrap();
            (plane, first.dispatches + last.dispatches)
        };
        let (a, one) = fused();
        let (b, two) = separate();

        assert_eq!(a.download(), b.download());
        assert!(one < two);
    }
}

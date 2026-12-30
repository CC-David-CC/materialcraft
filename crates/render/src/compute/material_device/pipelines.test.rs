//! Exercise Metal's per-operation pipelines on Metal or force the same path on Vulkan for CI.

use super::super::super::{NativeFilters, maximum_level};
use super::*;
use craft_texture::{Image, Kind};
use materialcraft_core::{OutputFormat, Value};
use materialcraft_nodes::atomic::{BlurExecutor, MaterialInput, MaterialPass};
use materialcraft_nodes::{CookContext, find, output_precision, resolve_params};
use std::collections::BTreeMap;

/// Opening devices in parallel can crash the GL driver loader.
fn adapter_test() -> std::sync::MutexGuard<'static, ()> {
    crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Returns an executor using per-operation pipelines and the name of its Metal or Vulkan adapter.
fn partitioned() -> Option<(NativeFilters, String)> {
    let executor = NativeFilters::new(true, None);
    let name = {
        let mut slot = executor.device.state.lock().unwrap();
        let active = slot.acquire(true, false, None).map(|(active, _)| active);
        let supported = active.filter(|active| matches!(active.opened.info.backend, wgpu::Backend::Metal | wgpu::Backend::Vulkan));
        assert!(supported.is_some() || !cfg!(all(target_os = "linux", feature = "compute-adapter-tests")), "the adapter coverage run requires Vulkan");
        let active = supported?;

        active.material_device = Some(super::super::MaterialDevice::new(&active.opened.device, true));
        active.name.clone()
    };

    Some((executor, name))
}

#[test]
fn every_operation_builds_its_own_pipeline_once() {
    let _adapter_test = adapter_test();
    let Some((executor, _)) = partitioned() else { return };
    let mut slot = executor.device.state.lock().unwrap();
    let (active, _) = slot.acquire(true, false, None).unwrap();

    let pipelines = &mut active.material_device.as_mut().unwrap().pipelines;
    for operation in 0..OPERATION_COUNT as u32 {
        let first = pipelines.for_operation(&active.opened.device, operation).unwrap().clone();
        assert_eq!(pipelines.for_operation(&active.opened.device, operation), Some(&first), "operation {operation} was rebuilt");
    }

    assert!(pipelines.for_operation(&active.opened.device, OPERATION_COUNT as u32).is_none());
    assert!(active.opened.health.is_ok(), "{:?}", active.opened.health.fault());
}

#[test]
fn normal_gradient_and_blend_match_the_cpu() {
    let _adapter_test = adapter_test();
    let Some((executor, adapter)) = partitioned() else { return };
    let size = [32, 16];
    let format = OutputFormat::U16;
    let height = Image::gray(size[0], size[1], |x, y| ((511 * x + 17 * x * y + 793 * y) % 65536) as f32 / 65535.0).with_integer_sampling(true);
    let inputs = [Some(MaterialInput::Host(&height))];

    // A non-Blend operation first, as when a graph reopens on a Normal
    let normal = MaterialPass::Normal { intensity: 1.7, directx: false, tile: false, height_alpha: true };
    let expected = output_precision::apply(materialcraft_nodes::atomic::height_to_normal(&height, 1.7, false, false, true), format);

    let (plane, stats) = executor.material_pass(&normal, &inputs, size, Kind::Color, format, None).unwrap();

    assert_eq!((stats.dispatches, &stats.adapter), (1, &adapter));
    assert_eq!(plane.download().unwrap().data(), expected.data());

    let table = Image::generate(256, 1, Kind::Color, |x, _| if x < 128 { [0.0, 0.0, 1.0, 1.0] } else { [1.0, 0.0, 0.0, 1.0] });
    let expected = output_precision::apply(
        Image::generate(size[0], size[1], Kind::Color, |x, y| {
            table.sample_stored((height.get(i64::from(x), i64::from(y), false)[0] * 255.0 + 0.5) / 256.0, 0.5, false)
        }),
        format,
    );

    let (plane, stats) = executor.material_pass(&MaterialPass::Gradient { table, tile: false }, &inputs, size, Kind::Color, format, None).unwrap();

    assert_eq!(stats.dispatches, 1);
    assert!(max_difference(&plane.download().unwrap(), &expected) <= level_tolerance(format));

    // Every Blend mode and color interpretation, masked
    let definition = find("blend").unwrap();
    let field = |phase: u32| {
        Some(output_precision::apply(
            Image::generate(16, 8, Kind::Color, |x, y| {
                let v = ((x + 3 * y + phase) % 8) as f32 / 7.0;
                [v, 1.0 - v, 0.25, (y % 4) as f32 / 3.0]
            }),
            format,
        ))
    };
    let images = [field(0), field(2), field(3)];
    let sources = images.each_ref().map(|image| image.as_ref().map(MaterialInput::Host));
    let variables = BTreeMap::new();

    for mode in 0..=15 {
        for interpretation in 0..=3 {
            let values = BTreeMap::from([
                ("mode".into(), Value::Enum(mode)),
                ("color_blending".into(), Value::Enum(interpretation)),
                ("opacity".into(), Value::Float(0.73)),
            ]);
            let params = resolve_params(definition, &values);
            let context = CookContext {
                w: 16,
                h: 8,
                format,
                seed: 0,
                tile: true,
                inputs: &images,
                input_formats: &[format; 3],
                params: &params,
                resource: &|_| None,
                vars: &variables,
            };
            let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);

            let (_, plane, stats) = MaterialPass::execute("blend", &context, &sources, &executor, None).unwrap();

            assert_eq!(stats.dispatches, 1);
            let delta = max_difference(&plane.download().unwrap(), &expected);
            assert!(delta <= level_tolerance(format), "mode {mode}, interpretation {interpretation}: {delta}");
        }
    }
}

#[test]
fn warp_matches_the_cpu_with_its_lookups_at_one_site() {
    let _adapter_test = adapter_test();
    let Some((executor, adapter)) = partitioned() else { return };

    // Map scale, directional, nearest, kind, tiling, intensity, format, larger source
    let cases = [
        ([2, 2], false, false, Kind::Color, [true, false], 11.13, OutputFormat::U16, true),
        ([1, 1], false, true, Kind::Gray, [false, true], -0.125, OutputFormat::U16, false),
        ([2, 2], true, false, Kind::Gray, [false, false], -13.25, OutputFormat::U16, false),
        ([1, 2], false, false, Kind::Gray, [false, true], -13.25, OutputFormat::U8, false),
    ];

    for (case, (map_scale, directional, nearest, kind, tile, intensity, format, larger_source)) in cases.into_iter().enumerate() {
        let size: [u32; 2] = [64, 32];
        let source_size = size.map(|side| side * if larger_source { 2 } else { 1 });
        let code = |n: u32| (n & 65535) as f32 / 65535.0;
        let source = output_precision::apply(
            Image::generate(source_size[0], source_size[1], kind, |x, y| {
                let v = x * 271 + y * 1189 + x * y * 113;
                [code(v), code(2 * v + 997), code(4 * v + 311), code(15 * v + 13)]
            }),
            format,
        );
        let gradient =
            output_precision::apply(Image::gray(size[0] * map_scale[0], size[1] * map_scale[1], |x, y| code(x * 719 + y * 1543 + x * y * 373)), format);

        let name = if directional { "directional_warp" } else { "warp" };
        let definition = find(name).unwrap();
        let values =
            BTreeMap::from([("intensity".into(), Value::Float(intensity)), ("angle".into(), Value::Float(-0.2)), ("nearest".into(), Value::Bool(nearest))]);
        let params = resolve_params(definition, &values);
        let vars = BTreeMap::from([("$tiling".into(), Value::Int(i32::from(tile[0]) | (i32::from(tile[1]) << 1))), ("$pixelratio".into(), Value::Int(0))]);
        let images = [Some(source), Some(gradient)];
        let context = CookContext {
            w: size[0],
            h: size[1],
            seed: 0,
            format,
            tile: false,
            inputs: &images,
            input_formats: &[format; 2],
            params: &params,
            resource: &|_| None,
            vars: &vars,
        };
        let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);
        let inputs = images.each_ref().map(|image| image.as_ref().map(MaterialInput::Host));

        let (pass, _) = MaterialPass::prepare(name, &context, &inputs).unwrap();

        assert!(matches!(pass, MaterialPass::Warp { .. }));

        // Reuse the same pipeline across dispatches and Warp variants
        for _ in 0..2 {
            let (plane, stats) = executor.material_pass(&pass, &inputs, size, kind, format, None).unwrap();

            assert_eq!((stats.dispatches, &stats.adapter), (1, &adapter));
            let delta = max_difference(&plane.download().unwrap(), &expected);
            assert!(delta <= level_tolerance(format), "Warp case {case} differs from the CPU: {delta}");
        }
    }
}

fn level_tolerance(format: OutputFormat) -> f32 {
    // Allow one code step plus float rounding at the comparison boundary
    const MAX_CODE_DIFFERENCE: f32 = 1.01;
    MAX_CODE_DIFFERENCE / maximum_level(format).unwrap() as f32
}

fn max_difference(actual: &Image, expected: &Image) -> f32 {
    assert_eq!((actual.kind(), actual.width(), actual.height()), (expected.kind(), expected.width(), expected.height()));

    actual
        .data()
        .iter()
        .zip(expected.data())
        .map(|(&a, &b)| {
            let difference = (a - b).abs();
            assert!(difference.is_finite(), "nonfinite sample comparison {a} vs {b}");
            difference
        })
        .fold(0.0, f32::max)
}

fn check_failed_creation(storage_limit: u32, exercise: impl FnOnce(&wgpu::Device)) {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    // The noop adapter's unbounded limits cannot be used for inferred layouts
    let limits = wgpu::Limits { max_storage_buffers_per_shader_stage: storage_limit, ..wgpu::Limits::default() };
    let (device, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor { required_limits: limits, ..Default::default() });
    let uncaptured = Arc::new(AtomicBool::new(false));
    let seen = uncaptured.clone();
    device.on_uncaptured_error(Arc::new(move |_: wgpu::Error| seen.store(true, Ordering::Relaxed)));

    exercise(&device);

    assert!(!uncaptured.load(Ordering::Relaxed), "a creation failure reached the device as an uncaptured error");

    // An unrelated valid pipeline still builds after the failed retries
    let small = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl("@compute @workgroup_size(1) fn material() {}".into()),
    });
    let _ = pipeline(&device, &small, None);
    assert!(!uncaptured.load(Ordering::Relaxed), "the device stopped accepting valid pipelines");
}

#[test]
fn a_failed_operation_is_not_cached_and_leaves_the_device_usable() {
    // Four storage buffers force the five-buffer explicit material layout to fail
    check_failed_creation(4, |device| {
        let mut pipelines = Pipelines::metal();

        assert!(pipelines.for_operation(device, UNIFORM).is_none());
        assert!(pipelines.for_operation(device, UNIFORM).is_none(), "a failed operation was cached");
    });
}

#[test]
fn failed_blend_pipeline_creation_leaves_the_device_usable() {
    // Blend infers its five storage bindings during pipeline creation
    check_failed_creation(4, |device| {
        let mut pipelines = Pipelines::metal();

        assert!(pipelines.for_operation(device, BLEND).is_none());
        assert!(pipelines.for_operation(device, BLEND).is_none(), "a failed Blend pipeline was cached");
    });
}

#[test]
fn failed_distance_setup_leaves_the_material_device_usable() {
    // Distance propagation reads three storage buffers and writes a fourth
    check_failed_creation(3, |device| {
        let mut material = super::super::MaterialDevice::new(device, true);

        assert!(material.prepare_distance(device).is_none());
        assert!(material.prepare_distance(device).is_none(), "a failed Distance pipeline was cached");
    });
}

#[test]
fn copy_then_distance_reuses_the_partitioned_device() {
    let _adapter_test = adapter_test();
    let Some((executor, adapter)) = partitioned() else { return };
    let size = [32, 16];
    let format = OutputFormat::U16;
    let definition = find("distance").unwrap();
    let params = resolve_params(definition, &BTreeMap::from([("distance".into(), Value::Float(32.0))]));
    let vars = BTreeMap::new();

    for site in [[4, 7], [12, 3]] {
        let mask = Image::gray(size[0], size[1], |x, y| if [x, y] == site { 1.0 } else { 0.0 }).with_integer_sampling(true);

        let (copy, _) = executor.material_pass(&MaterialPass::Copy, &[Some(MaterialInput::Host(&mask))], size, Kind::Gray, format, None).unwrap();
        let resident = materialcraft_nodes::atomic::MaterialImage::new(size, Kind::Gray, format, copy, || None);
        let images = [Some(mask)];
        let context = CookContext {
            w: size[0],
            h: size[1],
            format,
            seed: 0,
            tile: false,
            inputs: &images,
            input_formats: &[format],
            params: &params,
            resource: &|_| None,
            vars: &vars,
        };
        let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);
        let inputs = [Some(MaterialInput::Device(&resident))];

        let (_, plane, stats) = MaterialPass::execute("distance", &context, &inputs, &executor, None).unwrap();

        assert_eq!(stats.adapter, adapter);
        assert!(stats.dispatches > 1);
        assert_eq!(plane.download().unwrap().data(), expected.data());
    }
}

#[test]
fn levels_accepts_packed_codes_and_declines_fractional_float_samples() {
    let _adapter_test = adapter_test();
    let Some((executor, _)) = partitioned() else { return };
    let size = [16, 16];
    let limits = craft_texture::Limits::default();
    let inputs = [
        (Image::from_unorm8(size[0], size[1], Kind::Gray, (0..=u8::MAX).collect(), &limits).unwrap(), OutputFormat::U8),
        (Image::from_unorm16(size[0], size[1], Kind::Gray, (0..=u8::MAX).map(|code| u16::from(code) * 251).collect(), &limits).unwrap(), OutputFormat::U16),
    ];
    let definition = find("levels").unwrap();
    let params = resolve_params(definition, &BTreeMap::from([("in_mid".into(), Value::Float4([0.35; 4]))]));
    let vars = BTreeMap::new();

    for (image, format) in inputs {
        let images = [Some(image.with_integer_sampling(true))];
        let context = CookContext {
            w: size[0],
            h: size[1],
            format,
            seed: 0,
            tile: false,
            inputs: &images,
            input_formats: &[format],
            params: &params,
            resource: &|_| None,
            vars: &vars,
        };
        let host = [Some(MaterialInput::Host(images[0].as_ref().unwrap()))];
        let (pass, kind) = MaterialPass::prepare("levels", &context, &host).unwrap();
        let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);

        let (plane, _) = executor.material_pass(&pass, &host, size, kind, format, None).unwrap();

        assert_eq!(plane.download().unwrap().data(), expected.data());

        let fractional = Image::gray(size[0], size[1], |_, _| 0.5).with_integer_sampling(true);
        assert!(executor.material_pass(&pass, &[Some(MaterialInput::Host(&fractional))], size, kind, format, None).is_none());
    }
}

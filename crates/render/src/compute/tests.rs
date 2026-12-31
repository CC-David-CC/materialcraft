mod directional_warp;
mod levels;
mod linked_direction;
mod properties;
mod transform;
mod unreadable;
mod value_processor;

use super::*;
use craft_texture::Kind;
use materialcraft_nodes::{CookContext, find, output_precision, resolve_params};
use std::collections::BTreeMap;
use unreadable::Unreadable;

#[test]
fn declined_filters_leave_input_storage_unchanged() {
    use craft_texture::{ImageError, Limits};
    use materialcraft_nodes::image_storage::pixel_allocation;

    // Packed-capable craft-texture provides the inherent constructor. The released pin uses the float reference
    trait FloatFixture {
        fn from_unorm8(w: u32, h: u32, kind: Kind, bytes: Vec<u8>, limits: &Limits) -> Result<Image, ImageError>;
    }
    impl FloatFixture for Image {
        fn from_unorm8(w: u32, h: u32, kind: Kind, bytes: Vec<u8>, limits: &Limits) -> Result<Image, ImageError> {
            let values: Vec<_> = bytes.into_iter().map(|v| f32::from(v) / 255.0).collect();
            Ok(Image::from_data(w, h, kind, values, limits)?.with_integer_sampling(true))
        }
    }

    let limits = Limits::default();
    let codes = vec![29; 32 * 16];
    let images: [Image; 3] = std::array::from_fn(|_| Image::from_unorm8(32, 16, Kind::Gray, codes.clone(), &limits).unwrap());
    let expected = <Image as FloatFixture>::from_unorm8(32, 16, Kind::Gray, codes, &limits).unwrap();
    let before = images.each_ref().map(|image| pixel_allocation(image).1);
    let executor = NativeFilters::default();
    let sampling = WarpSampling { step: [0.25, 0.0], tiling: [false, true], destination: OutputFormat::U16 };
    let axis = BlurAxis { reach: 7.25, horizontal: true, tile: true };
    let switch = GrayFilter::Switch { foreground: 0, background: 0, opacity: 0.5, destination: OutputFormat::U16 };

    assert!(executor.execute(&images[0], &[axis], OutputFormat::U16, None).is_none());
    assert!(executor.directional_warp(&images[1], &images[1], sampling, None).is_none());
    assert!(executor.gray_filters(&[&images[2]], &[switch, switch], None).is_none());

    assert_eq!(images.each_ref().map(|image| pixel_allocation(image).1), before);
    assert_eq!(images[0], expected);
}

#[test]
fn forced_gpu_outputs_release_retry_inputs_and_report_failed_downloads() {
    for forced in [true, false] {
        let executor = NativeFilters::new(forced, None);
        let upstream = Arc::new(Image::gray(1, 1, |_, _| 0.5));
        let retained = Arc::downgrade(&upstream);
        let image =
            materialcraft_nodes::atomic::MaterialImage::from_compute(Some(&executor), [1, 1], Kind::Gray, OutputFormat::U16, Arc::new(Unreadable), move || {
                Some((*upstream).clone())
            });
        assert_eq!(retained.upgrade().is_none(), forced);
        assert_eq!(image.host().is_none(), forced);
    }
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn automatic_viewport_runs_small_producers_on_the_presentation_queue() {
    use materialcraft_core::{FunctionGraph, Value, ValueType};
    use materialcraft_nodes::function::{EvaluationContext, EvaluationState, FunctionScope, compile, compile_gpu_function};

    let gpu = BlurDevice::open(false).unwrap().opened;
    let executor = NativeFilters::new(false, Some(gpu));
    let pass = MaterialPass::Uniform { color: [0.25, 0.5, 0.75, 1.0] };
    let (plane, execution) = executor.material_pass(&pass, &[], [64; 2], Kind::Color, OutputFormat::U16, None).unwrap();
    assert_eq!(execution.readback_bytes, 0);
    let pixel = plane.download().unwrap().get(0, 0, false);
    assert!(pixel[0] < pixel[1] && pixel[1] < pixel[2]);

    let mut graph = FunctionGraph::input("brightness", ValueType::Float);
    let gain = graph.add_constant(Value::Float(2.0));
    graph.output = Some(graph.add("mul", &[graph.output.unwrap(), gain], None));
    for level in [0.35, 0.19, 0.35] {
        let frame = EvaluationContext {
            scope: FunctionScope::ValueProcessor,
            position: [0.0; 2],
            size: [64.0; 2],
            images: &[],
            image_formats: &[],
            tile: true,
            variables: &BTreeMap::from([("brightness".into(), Value::Float(level))]),
        };
        let shader = compile_gpu_function(&graph, 0, &[], &frame, &[], &BTreeMap::new(), None).unwrap();
        let (plane, stats) = executor.gpu_function(&shader, &[], GpuFunctionOutput::Value, None).unwrap();
        let expected = compile(&graph, 0).unwrap().evaluate(&frame, &mut EvaluationState::default()).unwrap();

        assert_eq!(stats.readback_bytes, 0);
        assert_eq!(plane.read_value().unwrap()[0].to_bits(), expected.as_f32().unwrap().to_bits());
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn device_thumbnail_splits_boundary_texels_and_keeps_the_short_axis() {
    let gpu = BlurDevice::open(true).unwrap().opened;
    let plane = material_device::gray_plane(&gpu.device, &gpu.queue, gpu.health.clone(), [4, 2], &[0., 1., 0., 0., 1., 0., 1., 1.]);
    let bytes = plane.thumbnail(3).unwrap();
    let preview = plane.compact_thumbnail(3).unwrap();
    assert!(preview.bytes() < plane.bytes());
    drop(plane);
    assert_eq!(preview.bytes(), bytes.len() as u64);
    assert!(preview.download().is_none());
    assert!(preview.thumbnail(2).is_none());
    assert_eq!(preview.thumbnail(3).unwrap(), bytes);

    // Four texels over three cells give the stripe a quarter weight then half weight
    let values: Vec<_> = bytes.as_chunks::<4>().0.iter().map(|p| p[0]).collect();
    assert_eq!(values, [64, 128, 0, 191, 128, 255]);

    // A flat field keeps its color even when a million taps collapse into a single texel
    let level = 0.4;
    let large = material_device::gray_plane(&gpu.device, &gpu.queue, gpu.health.clone(), [1024; 2], &vec![level; 1024 * 1024]);
    assert_eq!(large.thumbnail(1).unwrap()[0], (level * 255.0).round() as u8);
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn relief_height_reduces_on_the_device_like_the_host_resize() {
    use super::fx_map_float_plane::FxMapFloatPlane;
    use craft_texture::luminance;

    let gpu = BlurDevice::open(true).unwrap().opened;

    // The device sums in f32, the host resize in f64; heights outside 0..1 stay unclamped
    let close = |reduced: f32, expected: f32| (reduced - expected).abs() <= 1e-5 * expected.abs().max(1.0);

    let gray = Image::gray(1024, 2048, |x, y| ((x * 7 + y * 13) % 101) as f32 / 25.0 - 1.0);
    let plane = material_device::gray_plane(&gpu.device, &gpu.queue, gpu.health.clone(), [1024, 2048], gray.data());
    let reduced = plane.reduced_gray(512).unwrap();
    let expected = gray.resize(512, 512, true);
    assert_eq!((reduced.width(), reduced.height()), (512, 512));
    assert!(reduced.data().iter().zip(expected.data()).all(|(&reduced, &expected)| close(reduced, expected)));

    // A float color FX-Map output reduces to its luminance; a side within the limit keeps its texels
    let color = Image::generate(256, 1024, Kind::Color, |x, y| [x as f32 / 64.0, y as f32 / 512.0, ((x + y) % 7) as f32, 1.0]);
    let stored = material_device::test_plane(&gpu.device, &gpu.queue, gpu.health.clone(), [256, 1024], Kind::Color, color.data());
    let float_color = FxMapFloatPlane { stored, size: [256, 1024], kind: Kind::Color, magnitude_bound: 7.0 };
    let reduced = float_color.reduced_gray(512).unwrap();
    let expected = color.resize(256, 512, true);
    assert!((0..512_i64).all(|y| (0..256_i64).all(|x| close(reduced.get(x, y, false)[0], luminance(expected.get(x, y, false))))));

    // At a ratio that is not a whole number the host's bilinear resize differs, so the full plane is read instead
    let uneven = material_device::gray_plane(&gpu.device, &gpu.queue, gpu.health.clone(), [768, 512], &vec![0.5; 768 * 512]);
    assert!(uneven.reduced_gray(512).is_none());

    // A plane within the side is read whole by the exact host path; on the device it stays at its size (ratio one)
    let within = material_device::gray_plane(&gpu.device, &gpu.queue, gpu.health.clone(), [256, 256], &vec![0.5; 256 * 256]);
    assert!(within.reduced_gray(512).is_none());
    let resident = materialcraft_nodes::atomic::MaterialImage::new([256, 256], Kind::Gray, OutputFormat::F32, within, || None);
    assert!(material_device::reduced_gray_on_device(&resident, 512).is_some_and(|gray| gray.size == [256, 256]));
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn relief_height_reduction_preserves_large_finite_samples() {
    let gpu = BlurDevice::open(true).unwrap().opened;
    let values = [1e33_f32, -1e33, f32::MAX, -f32::MAX];
    let height = Image::gray(1024, 1024, |x, y| values[((x / 2 + y / 2) % 4) as usize]);
    let plane = material_device::gray_plane(&gpu.device, &gpu.queue, gpu.health.clone(), [1024, 1024], height.data());

    let reduced = plane.reduced_gray(512).unwrap();
    let expected = height.resize(512, 512, true);

    assert!(reduced.data().iter().zip(expected.data()).all(|(&actual, &host)| actual.is_finite() && (actual / host - 1.0).abs() <= 1e-5));
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn a_float_color_scalar_map_preserves_luminance_before_half_conversion() {
    use super::fx_map_float_plane::FxMapFloatPlane;
    use crate::gpu_viewport::GpuViewport;
    use crate::{Lighting, Scene, Settings};
    use craft_texture::luminance;
    use materialcraft_nodes::atomic::{MaterialImage, MaterialInput};

    let gpu = BlurDevice::open(true).unwrap().opened;
    let color = [100_000.0, (0.5 - 0.2126 * 100_000.0) / 0.7152, 0.0, 1.0];
    let image = Image::filled(4, 4, Kind::Color, color);
    let gray = Image::gray(4, 4, |_, _| luminance(color));
    let stored = material_device::test_plane(&gpu.device, &gpu.queue, gpu.health.clone(), [4; 2], Kind::Color, image.data());
    let plane = Arc::new(FxMapFloatPlane { stored, size: [4; 2], kind: Kind::Color, magnitude_bound: 100_000.0 });
    let resident = MaterialImage::new([4; 2], Kind::Color, materialcraft_core::OutputFormat::F32, plane, || None);
    let mut viewport = GpuViewport::new(&gpu.device, &gpu.queue, gpu.health.clone());
    let scene = Arc::new(Scene::builtin("sphere"));
    let lighting = Arc::new(Lighting::new("studio"));
    let settings = Settings::default();
    let mut draw = |input| {
        let mut maps = std::array::from_fn(|_| None);
        maps[2] = Some(input);
        viewport.render(&scene, maps, &lighting, &settings, [32, 32]).unwrap().read_rgba8().unwrap()
    };

    let expected = draw(MaterialInput::Host(&gray));
    let host = draw(MaterialInput::Host(&image));
    let device = draw(MaterialInput::Device(&resident));

    assert_eq!(host, expected);
    assert!(device.iter().zip(&expected).all(|(actual, expected)| actual.abs_diff(*expected) <= 1));
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn interrupted_checked_readback_keeps_a_fence_for_the_next_cook() {
    use std::cell::Cell;
    let mut gpu = BlurDevice::open(true).unwrap();
    let device = gpu.opened.device.clone();
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Checked readback cancellation test"),
        size: 4,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let encode = || {
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.clear_buffer(&readback, 0, None);
        encoder
    };

    // Admit the submission, then interrupt its wait
    let submitted = Cell::new(false);
    let interrupted = gpu.read_checked(encode(), &readback, &|| submitted.replace(true), |_| Some(()));
    assert!(interrupted.is_none());
    assert!(gpu.drain_pending(&|| true).is_none(), "a canceled caller cannot clear the outstanding fence");

    assert!(gpu.drain_pending(&|| false).is_some());
    let next = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Next checked readback"),
        size: 4,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.clear_buffer(&next, 0, None);
    assert_eq!(gpu.read_checked(encoder, &next, &|| false, |bytes| bytes.first().copied()), Some(0));
    assert!(gpu.drain_pending(&|| true).is_some(), "a completed readback has already drained its work");
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn expired_wait_does_not_disable_later_work_on_the_shared_device() {
    let gpu = BlurDevice::open(true).unwrap().opened;
    let pending = gpu.queue.submit([]);
    assert!(!crate::gpu_wait::wait(&gpu.health, &gpu.device, pending, std::time::Duration::ZERO, || false));
    let executor = NativeFilters::new(true, Some(gpu));
    let pass = MaterialPass::Uniform { color: [0.25, 0.5, 0.75, 1.0] };
    let (plane, _) = executor.material_pass(&pass, &[], [64; 2], Kind::Color, OutputFormat::U16, None).unwrap();
    let pixel = plane.download().unwrap().get(0, 0, false);
    assert!(pixel[0] < pixel[1] && pixel[1] < pixel[2]);

    let shared = executor.gpu.as_ref().unwrap();
    shared.health.record_device_loss("test loss".into());
    let mut slot = FilterDeviceState::Cold;
    assert!(slot.acquire(true, false, Some(shared)).is_none());
    assert!(slot.cold());
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_switch_preserves_fractional_weights_at_u16_rounding_boundaries() {
    let executor = NativeFilters { force: true, ..Default::default() };
    let plane = |stride: u16| Image::gray(256, 256, |x, y| f32::from(((y * 256 + x) as u16).wrapping_mul(stride)) / 65535.0).with_integer_sampling(true);
    let fg = plane(1571);
    let bg = plane(9041);
    for opacity in [0.1_f32, 0.2713, 0.8] {
        let filters = [
            GrayFilter::Switch { foreground: 0, background: 1, opacity, destination: OutputFormat::U16 },
            GrayFilter::Switch { foreground: 2, background: 2, opacity: 1.0, destination: OutputFormat::U16 },
        ];
        let reference = Image::gray(256, 256, |x, y| {
            let foreground = fg.get_gray(i64::from(x), i64::from(y), false) * opacity;
            bg.get_gray(i64::from(x), i64::from(y), false).mul_add(1.0 - opacity, foreground)
        });
        let expected = output_precision::apply(reference, OutputFormat::U16);
        let (actual, stats) = executor.gray_filters(&[&fg, &bg], &filters, None).unwrap();
        assert_eq!(stats.dispatches, 2);
        let mismatch = actual.data().iter().zip(expected.data()).position(|(a, b)| a.to_bits() != b.to_bits());
        assert_eq!(mismatch, None, "stored Switch with opacity {opacity}");
    }
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_warps_and_switches_match_each_stored_cpu_channel_with_one_readback() {
    use materialcraft_core::Value;
    let executor = NativeFilters { force: true, ..Default::default() };
    let source = Image::gray(64, 32, |x, y| ((x * 1297 + y * 121) % 65536) as f32 / 65535.0).with_integer_sampling(true);
    let map = Image::gray(64, 32, |x, y| ((x ^ y) % 17) as f32 / 16.0).with_integer_sampling(true);
    let mut cpu = vec![source.clone(), map.clone()];
    let mut filters = Vec::new();
    let mut formats = vec![OutputFormat::U16; 2];
    let variables = BTreeMap::from([("$tiling".into(), Value::Int(1))]);
    for (name, a, b, weight, destination) in [
        ("directional_warp", 0, 1, 0.5, OutputFormat::U16),
        ("blend", 2, 0, 0.35, OutputFormat::U8),
        ("directional_warp", 3, 1, 0.875, OutputFormat::U16),
        ("blend", 2, 4, 0.2713, OutputFormat::U16),
    ] {
        let definition = find(name).unwrap();
        let params = if name == "directional_warp" {
            let sampling = WarpSampling::new(64, 32, 13.5, weight, [true, false], destination);
            filters.push(GrayFilter::DirectionalWarp { source: a, map: b, sampling });
            BTreeMap::from([("angle".into(), Value::Float(weight)), ("intensity".into(), Value::Float(13.5))])
        } else {
            filters.push(GrayFilter::Switch { foreground: a, background: b, opacity: weight, destination });
            BTreeMap::from([("mode".into(), Value::Enum(7)), ("opacity".into(), Value::Float(weight))])
        };
        let params = resolve_params(definition, &params);
        let images = [Some(cpu[a].clone()), Some(cpu[b].clone())];
        let context = CookContext {
            w: 64,
            h: 32,
            seed: 0,
            tile: false,
            inputs: &images,
            input_formats: &[formats[a], formats[b]],
            format: destination,
            params: &params,
            vars: &variables,
            resource: &|_| None,
        };
        cpu.push(output_precision::apply((definition.cook)(&context).unwrap().remove(0), destination));
        formats.push(destination);
    }
    let inputs = [&source, &map];
    assert!(executor.gray_filters(&inputs, &filters, Some(&AtomicBool::new(true))).is_none());
    let (image, stats) = executor.gray_filters(&inputs, &filters, None).unwrap();
    assert_eq!(image, *cpu.last().unwrap());
    assert!(image.integer_sampling());
    assert_eq!(stats.dispatches as usize, filters.len());
    assert_eq!(stats.readback_bytes, size_of_val(image.data()) as u64);
}

#[test]
fn an_isolated_warp_stays_on_cpu_and_the_next_demand_finishes_device_selection() {
    let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut state = FilterDeviceState::default();
    assert!(state.acquire(false, true, None).is_none());
    assert!(matches!(state, FilterDeviceState::WarpSeen));

    assert!(state.acquire_with(false, true, |_| Err(filter_device_state::SetupFailure::Retry)).is_none());
    assert!(matches!(state, FilterDeviceState::Cold));
    assert!(state.acquire_with(false, true, |_| panic!("the first isolated warp stays on CPU")).is_none());
    assert!(matches!(state, FilterDeviceState::WarpSeen));
    let available = state.acquire(false, true, None).is_some();
    if matches!(state, FilterDeviceState::Cold) {
        assert!(!available);
        assert!(state.acquire_with(false, false, |_| Err(filter_device_state::SetupFailure::Unavailable)).is_none());
        assert!(matches!(state, FilterDeviceState::Unavailable));
    } else {
        assert!(matches!(state, FilterDeviceState::Ready(_) | FilterDeviceState::Unavailable));
    }
    let reused = state.acquire_with(false, false, |_| panic!("a selected device or known absence is reused"));
    assert_eq!(reused.is_some(), available);
    assert!(reused.is_none_or(|(_, ms)| ms == 0.0));
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn directional_warp_matches_the_cpu_at_texel_ties_and_across_tiled_edges() {
    use materialcraft_core::Value;
    use materialcraft_nodes::atomic::directional_warp_with;

    let executor = NativeFilters { force: true, ..Default::default() };
    let def = find("directional_warp").unwrap();
    let source = Image::gray(128, 64, |x, y| ((x + 353 * y).wrapping_mul(2654435761) >> 16) as f32 / 65535.0).with_integer_sampling(true);
    for (width, height) in [(64, 32), (128, 64)] {
        let map = Image::gray(width, height, |x, y| match (x + y) % 4 {
            0 => 0.0,
            1 => 1.0,
            2 => 0.5,
            _ => ((41 * x + 179 * y).wrapping_mul(2654435761) >> 16) as f32 / 65535.0,
        })
        .with_integer_sampling(true);
        let images = [Some(source.clone()), Some(map)];
        for format in [OutputFormat::U8, OutputFormat::U16] {
            for (angle, strength, tiling) in [(0.0, 1.0 / 64.0, 0), (0.25, 32.0, 1), (0.03125, -23.75, 2), (0.7125, 375.25, 3), (0.5, 1.0 / 32.0, 3)] {
                let vars = BTreeMap::from([("$tiling".into(), Value::Int(tiling))]);
                let params = resolve_params(def, &BTreeMap::from([("intensity".into(), Value::Float(strength)), ("angle".into(), Value::Float(angle))]));
                let ctx = CookContext {
                    w: width,
                    h: height,
                    seed: 0,
                    tile: false,
                    inputs: &images,
                    input_formats: &[OutputFormat::U16; 2],
                    params: &params,
                    vars: &vars,
                    resource: &|_| None,
                    format,
                };
                let expected = output_precision::apply((def.cook)(&ctx).unwrap().remove(0), format);
                let actual = directional_warp_with(&ctx, &mut |image, amount, sampling| {
                    let (output, stats) = executor.directional_warp(image, amount, sampling, None).expect("device warp required");
                    assert_eq!(stats.dispatches, 1);
                    Ok(Some(output))
                })
                .unwrap()
                .remove(0);
                assert!(actual.integer_sampling());
                let difference = actual.data().iter().zip(expected.data()).enumerate().find(|(_, (a, b))| a.to_bits() != b.to_bits());
                assert!(difference.is_none(), "{width}x{height} {angle} {strength} {tiling} {format:?}: {difference:?}");
            }
        }
    }
    let sampling = WarpSampling { step: [0.1, -0.2], tiling: [false, true], destination: OutputFormat::U16 };
    let large_source = Image::gray(4096, 4096, |_, _| 0.5).with_integer_sampling(true);
    let small_map = Image::gray(8, 8, |_, _| 0.0).with_integer_sampling(true);
    let (first, _) = executor.directional_warp(&large_source, &small_map, sampling, None).unwrap();
    let (again, repeated) = executor.directional_warp(&large_source, &small_map, sampling, None).unwrap();
    assert_eq!(first.data(), again.data());
    assert_eq!(repeated.input_upload_bytes, 0, "the next warp can reuse the same 4K input pair");
    assert_eq!(repeated.reused_input_bytes, (size_of_val(large_source.data()) + size_of_val(small_map.data())) as u64);
    let source = Image::gray(32, 32, |x, y| ((x + 13 * y) % 67) as f32 / 67.0).with_integer_sampling(true);
    let (output, uploaded) = executor.directional_warp(&source, &source, sampling, None).unwrap();
    assert_eq!(uploaded.input_upload_bytes, size_of_val(source.data()) as u64, "one shared input uploads once");
    let (_, reused) = executor.directional_warp(&output, &output, sampling, None).unwrap();
    assert_eq!(reused.input_upload_bytes, 0);
    let (_, fanout) = executor.directional_warp(&source, &output, WarpSampling { step: [-0.3, 0.7], ..sampling }, None).unwrap();
    assert_eq!(fanout.input_upload_bytes, size_of_val(source.data()) as u64);
    assert_eq!(fanout.reused_input_bytes, size_of_val(output.data()) as u64);
    let (_, sibling) = executor.directional_warp(&source, &output, sampling, None).unwrap();
    assert_eq!(sibling.input_upload_bytes, 0);
    assert_eq!(sibling.reused_input_bytes, fanout.input_upload_bytes + fanout.reused_input_bytes);
    assert!(executor.directional_warp(&source, &source, WarpSampling { destination: OutputFormat::F16, ..sampling }, None).is_none());
    let hdr = Image::gray(32, 32, |_, _| 1.25);
    assert!(executor.directional_warp(&source, &hdr, sampling, None).is_none());
    let tiny = Image::gray(32, 32, |_, _| f32::from_bits(1));
    assert!(executor.directional_warp(&source, &tiny, sampling, None).is_none());
    assert!(executor.directional_warp(&source, &source, sampling, Some(&AtomicBool::new(true))).is_none());
}

// Generated channel patterns are original to this test. The ignored replay requires a
// real GPU compute submission and fails on a missing adapter
#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires compute dispatch on a physical or software adapter")]
fn normalized_filters_match_every_stored_channel_and_recover_after_device_loss() {
    let executor = NativeFilters { force: true, ..Default::default() };
    let mut input = Image::generate(64, 32, Kind::Color, |x, y| {
        std::array::from_fn(|c| (((x * 131 + y * 719 + (c as u32 * 37)).wrapping_mul(2_654_435_761)) >> 16) as f32 / 65535.0)
    })
    .with_integer_sampling(true);
    let vars = BTreeMap::from([("$tiling".into(), materialcraft_core::Value::Int(1))]);
    let cancel = AtomicBool::new(false);

    for (name, format, intensity, angle) in
        [("blur", OutputFormat::U16, 31.75, 0.0), ("directional_blur", OutputFormat::U8, 24.25, 0.25), ("blur", OutputFormat::U8, 27.25, 0.0)]
    {
        let def = find(name).unwrap();
        let params = resolve_params(
            def,
            &BTreeMap::from([("intensity".into(), materialcraft_core::Value::Float(intensity)), ("angle".into(), materialcraft_core::Value::Float(angle))]),
        );
        let images = [Some(input.clone())];
        let ctx = CookContext {
            w: input.width(),
            h: input.height(),
            seed: 72,
            tile: true,
            inputs: &images,
            input_formats: &[OutputFormat::U16],
            params: &params,
            vars: &vars,
            resource: &|_| None,
            format,
        };
        let expected = output_precision::apply((def.cook)(&ctx).unwrap().remove(0), format);
        let mut dispatches = 0;
        let mut dispatch = |image: &Image, axes: &[BlurAxis], format| {
            let (result, adapter) = executor.execute(image, axes, format, Some(&cancel)).expect("GPU dispatch and readback required");
            println!("{name} {format:?} on {}", adapter.adapter);
            dispatches += 1;
            Ok(Some(result))
        };
        let result = if name == "blur" {
            materialcraft_nodes::atomic::blur_with(&ctx, &mut dispatch)
        } else {
            materialcraft_nodes::atomic::directional_blur_with(&ctx, &mut dispatch)
        }
        .unwrap()
        .remove(0);

        assert_eq!(dispatches, 1);
        assert!(result.integer_sampling());
        assert_eq!(result.data(), expected.data());
        input = if format == OutputFormat::U8 { result.to_gray().with_integer_sampling(true) } else { result };
    }

    let passes = [BlurAxis { reach: 7.75, horizontal: true, tile: true }];
    assert!(executor.execute(&input, &passes, OutputFormat::F16, None).is_none());
    let (resident, _) = executor.execute(&input, &passes, OutputFormat::U16, None).unwrap();
    let hdr = Image::filled(input.width(), input.height(), input.kind(), [2.0; 4]).with_integer_sampling(true);
    assert!(executor.execute(&hdr, &passes, OutputFormat::U16, None).is_none());
    let (_, reused) = executor.execute(&resident, &passes, OutputFormat::U16, None).unwrap();
    assert_eq!(reused.input_upload_bytes, 0, "a declined job must leave the previous device output available");
    cancel.store(true, Ordering::Relaxed);
    assert!(executor.execute(&input, &passes, OutputFormat::U16, Some(&cancel)).is_none());

    {
        let mut slot = executor.device.state.lock().unwrap();
        let (device, _) = slot.acquire(true, false, None).unwrap();
        let cancelled_job = device.submit(&input, &passes, 65535, || false).unwrap();
        assert!(cancelled_job.finish(&device.opened, input.width(), input.height(), input.kind(), || true).is_none());

        let submission = device.submit(&input, &passes, 65535, || false).unwrap();
        device.opened.device.destroy();
        device.opened.health.probe(&device.opened.device);
        assert!(submission.finish(&device.opened, input.width(), input.height(), input.kind(), || false).is_none());
    }

    // The first cook observing loss declines, and the next opens a fresh device
    assert!(executor.execute(&input, &passes, OutputFormat::U16, None).is_none());
    let (recovered, _) = executor.execute(&input, &passes, OutputFormat::U16, None).unwrap();
    assert_eq!(recovered.data(), resident.data());

    {
        let mut slot = executor.device.state.lock().unwrap();
        let (device, _) = slot.acquire(true, false, None).unwrap();
        device.opened.health.mark(craft_gpu_device::Fault::Error(craft_gpu_device::OUT_OF_MEMORY.into()));
    }
    assert!(executor.execute(&input, &passes, OutputFormat::U16, None).is_none());
    let (retried, _) = executor.execute(&input, &passes, OutputFormat::U16, None).unwrap();
    assert_eq!(retried.data(), resident.data());
}

/// Pause at each ownership boundary when an external WDDM recorder is attached.
#[test]
#[ignore = "physical compute cancellation and memory replay"]
fn repeated_post_submission_cancellation_recovers_the_same_pixels() {
    use std::io::{self, Write};
    use std::time::Instant;
    let recording = std::env::var_os("MC_FILTER_MEMORY_CHECKPOINTS").is_some();
    let checkpoint = |stage: &str| {
        if recording {
            println!("gpu-checkpoint {stage}");
            io::stdout().flush().unwrap();
            assert!(io::stdin().read_line(&mut String::new()).unwrap() > 0, "memory recorder disconnected at {stage}");
        }
    };
    let executor = NativeFilters { force: true, ..Default::default() };
    let input = Image::gray(1024, 1024, |x, y| f32::from(((x * 73) ^ (y * 251)) as u16) / 65535.0).with_integer_sampling(true);
    let passes = [BlurAxis { reach: 7.75, horizontal: true, tile: true }];
    checkpoint("before-open");
    let (reference, initial) = executor.execute(&input, &passes, OutputFormat::U16, None).expect("GPU completion required");
    println!("gpu-cancel-adapter {}", initial.adapter);
    checkpoint("warm");
    {
        let mut slot = executor.device.state.lock().unwrap();
        let (device, _) = slot.acquire(true, false, None).unwrap();
        for attempt in 1..=8 {
            let start = Instant::now();
            let job = device.submit(&input, &passes, 65535, || false).unwrap();
            assert!(job.dispatches > 0);
            if attempt == 1 {
                checkpoint("submitted");
            }
            assert!(device.finish(job, start, [input.width(), input.height()], input.kind(), || true).is_none());
            if attempt == 1 {
                checkpoint("drained-one");
            }
        }
    }
    checkpoint("drained-eight");
    let (retry, completed) = executor.execute(&input, &passes, OutputFormat::U16, None).unwrap();
    assert_eq!(completed.adapter, initial.adapter);
    assert!(completed.dispatches > 0 && retry.data() == reference.data());
    checkpoint("recovered");
    drop(executor);
    checkpoint("closed");
}

#[test]
#[ignore = "requires a compute adapter for a resource-limited device"]
fn oversized_dispatch_declines_before_allocation_and_the_device_accepts_the_next_job() {
    use craft_gpu_device::{Preference, Request, open};

    let axis = [BlurAxis { reach: 7.25, horizontal: false, tile: false }];
    let image = |width, height| Image::gray(width, height, |x, y| ((x ^ y) % width) as f32 / width as f32).with_integer_sampling(true);

    // A 256² gray plane fills the 256 KiB binding exactly
    // A fifth storage slot admits it and declines one more row, and four slots must also fit the reduced levels
    for (slots, admitted, declined) in [(wgpu::Limits::default().max_storage_buffers_per_shader_stage, [256, 256], [256, 257]), (4, [32, 32], [256, 256])] {
        let limits = wgpu::Limits { max_storage_buffer_binding_size: 1 << 18, max_storage_buffers_per_shader_stage: slots, ..Default::default() };
        let request = Request { limits: Some(limits), ..Default::default() };
        let opened = open(&super::blur_device::filter_instance().unwrap(), None, &Preference::Auto, &request).unwrap();
        let mut device = BlurDevice::from_opened(opened, true).unwrap();
        assert!(device.filter(&image(declined[0], declined[1]), &axis, 65535, || false).is_none(), "{slots} storage slots");
        assert!(device.filter(&image(admitted[0], admitted[1]), &axis, 65535, || false).is_some(), "{slots} storage slots");
        let sampling = WarpSampling { step: [-0.7, 0.3], tiling: [true, false], destination: OutputFormat::U16 };
        let map = image(32, 32);
        let warp = [GrayFilter::DirectionalWarp { source: 0, map: 1, sampling }];
        assert!(device.filters(&[&image(512, 512), &map], &warp, &map, &|| false).is_none(), "{slots} storage slots");
        assert!(device.filters(&[&map, &map], &warp, &map, &|| false).is_some(), "{slots} storage slots");
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn mixed_and_individual_grayscale_fx_map_shapes_match_cpu() {
    use materialcraft_core::{PatternGraph, PatternNodeKind, Value};
    use materialcraft_nodes::atomic::{ComputedImage, MaterialImage};

    let executor = NativeFilters::new(true, None);
    let def = find("fx_map").unwrap();
    let mut failures = Vec::new();

    for pattern in 2..=20 {
        let mixed = pattern == 19;
        let hard_center = pattern == 20;
        let cases = if hard_center { &[(0.0, 1.0, 0), (0.1375, 1.0, 0)][..] } else { &[(0.0, 0.41, 0), (0.1375, 0.71, 2), (0.25, 1.0, 0)] };
        let mut draws = false;
        for &(rotation, variation, blend) in cases {
            let (width, height, size, offset, tile) =
                if hard_center { (32, 32, [0.125; 2], [-0.453125, 0.0], false) } else { (128, 64, [0.73, 0.81], [0.33, -0.07], true) };
            let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
            if mixed {
                for (slot, pattern) in [2, 6, 9, 18].into_iter().enumerate() {
                    let child = graph.add(PatternNodeKind::Quadrant).unwrap();
                    graph.nodes[0].children[slot] = Some(child);
                    graph.nodes[slot + 1].parameters = BTreeMap::from([
                        ("patterntype".into(), Value::Int(pattern)),
                        ("patternrotation".into(), Value::Float(rotation)),
                        ("patternsize".into(), Value::Float2([1.37, 1.48])),
                        ("patternsuppl".into(), Value::Float(variation)),
                        ("blendingmode".into(), Value::Int(2)),
                        ("opacity".into(), Value::Float4([0.63, 0.63, 0.63, 1.0])),
                    ]);
                }
            }
            graph.nodes[0].parameters = BTreeMap::from([
                (
                    "patterntype".into(),
                    Value::Int(if mixed {
                        17
                    } else if hard_center {
                        12
                    } else {
                        pattern
                    }),
                ),
                ("patternsize".into(), Value::Float2(size)),
                ("frameoffset".into(), Value::Float2(offset)),
                ("patternrotation".into(), Value::Float(rotation)),
                ("patternsuppl".into(), Value::Float(variation)),
                ("blendingmode".into(), Value::Int(blend)),
                ("opacity".into(), Value::Float4([0.43, 0.43, 0.43, 1.0])),
            ]);
            let params = resolve_params(
                def,
                &BTreeMap::from([
                    ("pattern".into(), Value::PatternGraph(Box::new(graph))),
                    ("background".into(), Value::Float4([0.07; 4])),
                    ("color_mode".into(), Value::Bool(false)),
                ]),
            );
            let vars = BTreeMap::from([("$tiling".into(), Value::Int(if tile { 3 } else { 0 }))]);
            let ctx = CookContext {
                w: width,
                h: height,
                seed: 1,
                format: OutputFormat::U16,
                tile,
                inputs: &[],
                input_formats: &[],
                params: &params,
                vars: &vars,
                resource: &|_| None,
            };
            let reference = output_precision::apply((def.cook)(&ctx).unwrap().remove(0), ctx.format);
            let (actual, _, stats) = materialcraft_nodes::pattern::cook_with_executor(&ctx, &[], false, ctx.format, None, Some(&executor), None).unwrap();
            draws |= reference.data().iter().any(|&pixel| pixel != reference.data()[0]);
            let stats = stats.expect("an eligible procedural pattern must dispatch on the GPU");
            assert_eq!((stats.dispatches, stats.readback_bytes), (1, 0), "GPU path for {pattern}/{rotation}/{variation}");
            let ComputedImage::Device(plane) = actual else { panic!("pattern output must remain on the device") };
            let expected_bins = if pattern == 2 && rotation == 0.0 {
                let background = MaterialImage::new([width, height], Kind::Gray, ctx.format, Arc::clone(&plane), || None);
                let without_host_background = CookContext { inputs: &[None], input_formats: &[ctx.format], ..ctx };
                let (second, _, stats) = materialcraft_nodes::pattern::cook_with_executor(
                    &without_host_background,
                    &[],
                    false,
                    ctx.format,
                    Some(&background),
                    Some(&executor),
                    None,
                )
                .unwrap();
                assert!(matches!(second, ComputedImage::Device(_)));
                assert!(background.ready_host().is_none());
                let stats = stats.unwrap();
                assert_eq!(stats.reused_input_bytes, u64::from(width) * u64::from(height) * 4);
                assert_eq!(stats.readback_bytes, 0);
                Some(plane.histogram().expect("Levels can read bin counts from the device"))
            } else {
                None
            };
            let actual = plane.download().unwrap();
            if let Some(histogram) = expected_bins {
                let mut bins = [0; 256];
                for &sample in actual.data() {
                    bins[(sample * 255.0).round() as usize] += 1;
                }
                assert_eq!(histogram, [bins]);
            }
            let code = |sample: f32| (sample * 65535.0).round() as u32;
            let (pixel, maximum) = actual
                .data()
                .iter()
                .zip(reference.data())
                .enumerate()
                .map(|(i, (&a, &b))| {
                    assert!(a.is_finite() && b.is_finite());
                    (i, code(a).abs_diff(code(b)))
                })
                .max_by_key(|&(_, diff)| diff)
                .unwrap();
            if maximum > 2 {
                failures.push((pattern, rotation, variation, pixel, maximum));
            }
        }
        assert!(draws, "the test never drew a visible stamp for {pattern}");
    }

    assert!(failures.is_empty(), "CPU/GPU differences (pattern, rotation, variation, pixel, U16 codes): {failures:?}");
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn gray_filter_plan_reuses_packed_inputs_without_expanding_host_storage() {
    let executor = NativeFilters::new(true, None);
    let packed = |stride: u16| {
        let codes = (0_u16..4096).map(|i| i.wrapping_mul(stride)).collect();
        Image::from_unorm16(64, 64, Kind::Gray, codes, &craft_texture::Limits::default()).unwrap()
    };
    let foreground = packed(17);
    let background = packed(113);
    let input_bytes = foreground.storage_bytes() + background.storage_bytes();
    let filters = [
        GrayFilter::Switch { foreground: 0, background: 1, opacity: 0.25, destination: OutputFormat::U16 },
        GrayFilter::Switch { foreground: 2, background: 1, opacity: 0.75, destination: OutputFormat::U16 },
    ];
    let store = |image| output_precision::apply(image, OutputFormat::U16);
    let first = store(Image::gray(64, 64, |x, y| {
        let a = foreground.get_gray(i64::from(x), i64::from(y), false);
        let b = background.get_gray(i64::from(x), i64::from(y), false);
        b.mul_add(0.75, a * 0.25)
    }));
    let expected = store(Image::gray(64, 64, |x, y| {
        let a = first.get_gray(i64::from(x), i64::from(y), false);
        let b = background.get_gray(i64::from(x), i64::from(y), false);
        b.mul_add(0.25, a * 0.75)
    }));

    let inputs = [&foreground, &background];
    let (actual, cold) = executor.gray_filters(&inputs, &filters, None).unwrap();
    let (again, warm) = executor.gray_filters(&inputs, &filters, None).unwrap();

    assert_eq!(cold.dispatches, 2);
    assert_eq!(cold.input_upload_bytes, 2 * 64 * 64 * 4);
    assert_eq!(cold.readback_bytes, 64 * 64 * 4);
    assert_eq!(warm.input_upload_bytes, 0);
    assert_eq!(warm.reused_input_bytes, cold.input_upload_bytes);
    assert_eq!(foreground.storage_bytes() + background.storage_bytes(), input_bytes);
    assert_eq!(actual, expected);
    assert_eq!(again, expected);
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn oblique_directional_blur_keeps_its_normalized_result_on_device() {
    use craft_gpu_device::{Preference, Request, open};
    use materialcraft_core::Value;

    let limits = wgpu::Limits { max_storage_buffer_binding_size: 1 << 18, max_storage_buffers_per_shader_stage: 4, ..Default::default() };
    let request = Request { limits: Some(limits), ..Default::default() };
    let opened = open(&super::blur_device::filter_instance().unwrap(), None, &Preference::Auto, &request).unwrap();
    let executor = NativeFilters::new(true, None);
    *executor.device.state.lock().unwrap() = FilterDeviceState::Ready(Box::new(BlurDevice::from_opened(opened, true).unwrap()));
    let definition = find("directional_blur").unwrap();
    let source = Image::gray(128, 64, |x, y| (((x ^ y) * 719 + y * 151) % 65536) as f32 / 65535.0).with_integer_sampling(true);
    let variables = BTreeMap::new();
    let inputs = [Some(source.clone())];
    let material = [Some(MaterialInput::Host(&source))];

    for (angle, format) in [(0.081, OutputFormat::U16), (0.214, OutputFormat::U16), (-0.329, OutputFormat::U8), (0.125, OutputFormat::U16)] {
        let parameters = resolve_params(definition, &BTreeMap::from([("angle".into(), Value::Float(angle)), ("intensity".into(), Value::Float(42.0))]));
        let context = CookContext {
            w: 128,
            h: 64,
            format,
            seed: 0,
            tile: true,
            inputs: &inputs,
            input_formats: &[OutputFormat::U16],
            params: &parameters,
            resource: &|_| None,
            vars: &variables,
        };
        let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);
        let (pass, kind) = MaterialPass::prepare(definition.id, &context, &material).expect("an oblique normalized blur must have a GPU pass");
        let (plane, stats) = executor.material_pass(&pass, &material, [128, 64], kind, format, None).expect("the GPU must publish a resident result");
        assert_eq!(stats.readback_bytes, 0);
        assert!(stats.dispatches > 2, "the pass must shear, blur and undo the shear");
        let actual = plane.download().unwrap();
        let mismatches = actual.data().iter().zip(expected.data()).filter(|(actual, expected)| actual.to_bits() != expected.to_bits()).count();
        assert_eq!(mismatches, 0, "angle {angle} at {format:?}");
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn resident_blur_reads_its_shared_input_in_place_and_matches_the_cpu() {
    use craft_gpu_device::{Preference, Request, open};
    use materialcraft_core::Value;
    use materialcraft_nodes::atomic::MaterialImage;

    let definition = find("blur").unwrap();
    let source = Image::gray(128, 64, |x, y| (((x ^ y) * 719 + y * 151) % 65536) as f32 / 65535.0).with_integer_sampling(true);
    let parameters = resolve_params(definition, &BTreeMap::from([("intensity".into(), Value::Float(16.0))]));
    let variables = BTreeMap::new();
    let inputs = [Some(source.clone())];
    let context = CookContext {
        w: 128,
        h: 64,
        format: OutputFormat::U16,
        seed: 0,
        tile: true,
        inputs: &inputs,
        input_formats: &[OutputFormat::U16],
        params: &parameters,
        resource: &|_| None,
        vars: &variables,
    };
    let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), OutputFormat::U16);
    let bytes = size_of_val(source.data()) as u64;
    let oblique = find("directional_blur").unwrap();
    let oblique_parameters = resolve_params(oblique, &BTreeMap::from([("angle".into(), Value::Float(0.214)), ("intensity".into(), Value::Float(42.0))]));
    let oblique_context = CookContext { params: &oblique_parameters, ..context };
    let oblique_expected = output_precision::apply((oblique.cook)(&oblique_context).unwrap().remove(0), OutputFormat::U16);

    // A fifth storage slot reads level zero in place, and four slots keep the input and inter-axis copies
    for (slots, copied) in [(wgpu::Limits::default().max_storage_buffers_per_shader_stage, 0), (4, 2 * bytes)] {
        let limits = wgpu::Limits { max_storage_buffers_per_shader_stage: slots, ..Default::default() };
        let request = Request { limits: Some(limits), ..Default::default() };
        let opened = open(&super::blur_device::filter_instance().unwrap(), None, &Preference::Auto, &request).unwrap();
        let device = BlurDevice::from_opened(opened, true).unwrap();
        let shared = device.device_plane(upload_plane(&device.opened.device, "Shared blur input", &source).unwrap(), [128, 64], Kind::Gray);
        let resident = MaterialImage::new([128, 64], Kind::Gray, OutputFormat::U16, shared, || None);
        let executor = NativeFilters::new(true, None);
        *executor.device.state.lock().unwrap() = FilterDeviceState::Ready(Box::new(device));
        let material = [Some(MaterialInput::Device(&resident))];
        let (pass, kind) = MaterialPass::prepare(definition.id, &context, &material).expect("a resident normalized blur must have a GPU pass");
        let (plane, stats) =
            executor.material_pass(&pass, &material, [128, 64], kind, OutputFormat::U16, None).expect("the GPU must publish a resident result");
        assert_eq!(stats.device_copy_bytes, copied, "{slots} storage slots");
        assert_eq!(plane.download().unwrap().data(), expected.data(), "{slots} storage slots");
        assert_eq!(resident.plane.download().unwrap().data(), source.data(), "the shared input must stay unchanged");

        // The sheared base is a plane of its own and needs no copy on either variant
        let host = [Some(MaterialInput::Host(&source))];
        let (pass, kind) = MaterialPass::prepare(oblique.id, &oblique_context, &host).expect("an oblique normalized blur must have a GPU pass");
        let (plane, stats) = executor.material_pass(&pass, &host, [128, 64], kind, OutputFormat::U16, None).expect("the GPU must publish a resident result");
        assert_eq!(stats.device_copy_bytes, 0, "{slots} storage slots");
        assert_eq!(plane.download().unwrap().data(), oblique_expected.data(), "{slots} storage slots");
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn packed_material_uploads_preserve_channels_and_reuse_native_storage() {
    let executor = NativeFilters::new(true, None);
    let limits = craft_texture::Limits::default();
    let pass = MaterialPass::Shuffle { selectors: [0, 1, 2, 3], tile: false };

    for kind in [Kind::Gray, Kind::Color] {
        let width = 256;
        let height = 256 / kind.channels() as u32;
        for image in [
            Image::from_unorm8(width, height, kind, (0..=u16::MAX).map(|i| i as u8).collect(), &limits).unwrap(),
            Image::from_unorm16(width, height, kind, (0..=u16::MAX).collect(), &limits).unwrap(),
        ] {
            let inputs = [Some(MaterialInput::Host(&image))];
            let run = || executor.material_pass(&pass, &inputs, [width, height], kind, OutputFormat::U16, None).unwrap();
            let (first, cold) = run();
            let (second, warm) = run();

            assert!(cold.input_upload_bytes < plane_bytes(&image) as u64);
            assert_eq!(warm.input_upload_bytes, 0);
            assert_eq!(warm.reused_input_bytes, cold.input_upload_bytes);
            let checkpoint = first.download().unwrap();
            assert_eq!(checkpoint, image);
            assert_eq!(second.download().unwrap(), image);
            assert!(image.pixel_allocation().2, "upload should leave packed host storage intact");

            let (restored, transfer) = executor.restore_preview(&checkpoint, None).unwrap();
            assert_eq!(transfer.input_upload_bytes, first.bytes());
            assert_eq!(restored.download().unwrap(), checkpoint);
            assert_eq!(transfer.dispatches, 0);
        }
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn pixel_filters_keep_normalized_color_and_grayscale_on_device() {
    use materialcraft_core::Value;

    let mut executor = NativeFilters::new(true, None);
    let [width, height] = [64, 32];
    let code = |n: u32| (n % 65536) as f32 / 65535.0;
    let gray = Image::gray(width, height, |x, y| code(x * 127 + y * 889)).with_integer_sampling(true);
    let color = Image::generate(width, height, Kind::Color, |x, y| {
        let v = x * 271 + y * 1189;
        if x % 4 == 0 { [code(v), code(v + 1), code(v + 2), code(v + 77)] } else { [code(v), code(2 * v), code(4 * v), code(15 * v)] }
    })
    .with_integer_sampling(true);
    let vars = BTreeMap::from([("$tiling".into(), Value::Int(1))]);
    let ramp = output_precision::apply(Image::generate(7, 5, Kind::Color, |x, y| [x as f32 / 6.0, y as f32 / 4.0, 0.6, 0.4]), OutputFormat::U16);
    let curve = materialcraft_core::Curve { points: [(0.0, 0.2), (0.25, 0.75), (1.0, 0.4)].map(|(x, y)| materialcraft_core::CurvePoint::new(x, y)).into() };
    for (name, settings, images) in [
        ("curve", BTreeMap::from([("curve".into(), Value::Curve(curve.clone()))]), [Some(gray.clone()), None]),
        ("curve", BTreeMap::from([("curve".into(), Value::Curve(curve))]), [Some(color.clone()), None]),
        ("gradient_dynamic", BTreeMap::from([("position".into(), Value::Float(0.23))]), [Some(gray.clone()), Some(ramp.clone())]),
        (
            "gradient_dynamic",
            BTreeMap::from([("position".into(), Value::Float(0.71)), ("orientation".into(), Value::Enum(1))]),
            [Some(gray.clone()), Some(ramp.clone())],
        ),
        ("channels_shuffle", BTreeMap::from([("alpha".into(), Value::Enum(4))]), [Some(color.clone()), Some(ramp)]),
        ("blend", BTreeMap::from([("mode".into(), Value::Enum(1))]), [None, Some(color.clone())]),
        ("blend", BTreeMap::new(), [Some(color.clone()), None]),
        ("blend", BTreeMap::new(), [Some(gray.clone()), Some(color.clone())]),
        ("levels", BTreeMap::from([("in_mid".into(), Value::Float4([0.6, 0.3, 0.7, 0.45]))]), [Some(color.clone()), None]),
        ("levels", BTreeMap::from([("out_low".into(), Value::Float(0.13))]), [Some(gray.clone()), None]),
        (
            "grayscale_conversion",
            BTreeMap::from([("flatten_alpha".into(), Value::Bool(true)), ("matte".into(), Value::Float(0.41))]),
            [Some(color.clone()), None],
        ),
        (
            "channels_shuffle",
            BTreeMap::from([("alpha".into(), Value::Enum(3)), ("green".into(), Value::Enum(5)), ("blue".into(), Value::Enum(6))]),
            [Some(gray.clone()), Some(color.clone())],
        ),
        ("sharpen", BTreeMap::from([("intensity".into(), Value::Float(0.6))]), [Some(color.clone()), None]),
        ("sharpen", BTreeMap::new(), [Some(gray.clone()), None]),
        (
            "hsl",
            BTreeMap::from([("hue".into(), Value::Float(0.35)), ("saturation".into(), Value::Float(0.59)), ("lightness".into(), Value::Float(0.63))]),
            [Some(color.clone()), None],
        ),
    ] {
        let definition = find(name).unwrap();
        let params = resolve_params(definition, &settings);
        let context = CookContext {
            w: width,
            h: height,
            seed: 0,
            format: OutputFormat::U16,
            tile: false,
            inputs: &images,
            input_formats: &[OutputFormat::U16; 2],
            params: &params,
            vars: &vars,
            resource: &|_| None,
        };
        let resident = images.each_ref().map(|slot| slot.as_ref().map(MaterialInput::Host));
        let (pass, kind) = MaterialPass::prepare(name, &context, &resident).expect("a normalized same-size image must have a GPU pass");
        let (plane, execution) = executor.material_pass(&pass, &resident, [width, height], kind, context.format, None).unwrap();
        assert_eq!((execution.dispatches, execution.readback_bytes), (1, 0));
        let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), context.format);
        let actual = plane.download().unwrap();
        assert_eq!(actual.kind(), expected.kind());
        let delta = actual.data().iter().zip(expected.data()).map(|(&actual, &expected)| (actual - expected).abs()).fold(0.0, f32::max);
        assert!(delta <= 1.01 / 65535.0, "{name} {kind:?} exceeds one U16 level: {delta}");
    }

    let size = [width, height];
    let uniform = MaterialPass::Uniform { color: [0.27; 4] };
    let (plane, _) = executor.material_pass(&uniform, &[], size, Kind::Gray, OutputFormat::U16, None).unwrap();
    let input = materialcraft_nodes::atomic::MaterialImage::new(size, Kind::Gray, OutputFormat::U16, plane, || None);
    executor.force = false;
    let pass = MaterialPass::Sharpen { weights: [1.0, 1.0, 5.0], tile: [true; 2] };
    let (_, execution) = executor
        .material_pass(&pass, &[Some(MaterialInput::Device(&input))], size, Kind::Gray, OutputFormat::U16, None)
        .expect("an already resident preview stays on the GPU at small sizes");
    assert_eq!(execution.input_upload_bytes, 0);
    assert!(input.ready_host().is_none());
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn preview_histogram_samples_both_tones_in_periodic_images() {
    let executor = NativeFilters::new(true, None);
    let shader = PixelShader {
        source: "fn evaluate_pixel(p: vec2f) -> f32 { let xy = vec2u(p * 512.0); return f32((xy.x + xy.y) & 1u); }".into(),
        uniforms: Vec::new(),
        images: Vec::new(),
        grey: true,
    };
    let (plane, execution) = executor.pixel_processor(&shader, [512; 2], OutputFormat::U16, None).unwrap();
    assert_eq!(execution.readback_bytes, 0);
    let bins = plane.histogram().unwrap();
    assert_eq!(bins[0].iter().sum::<u32>(), 256 * 256);
    assert!(bins[0][0].abs_diff(bins[0][255]) < 2048);
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn material_warps_keep_the_displacement_and_the_output_resident() {
    use materialcraft_core::Value;
    use materialcraft_nodes::atomic::MaterialImage;

    let mut executor = NativeFilters::new(true, None);
    let size = [64, 32];
    let code = |n: u32| (n % 65536) as f32 / 65535.0;
    let color = Image::generate(size[0], size[1], Kind::Color, |x, y| {
        let v = x * 271 + y * 1189;
        [code(v), code(2 * v), code(4 * v), code(15 * v)]
    })
    .with_integer_sampling(true);
    let shader = PixelShader {
        source: "fn evaluate_pixel(p: vec2f) -> f32 { return fract(p.x * 4.0 + p.y * 3.0); }".into(),
        uniforms: Vec::new(),
        images: Vec::new(),
        grey: true,
    };
    let (map, _) = executor.pixel_processor(&shader, size, OutputFormat::U16, None).unwrap();
    let host = map.download().unwrap();
    let map = MaterialImage::new(size, Kind::Gray, OutputFormat::U16, map, || None);
    let vars = BTreeMap::from([("$tiling".into(), Value::Int(1)), ("$pixelratio".into(), Value::Int(0))]);
    executor.force = false;
    for (name, nearest) in [("directional_warp", false), ("warp", false), ("warp", true)] {
        let definition = find(name).unwrap();
        let parameters = resolve_params(
            definition,
            &BTreeMap::from([("intensity".into(), Value::Float(11.13)), ("angle".into(), Value::Float(-0.2)), ("nearest".into(), Value::Bool(nearest))]),
        );
        let images = [Some(color.clone()), Some(host.clone())];
        let context = CookContext {
            w: size[0],
            h: size[1],
            seed: 0,
            format: OutputFormat::U16,
            tile: false,
            inputs: &images,
            input_formats: &[OutputFormat::U16; 2],
            params: &parameters,
            vars: &vars,
            resource: &|_| None,
        };
        let resident = [Some(MaterialInput::Host(&color)), Some(MaterialInput::Device(&map))];
        let (pass, kind) = MaterialPass::prepare(name, &context, &resident).unwrap();
        let (plane, execution) = executor.material_pass(&pass, &resident, size, kind, context.format, None).unwrap();
        assert_eq!(execution.readback_bytes, 0);
        assert!(execution.reused_input_bytes >= 64 * 32 * 4);
        assert!(map.ready_host().is_none());
        let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), context.format);
        let actual = plane.download().unwrap();
        let delta = actual.data().iter().zip(expected.data()).map(|(&actual, &expected)| (actual - expected).abs()).fold(0.0, f32::max);
        assert!(delta <= 1.01 / 65535.0, "{name} nearest={nearest}: {delta}");
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn material_filters_keep_normalized_intermediates_on_the_device() {
    use materialcraft_core::Value;
    use materialcraft_nodes::atomic::MaterialImage;

    let executor = NativeFilters::new(true, None);
    let source = Image::gray(128, 64, |x, y| ((x * 719 + y * 151) % 65536) as f32 / 65535.0).with_integer_sampling(true);
    let mut cpu = vec![source.clone()];
    let mut results = Vec::new();
    let defaults = BTreeMap::new();

    for (definition, params, pipeline_inputs) in [
        ("blend", BTreeMap::from([("mode".into(), Value::Enum(1)), ("opacity".into(), Value::Float(0.17))]), [Some(0), Some(0), None]),
        ("levels", BTreeMap::from([("in_mid".into(), Value::Float4([0.3; 4]))]), [Some(1), None, None]),
        ("blur", BTreeMap::from([("intensity".into(), Value::Float(16.0))]), [Some(2), None, None]),
        ("gradient_map", BTreeMap::from([("interpolation".into(), Value::Enum(1))]), [Some(3), None, None]),
        ("normal", BTreeMap::from([("height_alpha".into(), Value::Bool(true)), ("intensity".into(), Value::Float(1.7))]), [Some(2), None, None]),
        ("blend", BTreeMap::from([("mode".into(), Value::Enum(2)), ("opacity".into(), Value::Float(0.39))]), [Some(4), Some(5), Some(3)]),
    ] {
        let definition = find(definition).unwrap();
        let parameters = resolve_params(definition, &params);
        let images = pipeline_inputs.map(|slot| slot.map(|i| cpu[i].clone()));
        let context = CookContext {
            w: 128,
            h: 64,
            format: OutputFormat::U16,
            seed: 0,
            tile: true,
            inputs: &images,
            input_formats: &[OutputFormat::U16; 3],
            params: &parameters,
            resource: &|_| None,
            vars: &defaults,
        };
        let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), OutputFormat::U16);
        let inputs =
            pipeline_inputs.map(|slot| slot.map(|slot| if slot == 0 { MaterialInput::Host(&source) } else { MaterialInput::Device(&results[slot - 1]) }));
        let (pass, kind) = MaterialPass::prepare(definition.id, &context, &inputs).unwrap();
        let (plane, stats) = executor.material_pass(&pass, &inputs, [128, 64], kind, OutputFormat::U16, None).unwrap();
        assert_eq!(stats.readback_bytes, 0, "an intermediate must remain on the device");
        if results.len() == 5 {
            assert_eq!(stats.input_upload_bytes, 0, "both RGBA inputs and the mask are already on the device");
            assert_eq!(stats.reused_input_bytes, 128 * 64 * (8 + 8 + 4));
        }
        cpu.push(expected);
        results.push(MaterialImage::new([128, 64], kind, OutputFormat::U16, plane, || None));
    }

    let side = 32;
    let last = results.last().unwrap();
    let thumbnail = last.plane.thumbnail(side).unwrap();
    let expected = cpu.last().unwrap().resize(side, side, true);
    assert!(last.ready_host().is_none(), "requesting a thumbnail must not read the full plane");
    assert_eq!(thumbnail.len(), (side * side * 4) as usize);
    assert!(thumbnail.into_iter().zip(expected.data()).all(|(byte, expected)| byte.abs_diff((expected * 255.0 + 0.5) as u8) <= 1));

    for image in &results {
        let downloaded = image.plane.download().unwrap();
        for (uv, bilinear, repeat) in [([-0.54, 1.24], false, false), ([0.43, 0.61], false, true), ([-0.001, 1.002], true, true), ([0.18, 0.71], true, false)] {
            let expected = materialcraft_nodes::sample_uniform(&downloaded, uv, OutputFormat::U16, bilinear, repeat);
            let (sample, bytes) = image.sample_uniform(uv, OutputFormat::U16, bilinear, repeat, None).unwrap();
            assert_eq!(sample.map(f32::to_bits), expected.map(f32::to_bits));
            let stride = if downloaded.is_gray() { 4 } else { 8 };
            assert_eq!(bytes, stride * if bilinear { 4 } else { 1 });
        }
        assert!(image.ready_host().is_none(), "reading texels must not populate the host plane");
    }

    for (image, expected) in results.iter().zip(&cpu[1..]) {
        let got = image.host().unwrap();
        assert_eq!(got.kind(), expected.kind());
        assert!(got.integer_sampling());
        let worst = got.data().iter().zip(expected.data()).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(worst <= 1.01 / 65535.0, "stored channel error {worst}");
    }
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn normal_matches_each_stored_channel_across_shallow_and_steep_slopes() {
    let executor = NativeFilters::new(true, None);

    // Vary both partial derivatives across the image to hit U16 rounding boundaries
    let height = Image::gray(128, 128, |x, y| ((x * (113 + y * 223) + y * 7937) & 65535) as f32 / 65535.0).with_integer_sampling(true);
    let inputs = [Some(MaterialInput::Host(&height))];
    for (intensity, directx, tile) in [(1.7, false, false), (16.0, true, true)] {
        let expected = materialcraft_nodes::atomic::height_to_normal(&height, intensity, directx, tile, true);
        let expected = output_precision::apply(expected, OutputFormat::U16);
        let pass = MaterialPass::Normal { intensity, directx, tile, height_alpha: true };
        let (plane, _) = executor.material_pass(&pass, &inputs, [128, 128], Kind::Color, OutputFormat::U16, None).unwrap();
        let actual = plane.download().unwrap();
        let mismatch = actual.data().iter().zip(expected.data()).position(|(a, b)| a.to_bits() != b.to_bits());
        assert_eq!(mismatch, None, "first differing channel at intensity {intensity}");
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn blend_endpoints_preserve_resize_precision_and_undefined_inputs() {
    use materialcraft_core::Value;
    let executor = NativeFilters::new(true, None);
    let definition = find("blend").unwrap();
    let variables = BTreeMap::new();
    let source = Image::filled(8, 1, Kind::Gray, [1.0; 4]).with_integer_sampling(true);
    let ramp = Image::gray(2, 1, |x, _| (514 * x) as f32 / 65535.0).with_integer_sampling(true);
    let unknown = Image::gray(8, 1, |_, _| f32::NAN);
    for (mode, opacity, other, depth) in [(9, 0.0, ramp, OutputFormat::U16), (7, 1.0, unknown, OutputFormat::F32)] {
        let params = resolve_params(definition, &BTreeMap::from([("mode".into(), Value::Enum(mode)), ("opacity".into(), Value::Float(opacity))]));
        let images = [Some(source.clone()), Some(other)];
        let context = CookContext {
            w: 8,
            h: 1,
            seed: 1,
            format: OutputFormat::U8,
            tile: true,
            inputs: &images,
            input_formats: &[OutputFormat::U16, depth],
            params: &params,
            resource: &|_| None,
            vars: &variables,
        };
        let inputs = images.iter().map(|image| image.as_ref().map(MaterialInput::Host)).collect::<Vec<_>>();
        let result = MaterialPass::execute("blend", &context, &inputs, &executor, None);
        if depth == OutputFormat::F32 {
            assert!(result.is_none(), "a non-finite inactive branch cannot be skipped");
        } else {
            let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), context.format);
            assert_eq!(result.unwrap().1.download().unwrap().data(), expected.data());
        }
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn gradient_resize_rounds_once_before_choosing_the_table_tap() {
    let executor = NativeFilters::new(true, None);
    let input = Image::gray(2, 2, |x, y| [56295.0, 64222.0, 43500.0, 14946.0][(2 * y + x) as usize] / 65535.0).with_integer_sampling(true);
    let level = input.resize(4, 4, false).get(1, 1, false)[0];
    let table = Image::generate(256, 1, Kind::Color, |x, _| if x < 206 { [0.0; 4] } else { [1.0; 4] }).with_integer_sampling(true);
    let expected = table.sample_stored((level * 255.0 + 0.5) / 256.0, 0.5, false);
    let inputs = [Some(MaterialInput::Host(&input))];
    let (plane, _) = executor.material_pass(&MaterialPass::Gradient { table, tile: false }, &inputs, [4; 2], Kind::Color, OutputFormat::U16, None).unwrap();
    assert_eq!(plane.download().unwrap().get(1, 1, false), expected);
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn svg_blends_linear_pixels_and_preserves_empty_backgrounds() {
    use materialcraft_core::Value;
    let executor = NativeFilters::new(true, None);
    let definition = find("svg").unwrap();
    let variables = BTreeMap::new();
    let foreground = Image::generate(4, 8, Kind::Color, |x, y| [0.75, y as f32 / 8.0, 0.125, x as f32 / 4.0]);
    for (name, color, source) in
        [("layer", true, Some(Kind::Color)), ("layer", true, Some(Kind::Gray)), ("layer", false, Some(Kind::Gray)), ("layer", false, None), ("", true, None)]
    {
        let params = resolve_params(
            definition,
            &BTreeMap::from([
                ("resource".into(), Value::Text(name.into())),
                ("color_mode".into(), Value::Bool(color)),
                ("background".into(), Value::Float4([0.75, 0.25, 0.5, 0.0])),
            ]),
        );
        let format = OutputFormat::U16;
        let inputs = [source.map(|kind| output_precision::apply(Image::filled(16, 8, kind, [0.5, 0.25, 0.125, 0.5]), format))];
        let context = CookContext {
            w: 8,
            h: 8,
            seed: 1,
            format,
            tile: true,
            inputs: &inputs,
            input_formats: &[format],
            params: &params,
            resource: &|key| (key == "layer").then(|| foreground.clone()),
            vars: &variables,
        };
        let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);
        let sources = [inputs[0].as_ref().map(MaterialInput::Host)];
        let (kind, plane, stats) = MaterialPass::execute("svg", &context, &sources, &executor, None).unwrap();
        assert_eq!(kind, expected.kind());
        assert_eq!(stats.readback_bytes, 0);
        let result = plane.download().unwrap();
        assert_eq!(result.data().len(), expected.data().len());
        for (i, (actual, reference)) in result.data().iter().zip(expected.data()).enumerate() {
            assert!((actual - reference).abs() <= 1.01 / 65535.0, "{name} {source:?} {kind:?} sample {i}: {actual} vs {reference}");
        }
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn gradient_box_reduction_rounds_after_division() {
    let executor = NativeFilters::new(true, None);
    let input = Image::gray(3, 1, |x, _| [48797.0, 15756.0, 44289.0][x as usize] / 65535.0).with_integer_sampling(true);
    let level = input.resize(1, 1, false).get(0, 0, false)[0];
    let table = Image::generate(256, 1, Kind::Color, |x, _| if x < 142 { [0.0; 4] } else { [1.0; 4] }).with_integer_sampling(true);
    let expected = table.sample_stored((level * 255.0 + 0.5) / 256.0, 0.5, false);
    let inputs = [Some(MaterialInput::Host(&input))];
    let (plane, _) = executor.material_pass(&MaterialPass::Gradient { table, tile: false }, &inputs, [1; 2], Kind::Color, OutputFormat::U16, None).unwrap();
    assert_eq!(plane.download().unwrap().get(0, 0, false), expected);
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn gradient_clamps_each_tap_before_interpolation() {
    let executor = NativeFilters::new(true, None);
    let level = 32767.0 / 65535.0;
    let input = Image::gray(8, 8, |_, _| level).with_integer_sampling(true);
    let inputs = [Some(MaterialInput::Host(&input))];
    let table = Image::generate(256, 1, Kind::Color, |x, _| if x < 128 { [0.0, 2.0, -1.0, 1.0] } else { [2.0, 0.0, 1.0, 1.0] }).with_integer_sampling(true);
    let normalized = table.map(Kind::Color, |pixel| pixel.map(|v| v.clamp(0.0, 1.0))).with_integer_sampling(true);
    let expected = normalized.sample_stored((level * 255.0 + 0.5) / 256.0, 0.5, false);

    let (plane, _) = executor.material_pass(&MaterialPass::Gradient { table, tile: false }, &inputs, [8; 2], Kind::Color, OutputFormat::U16, None).unwrap();

    assert_eq!(plane.download().unwrap().get(0, 0, false), expected);
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn pixel_products_preserve_the_residual_of_a_rounded_multiply() {
    use materialcraft_core::{FunctionGraph, Value, ValueType};
    use materialcraft_nodes::function::{EvaluationContext, FunctionScope, compile_gpu_function};

    let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
    let x = graph.add("swizzle1", &[graph.output.unwrap()], Some(Value::Int(0)));
    let gain = graph.add_constant(Value::Float(1.0 + f32::EPSILON));
    let factor = graph.add("mul", &[x, gain], None);
    let scale = graph.add_constant(Value::Float(2.0 - 2.0 * f32::EPSILON));
    let product = graph.add("mul", &[factor, scale], None);
    let bias = graph.add_constant(Value::Float(-0.5));
    graph.output = Some(graph.add("add", &[product, bias], None));
    let frame = EvaluationContext {
        scope: FunctionScope::PixelProcessor,
        position: [0.25; 2],
        size: [2.0; 2],
        images: &[],
        image_formats: &[],
        tile: true,
        variables: &BTreeMap::new(),
    };
    let shader = compile_gpu_function(&graph, 0, &[], &frame, &[], &BTreeMap::new(), Some(false)).unwrap();
    let output = GpuFunctionOutput::Image { size: [2; 2], kind: Kind::Gray, format: OutputFormat::F32 };
    let executor = NativeFilters::new(true, None);

    let (plane, _) = executor.gpu_function(&shader, &[], output, None).unwrap();
    let pixels = plane.download().unwrap();

    let factor = 0.25 * (1.0 + f32::EPSILON);
    let scale = 2.0 - 2.0 * f32::EPSILON;
    assert_eq!(factor * scale - 0.5, 0.0);
    assert_eq!(pixels.data()[0].to_bits(), factor.mul_add(scale, -0.5).to_bits());
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn nested_pixel_interpolation_preserves_a_subnormal_factor() {
    use materialcraft_core::{FunctionGraph, Value, ValueType};
    use materialcraft_nodes::function::{EvaluationContext, FunctionScope, compile, compile_gpu_function};

    let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
    let weight = graph.add("swizzle1", &[graph.output.unwrap()], Some(Value::Int(0)));
    let start = graph.add_constant(Value::Float(f32::MIN_POSITIVE));
    let end = graph.add_constant(Value::Float(-f32::MIN_POSITIVE));
    let factor = graph.add("lerp", &[start, end, weight], None);
    let zero = graph.add_constant(Value::Float(0.0));
    let gain = graph.add_constant(Value::Float(f32::MIN_POSITIVE.recip()));
    graph.output = Some(graph.add("lerp", &[zero, gain, factor], None));
    let frame = EvaluationContext {
        scope: FunctionScope::PixelProcessor,
        position: [0.25; 2],
        size: [2.0; 2],
        images: &[],
        image_formats: &[],
        tile: true,
        variables: &BTreeMap::new(),
    };
    let shader = compile_gpu_function(&graph, 0, &[], &frame, &[], &BTreeMap::new(), Some(false)).unwrap();
    let output = GpuFunctionOutput::Image { size: [2; 2], kind: Kind::Gray, format: OutputFormat::F32 };
    let executor = NativeFilters::new(true, None);

    let expected = compile(&graph, 0).unwrap().evaluate(&frame, &mut Default::default()).unwrap();
    let (plane, _) = executor.gpu_function(&shader, &[], output, None).unwrap();
    let pixels = plane.download().unwrap();

    assert_eq!(expected, Value::Float(0.5));
    assert_eq!(pixels.data()[0], expected.as_f32().unwrap());
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_pixel_sampling_and_vector_normalization_match_the_cpu() {
    use materialcraft_core::{FunctionGraph, GraphInstance, GraphPort, Value, ValueType};
    use materialcraft_nodes::function::{EvaluationContext, FunctionScope, compile_gpu_function, pixel_processor_with_dependencies};

    let executor = NativeFilters::new(true, None);
    let size = [256, 128];
    let source_size = [128, 64];
    let original = Image::generate(source_size[0], source_size[1], Kind::Color, |x, y| {
        [x as f32 / source_size[0] as f32, y as f32 / source_size[1] as f32, ((x + 5 * y) % 7) as f32 / 7.0, 0.75]
    });
    let pass = MaterialPass::Blend { mode: 1, opacity: 0.23, alpha: false, color_blending: 0 };
    let sources = [OutputFormat::U16, OutputFormat::U8].map(|format| {
        let input = output_precision::apply(original.clone(), format);
        let (source, _) = executor.material_pass(&pass, &[Some(MaterialInput::Host(&input)); 2], source_size, Kind::Color, format, None).unwrap();
        let image = source.download().unwrap();
        (source, [Some(image)], format)
    });
    let check = |graph: FunctionGraph, color, destination: Option<OutputFormat>| {
        // Alternate precision and input allocation on a warm pipeline, then restore both
        for (source, images, format) in [&sources[0], &sources[1], &sources[0]] {
            let format = *format;
            let vars = BTreeMap::from([("direct".into(), Value::Bool(format == OutputFormat::U8))]);
            let frame = EvaluationContext {
                scope: FunctionScope::PixelProcessor,
                position: [0.0; 2],
                size: size.map(|side| side as f32),
                images,
                image_formats: &[format],
                tile: true,
                variables: &vars,
            };
            let shader = compile_gpu_function(&graph, 0, &[], &frame, &[Some((source_size, Kind::Color))], &BTreeMap::new(), Some(color)).unwrap();
            let kind = if color { Kind::Color } else { Kind::Gray };
            let destination = destination.unwrap_or(format);
            let output = GpuFunctionOutput::Image { size, kind, format: destination };

            let (plane, stats) = executor.gpu_function(&shader, &[source.as_ref()], output, None).unwrap();

            assert_eq!(stats.reused_input_bytes, source.bytes());
            assert_eq!(stats.readback_bytes, 0);

            let params = BTreeMap::from([("color_mode".into(), Value::Bool(color)), ("function".into(), Value::Function(Box::new(graph.clone())))]);
            let context = CookContext {
                w: size[0],
                h: size[1],
                seed: 0,
                format: destination,
                tile: true,
                inputs: images,
                input_formats: &[format],
                params: &params,
                vars: &vars,
                resource: &|_| None,
            };
            let (expected, _) = pixel_processor_with_dependencies(&context).unwrap();
            let expected = output_precision::apply(expected, destination);
            let actual = plane.download().unwrap();

            assert_eq!(actual.integer_sampling(), expected.integer_sampling());
            assert_eq!(actual.data().len(), expected.data().len());
            for (index, (got, want)) in actual.data().iter().zip(expected.data()).enumerate() {
                assert_eq!(got.to_bits(), want.to_bits(), "{format:?} {kind:?} sample {index}: GPU {got} CPU {want}");
            }
        }
    };

    let compare = |graph, color| check(graph, color, None);
    for mode in 0..4 {
        let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
        let offset = graph.add_constant(Value::Float2([-0.033203125, 0.1873]));
        let uv = graph.add("add", &[graph.output.unwrap(), offset], None);
        let sample = graph.add("samplecol", &[uv], Some(Value::Int2([0, mode])));
        graph.output = Some(sample);
        compare(graph.clone(), true);

        let x = graph.add("swizzle1", &[sample], Some(Value::Int(0)));
        let y = graph.add("swizzle1", &[sample], Some(Value::Int(1)));
        let high = graph.add("max", &[x, y], None);
        let equal = graph.add("eq", &[x, y], None);
        let ratio = graph.add("div", &[x, high], None);
        let scaled = graph.add("ifelse", &[equal, x, ratio], None);
        let direct = graph.add("get_bool", &[], Some(Value::Text("direct".into())));
        graph.output = Some(graph.add("ifelse", &[direct, y, scaled], None));
        compare(graph, false);
    }

    // Resolve a linked sampler and change the branch feeding its argument between cooks
    let mut lookup = FunctionGraph::input("uv", ValueType::Float2);
    let uv = lookup.output.unwrap();
    let sample = lookup.add("samplecol", &[uv], Some(Value::Int2([0, 1])));
    let rgb = lookup.add("swizzle3", &[sample], Some(Value::Int3([0, 1, 2])));
    let weights = lookup.add_constant(Value::Float3([0.2, 0.3, 0.5]));
    let weighted = lookup.add("dot", &[rgb, weights], None);
    let x = lookup.add("swizzle1", &[uv], Some(Value::Int(0)));
    let y = lookup.add("swizzle1", &[uv], Some(Value::Int(1)));
    lookup.output = Some(lookup.add("lerp", &[x, weighted, y], None));

    let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
    let pos = graph.output.unwrap();
    let offset = graph.add_constant(Value::Float2([0.33, 0.17]));
    let shifted = graph.add("sub", &[pos, offset], None);
    let period = graph.add_constant(Value::Float2([0.5, 1.0]));
    let wrapped = graph.add("mod", &[shifted, period], None);
    let direct = graph.add("get_bool", &[], Some(Value::Text("direct".into())));
    let uv = graph.add("ifelse", &[direct, pos, wrapped], None);
    graph.output = Some(graph.add("instance", &[uv], None));
    let node = graph.nodes.last_mut().unwrap();
    node.instance = Some(GraphInstance {
        graph: "Lookup".into(),
        package: String::new(),
        label: String::new(),
        inputs: vec![GraphPort { identifier: "uv".into(), type_code: ValueType::Float2 as u32 }],
        outputs: Vec::new(),
        defaults: BTreeMap::from([("uv".into(), Value::Float2([0.0; 2]))]),
    });
    node.source = Some(Ok(Arc::new(lookup)));
    compare(graph, false);

    // A sampled projection can produce float values outside the unit interval
    let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
    let start = graph.add_constant(Value::Float2([0.375, 0.5]));
    let end = graph.add_constant(Value::Float2([0.625, 0.5]));
    let [p, a, b] = [graph.output.unwrap(), start, end].map(|uv| {
        let sample = graph.add("samplecol", &[uv], Some(Value::Int2([0, 1])));
        graph.add("swizzle3", &[sample], Some(Value::Int3([0, 1, 2])))
    });
    let delta = graph.add("sub", &[p, a], None);
    let axis = graph.add("sub", &[b, a], None);
    let squared = graph.add("dot", &[axis, axis], None);
    let length = graph.add("sqrt", &[squared], None);
    let one = graph.add_constant(Value::Float(1.0));
    let inverse = graph.add("div", &[one, length], None);
    let direction = graph.add("mulscalar", &[axis, inverse], None);
    let distance = graph.add("dot", &[delta, direction], None);
    graph.output = Some(graph.add("div", &[distance, length], None));
    check(graph.clone(), false, Some(OutputFormat::F32));

    // Coincident endpoints store a canonical NaN in float and zero in normalized channels
    graph.nodes.iter_mut().find(|node| node.id == end).unwrap().value = Some(Value::Float2([0.375, 0.5]));
    compare(graph.clone(), false);
    compare(graph.clone(), true);
    check(graph, false, Some(OutputFormat::F32));

    // A guarded fractional power exercises both sides of one and the zero branch
    let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
    let sample = graph.add("samplecol", &[graph.output.unwrap()], None);
    let red = graph.add("swizzle1", &[sample], Some(Value::Int(0)));
    let two = graph.add_constant(Value::Float(2.0));
    let value = graph.add("mul", &[red, two], None);
    let zero = graph.add_constant(Value::Float(0.0));
    let invalid = graph.add("lreq", &[value, zero], None);
    let log = graph.add("log", &[value], None);
    let scale = graph.add_constant(Value::Float(std::f32::consts::LOG2_E));
    let base_two = graph.add("mul", &[log, scale], None);
    let power = graph.add_constant(Value::Float(1.7));
    let exponent = graph.add("mul", &[base_two, power], None);
    let result = graph.add("pow2", &[exponent], None);
    graph.output = Some(graph.add("ifelse", &[invalid, zero, result], None));
    check(graph, false, Some(OutputFormat::F32));

    let mut unit = FunctionGraph::input("v", ValueType::Float3);
    let vector = unit.output.unwrap();
    let squared = unit.add("dot", &[vector, vector], None);
    let length = unit.add("sqrt", &[squared], None);
    let one = unit.add_constant(Value::Float(1.0));
    let reciprocal = unit.add("div", &[one, length], None);
    unit.output = Some(unit.add("mulscalar", &[vector, reciprocal], None));
    let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
    let sample = graph.add("samplecol", &[graph.output.unwrap()], None);
    let rgb = graph.add("swizzle3", &[sample], None);
    let scale = graph.add_constant(Value::Float3([2.0; 3]));
    let bias = graph.add_constant(Value::Float3([1.0; 3]));
    let doubled = graph.add("mul", &[rgb, scale], None);
    let signed = graph.add("sub", &[doubled, bias], None);
    let normalized = graph.add("instance", &[signed], None);
    let node = graph.nodes.last_mut().unwrap();
    node.instance = Some(GraphInstance {
        graph: "Unit".into(),
        package: String::new(),
        label: String::new(),
        inputs: vec![GraphPort { identifier: "v".into(), type_code: ValueType::Float3 as u32 }],
        outputs: Vec::new(),
        defaults: BTreeMap::from([("v".into(), Value::Float3([0.0; 3]))]),
    });
    node.source = Some(Ok(Arc::new(unit)));
    let half = graph.add_constant(Value::Float3([0.5; 3]));
    let scaled = graph.add("mul", &[normalized, half], None);
    graph.output = Some(graph.add("add", &[scaled, half], None));
    compare(graph.clone(), true);

    // Normalizing a black texel can invalidate the coordinates of a later sample
    graph.nodes.iter_mut().find(|node| node.id == bias).unwrap().value = Some(Value::Float3([0.0; 3]));
    compare(graph.clone(), true);
    let uv = graph.add("swizzle2", &[normalized], Some(Value::Int2([0, 1])));
    graph.output = Some(graph.add("samplecol", &[uv], Some(Value::Int2([0, 3]))));
    compare(graph, true);
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn blend_opacity_function_writes_filter_settings_without_readback() {
    use materialcraft_core::{FunctionGraph, Value, ValueType};
    use materialcraft_nodes::function::{EvaluationContext, EvaluationState, FunctionScope, compile_gpu_function, compile_with_literal_inputs};

    let executor = NativeFilters::new(true, None);
    let definition = find("blend").unwrap();
    let foreground = Image::gray(8, 8, |x, _| if x == 0 { 0.4 } else { 1.0 }).with_integer_sampling(true);
    let background = Image::gray(8, 8, |_, _| 0.0).with_integer_sampling(true);
    let inputs = [Some(foreground), Some(background)];
    let sources = inputs.each_ref().map(|image| image.as_ref().map(MaterialInput::Host));
    let mut function = FunctionGraph::input("layer", ValueType::Integer);
    let zero = function.add_constant(Value::Int(0));
    let selected = function.add("gt", &[function.output.unwrap(), zero], None);
    let a = function.add_constant(Value::Float(0.75));
    let b = function.add_constant(Value::Float(0.25));
    function.output = Some(function.add("ifelse", &[selected, a, b], None));

    for (layer, fixed, mode) in [(-1, vec![], 0), (1, vec![], 0), (-1, vec![String::from("layer")], 0), (1, vec![], 10)] {
        let mut function = function.clone();
        if mode == 10 {
            // Screen preserves out-of-range opacity before applying the mask.
            let high = function.add_constant(Value::Float(1.5));
            function.output = Some(function.add("ifelse", &[selected, high, b], None));
        }
        let variables = BTreeMap::from([("layer".into(), Value::Int(layer))]);
        let frame = EvaluationContext {
            scope: FunctionScope::Node,
            position: [0.5; 2],
            size: [8.0; 2],
            images: &[],
            image_formats: &[],
            tile: true,
            variables: &variables,
        };
        let opacity = compile_with_literal_inputs(&function, 0, &fixed).unwrap().evaluate(&frame, &mut EvaluationState::default()).unwrap();
        let params = resolve_params(definition, &BTreeMap::from([("opacity".into(), opacity), ("mode".into(), Value::Enum(mode))]));
        let context = CookContext {
            w: 8,
            h: 8,
            seed: 0,
            tile: true,
            inputs: &inputs,
            input_formats: &[OutputFormat::U16; 2],
            format: OutputFormat::U16,
            params: &params,
            vars: &variables,
            resource: &|_| None,
        };
        let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), context.format);
        let shader = compile_gpu_function(&function, 0, &fixed, &frame, &[], &BTreeMap::new(), None).unwrap();

        let functions = BTreeMap::from([("opacity".to_owned(), shader)]);
        let (_, plane, stats) = MaterialPass::with_functions("blend", &context, &sources, functions, &executor, None).unwrap();

        assert!(stats.dispatches > 1);
        assert_eq!(stats.readback_bytes, 0);
        assert_eq!(plane.download().unwrap(), expected);
    }
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn warp_intensity_function_scales_signed_displacement_without_readback() {
    use materialcraft_core::{FunctionGraph, Value, ValueType};
    use materialcraft_nodes::function::{EvaluationContext, EvaluationState, FunctionScope, compile_with_literal_inputs, gpu_parameter};

    let executor = NativeFilters::new(true, None);
    let definition = find("warp").unwrap();
    let source = Image::gray(512, 512, |x, y| ((x + 71 * y) % 256) as f32 / 255.0).with_integer_sampling(true);
    let gradient = Image::gray(512, 512, |x, y| ((x + 3 * y) % 17) as f32 / 16.0).with_integer_sampling(true);
    let images = [Some(source), Some(gradient)];
    let sources = images.each_ref().map(|image| image.as_ref().map(MaterialInput::Host));
    let mut function = FunctionGraph::input("amount", ValueType::Float);
    let factor = function.add_constant(Value::Float(0.375));
    function.output = Some(function.add("mul", &[function.output.unwrap(), factor], None));
    let program = compile_with_literal_inputs(&function, 0, &[]).unwrap();

    for amount in [-0.125, 3.25] {
        let variables = BTreeMap::from([("amount".into(), Value::Float(amount))]);
        let frame = EvaluationContext {
            scope: FunctionScope::Node,
            position: [0.5; 2],
            size: [512.0; 2],
            images: &[],
            image_formats: &[],
            tile: true,
            variables: &variables,
        };
        let intensity = program.evaluate(&frame, &mut EvaluationState::default()).unwrap();
        let params = resolve_params(definition, &BTreeMap::from([("intensity".into(), intensity)]));
        let context = CookContext {
            w: 512,
            h: 512,
            seed: 0,
            tile: true,
            inputs: &images,
            input_formats: &[OutputFormat::U16; 2],
            format: OutputFormat::U16,
            params: &params,
            vars: &variables,
            resource: &|_| None,
        };
        let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), context.format);

        let shader = gpu_parameter(&program, &frame).unwrap();
        let deferred = CookContext { params: &BTreeMap::new(), ..context };
        let functions = BTreeMap::from([("intensity".to_owned(), shader)]);
        let (_, plane, stats) = MaterialPass::with_functions("warp", &deferred, &sources, functions, &executor, None).unwrap();

        assert!(stats.dispatches > 1);
        assert_eq!(stats.readback_bytes, 0);
        assert_eq!(plane.download().unwrap(), expected);
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn device_function_value_feeds_a_resident_pixel_function() {
    use materialcraft_core::{FunctionGraph, Value, ValueType};
    use materialcraft_nodes::function::{EvaluationContext, EvaluationState, FunctionScope, compile, compile_gpu_function};

    let executor = NativeFilters::new(true, None);
    let input = Image::gray(8, 8, |x, y| ((x + 3 * y) % 17) as f32 / 16.0).with_integer_sampling(true);
    let pass = MaterialPass::Blend { mode: 1, opacity: 0.39, alpha: false, color_blending: 0 };
    let sources = [Some(MaterialInput::Host(&input)); 2];
    let (source, cold) = executor.material_pass(&pass, &sources, [8, 8], Kind::Gray, OutputFormat::U16, None).unwrap();
    let (_, warm) = executor.material_pass(&pass, &sources, [8, 8], Kind::Gray, OutputFormat::U16, None).unwrap();
    assert_eq!(cold.reused_input_bytes, 0);
    assert_eq!(warm.reused_input_bytes, cold.input_upload_bytes);

    let plain = input.clone().with_integer_sampling(false);
    let aliases = [Some(MaterialInput::Host(&plain)); 2];
    assert!(executor.material_pass(&pass, &aliases, [8, 8], Kind::Gray, OutputFormat::U16, None).is_none());

    let mut function = FunctionGraph::constant(Value::Float2([-0.17, 0.62]));
    let a = function.add("samplelum", &[function.output.unwrap()], Some(Value::Int2([0, 1])));
    let uv = function.add_constant(Value::Float2([0.71, 0.24]));
    let b = function.add("samplelum", &[uv], Some(Value::Int2([0, 2])));
    function.output = Some(function.add("add", &[a, b], None));
    let frame = EvaluationContext {
        scope: FunctionScope::ValueProcessor,
        position: [0.0; 2],
        size: [8.0; 2],
        images: &[],
        image_formats: &[OutputFormat::U16],
        tile: true,
        variables: &BTreeMap::new(),
    };
    let value_function = compile_gpu_function(&function, 0, &[], &frame, &[Some(([8, 8], Kind::Gray))], &BTreeMap::new(), None).unwrap();
    let (value, value_work) = executor.gpu_function(&value_function, &[source.as_ref()], GpuFunctionOutput::Value, None).unwrap();
    assert_eq!(value_work.reused_input_bytes, source.bytes());
    assert_eq!(value_work.readback_bytes, 0);

    let mut aliased = FunctionGraph::constant(Value::Float2([0.25, 0.5]));
    let uv = aliased.output.unwrap();
    let samples = [0, 1].map(|port| aliased.add("samplelum", &[uv], Some(Value::Int2([port, 1]))));
    aliased.output = Some(aliased.add("add", &samples, None));
    let formats = [OutputFormat::U16; 2];
    let alias_frame = EvaluationContext { image_formats: &formats, ..frame };
    let shader = compile_gpu_function(&aliased, 0, &[], &alias_frame, &[Some(([8, 8], Kind::Gray)); 2], &BTreeMap::new(), None).unwrap();
    let (_, work) = executor.gpu_function(&shader, &[source.as_ref(); 2], GpuFunctionOutput::Value, None).unwrap();
    assert_eq!(work.reused_input_bytes, source.bytes());
    assert_eq!(work.input_upload_bytes, 0);

    let pixel = FunctionGraph::input("value", ValueType::Float);
    let pixel_frame = EvaluationContext { scope: FunctionScope::PixelProcessor, ..frame };
    let resident = BTreeMap::from([("value", (ValueType::Float, value_function.magnitude))]);
    let pixel_function = compile_gpu_function(&pixel, 0, &[], &pixel_frame, &[], &resident, Some(true)).unwrap();
    let (image, pixel_work) = executor
        .gpu_function(&pixel_function, &[value.as_ref()], GpuFunctionOutput::Image { size: [8, 4], kind: Kind::Color, format: OutputFormat::U16 }, None)
        .unwrap();
    assert_eq!(pixel_work.reused_input_bytes, 16);
    assert_eq!(pixel_work.readback_bytes, 0);

    let downloaded = [source.download()];
    let cpu_frame = EvaluationContext { images: &downloaded, ..frame };
    let Value::Float(level) = compile(&function, 0).unwrap().evaluate(&cpu_frame, &mut EvaluationState::default()).unwrap() else { panic!("expected a float") };
    assert_eq!(value.read_value().unwrap()[0].to_bits(), level.to_bits());
    let image = image.download().unwrap();
    let expected = output_precision::apply(Image::filled(8, 4, Kind::Color, [level, level, level, 1.0]), OutputFormat::U16);
    assert_eq!(image, expected.with_integer_sampling(true));
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn resized_gray_blends_and_transforms_match_stored_levels() {
    use materialcraft_core::Value;
    let executor = NativeFilters::new(true, None);
    let variables = BTreeMap::new();
    for format in [OutputFormat::U8, OutputFormat::U16] {
        let gray = |w, h| output_precision::apply(Image::generate(w, h, Kind::Gray, |x, y| [((x * 13 + y * 7) % 113) as f32 / 112.0; 4]), format);
        let small = gray(8, 16);
        let large = gray(128, 64);
        for (def, controls, inputs) in [
            (
                "transformation",
                BTreeMap::from([
                    ("filtering".into(), Value::Enum(1)),
                    ("matrix".into(), Value::Float4([2.0, 0.0, 0.0, -2.0])),
                    ("offset".into(), Value::Float2([-0.1367, 0.3125])),
                ]),
                vec![Some(large.clone())],
            ),
            (
                "transformation",
                BTreeMap::from([("matrix".into(), Value::Float4([2.0, 0.0, 0.0, 2.0])), ("offset".into(), Value::Float2([-0.1367, 0.3125]))]),
                vec![Some(large.clone())],
            ),
            // A collapsed source coordinate still samples the other axis at the selected mip
            ("transformation", BTreeMap::from([("matrix".into(), Value::Float4([2.0, 0.0, 0.0, 0.0]))]), vec![Some(large.clone())]),
            (
                "transformation",
                BTreeMap::from([("matrix".into(), Value::Float4([0.0, 0.0, 0.0, 2.0])), ("offset".into(), Value::Float2([0.125, 0.0]))]),
                vec![Some(large.clone())],
            ),
            // Off-axis terms change the automatic mip even with equal input and output sizes
            ("transformation", BTreeMap::from([("matrix".into(), Value::Float4([1.0, -1.0, 1.0, 1.0]))]), vec![Some(gray(64, 32))]),
            ("transformation", BTreeMap::from([("matrix".into(), Value::Float4([1.0, 0.0, 3.0, 1.0]))]), vec![Some(gray(64, 32))]),
            (
                "transformation",
                BTreeMap::from([("matrix".into(), Value::Float4([-1.0, 0.0, -3.0, 1.0])), ("offset".into(), Value::Float2([0.75, 0.0]))]),
                vec![Some(large.clone())],
            ),
            (
                "transformation",
                BTreeMap::from([
                    ("matrix".into(), Value::Float4([0.625, 2.7598505, -0.34375, 0.61466354])),
                    ("offset".into(), Value::Float2([-0.1367, 0.3125])),
                ]),
                vec![Some(large.clone())],
            ),
            ("transformation", BTreeMap::new(), vec![Some(small.clone())]),
            ("transformation", BTreeMap::from([("mip_mode".into(), Value::Enum(1)), ("mip_level".into(), Value::Int(5))]), vec![Some(gray(128, 4))]),
            ("blend", BTreeMap::from([("mode".into(), Value::Enum(7)), ("opacity".into(), Value::Float(1.0))]), vec![Some(small.clone()), Some(large.clone())]),
            (
                "blend",
                BTreeMap::from([("mode".into(), Value::Enum(1)), ("opacity".into(), Value::Float(0.625))]),
                vec![Some(small.clone()), Some(large.clone())],
            ),
        ] {
            let definition = find(def).unwrap();
            let params = resolve_params(definition, &controls);
            let context = CookContext {
                w: 64,
                h: 32,
                seed: 1,
                format,
                tile: true,
                inputs: &inputs,
                input_formats: &[format; 2],
                params: &params,
                resource: &|_| None,
                vars: &variables,
            };
            let reference = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);
            let sources = inputs.iter().map(|image| image.as_ref().map(MaterialInput::Host)).collect::<Vec<_>>();

            // Exercise the full resize chain on every case, including repeated mip selections
            executor.set_preview_storage_limit(0);
            executor.set_preview_storage_limit(u64::MAX);
            let (_, plane, stats) =
                MaterialPass::execute(def, &context, &sources, &executor, None).unwrap_or_else(|| panic!("device declined {def} {format:?} {params:?}"));
            assert!(stats.dispatches > 1 && stats.readback_bytes == 0);
            let image = plane.download().unwrap();
            assert_eq!(image.data().len(), reference.data().len());
            for (i, (actual, expected)) in image.data().iter().zip(reference.data().iter()).enumerate() {
                assert_eq!(actual, expected, "{def} {format:?} pixel {i}");
            }

            let (_, repeated, warm) = MaterialPass::execute(def, &context, &sources, &executor, None).unwrap();

            assert!(warm.dispatches <= stats.dispatches && warm.readback_bytes == 0);
            assert_eq!(repeated.download().unwrap().data(), reference.data());
        }
    }
}

#[path = "text.test.rs"]
mod text;

#[path = "emboss.test.rs"]
mod emboss;

#[path = "bitmap.test.rs"]
mod bitmap;

#[path = "distance.test.rs"]
mod distance;

#[path = "blur_short.test.rs"]
mod blur_short;

#[test]
#[ignore = "requires an admitted compute adapter"]
fn mixed_grid_material_filters_preserve_stored_pixels_without_host_copies() {
    use materialcraft_core::Value;
    let executor = NativeFilters::new(true, None);
    let variables = BTreeMap::new();
    for format in [OutputFormat::U8, OutputFormat::U16] {
        let field = |w, h, kind| {
            output_precision::apply(
                Image::generate(w, h, kind, |x, y| {
                    let v = ((x * 1777 + y * 3519) % 65536) as f32 / 65535.0;
                    [v, 1.0 - v, 0.5 * v, 0.3 + v * 0.7]
                }),
                format,
            )
        };
        let small = field(16, 8, Kind::Gray);
        let large = field(128, 64, Kind::Gray);
        let color = field(32, 8, Kind::Color);
        let mut jobs = vec![
            ("transformation", BTreeMap::from([("matrix".into(), Value::Float4([0.0, 1.0, -1.0, 0.0]))]), vec![field(32, 64, Kind::Gray)]),
            (
                "transformation",
                BTreeMap::from([
                    ("matrix".into(), Value::Float4([1.0, 0.5, -0.75, 1.0])),
                    ("offset".into(), Value::Float2([0.25, -0.5])),
                    ("filtering".into(), Value::Enum(1)),
                ]),
                vec![color.clone()],
            ),
            ("levels", BTreeMap::from([("in_mid".into(), Value::Float4([0.37; 4]))]), vec![field(256, 128, Kind::Gray)]),
            ("levels", BTreeMap::new(), vec![small.clone()]),
            ("curve", BTreeMap::new(), vec![small.clone()]),
            ("gradient_map", BTreeMap::new(), vec![field(256, 128, Kind::Gray)]),
            ("channels_shuffle", BTreeMap::new(), vec![field(256, 128, Kind::Color), small.clone()]),
            ("gradient_dynamic", BTreeMap::new(), vec![small.clone(), color.clone()]),
            ("gradient_map", BTreeMap::from([("color_mode".into(), Value::Bool(false))]), vec![small.clone()]),
            ("blur", BTreeMap::from([("intensity".into(), Value::Float(0.0))]), vec![small.clone()]),
            ("blur", BTreeMap::from([("intensity".into(), Value::Float(32.0))]), vec![large.clone()]),
            ("directional_blur", BTreeMap::from([("angle".into(), Value::Float(0.0625)), ("intensity".into(), Value::Float(32.0))]), vec![large.clone()]),
            ("blend", BTreeMap::new(), vec![color.clone(), field(32, 16, Kind::Color), small.clone()]),
        ];
        jobs.push((
            "channels_shuffle",
            BTreeMap::from([("alpha".into(), Value::Enum(4))]),
            vec![field(64, 32, Kind::Color), Image::filled(4, 4, Kind::Gray, [1.0; 4]).with_integer_sampling(true)],
        ));
        for mode in [4, 5, 6] {
            jobs.push((
                "blend",
                BTreeMap::from([("mode".into(), Value::Enum(mode)), ("opacity".into(), Value::Float(0.1))]),
                vec![small.clone(), large.clone()],
            ));
        }
        for name in ["warp", "directional_warp"] {
            for (image, map) in [(large.clone(), small.clone()), (small.clone(), large.clone()), (color.clone(), large.clone())] {
                jobs.push((name, BTreeMap::from([("intensity".into(), Value::Float(5.11))]), vec![image, map]));
            }
        }
        for (def, controls, images) in jobs {
            let definition = find(def).unwrap();
            let params = resolve_params(definition, &controls);
            let inputs = images.into_iter().map(Some).collect::<Vec<_>>();
            let context = CookContext {
                w: 64,
                h: 32,
                seed: 1,
                format,
                tile: true,
                inputs: &inputs,
                input_formats: &[format; 3],
                params: &params,
                resource: &|_| None,
                vars: &variables,
            };
            let reference = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);
            let sources = inputs.iter().map(|image| image.as_ref().map(MaterialInput::Host)).collect::<Vec<_>>();
            let (kind, plane, stats) =
                MaterialPass::execute(def, &context, &sources, &executor, None).unwrap_or_else(|| panic!("device declined {def} {format:?}"));
            assert_eq!(stats.readback_bytes, 0);
            assert_eq!(stats.device_copy_bytes, 0);
            let image = plane.download().unwrap();
            assert_eq!(kind, reference.kind());
            assert_eq!(image.data().len(), reference.data().len());
            for (i, (actual, expected)) in image.data().iter().zip(reference.data().iter()).enumerate() {
                assert_eq!(actual, expected, "{def} {params:?} {format:?} sample {i}");
            }
        }
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn normalized_blend_interpretations_match_the_cpu_with_a_mask() {
    use materialcraft_core::Value;
    let executor = NativeFilters::new(true, None);
    let definition = find("blend").unwrap();
    let variables = BTreeMap::new();
    let field = |phase: u32| {
        Some(output_precision::apply(
            Image::generate(16, 8, Kind::Color, |x, y| {
                let code = (x + 3 * y + phase) % 8;
                let v = code as f32 / 7.0;
                [v, 1.0 - v, 0.25, (y % 4) as f32 / 3.0]
            }),
            OutputFormat::U16,
        ))
    };
    let images = [field(0), field(2), field(3)];
    let sources = images.each_ref().map(|slot| slot.as_ref().map(MaterialInput::Host));
    for mode in 0..=15 {
        for interpretation in 0..=3 {
            let params = resolve_params(
                definition,
                &BTreeMap::from([
                    ("mode".into(), Value::Enum(mode)),
                    ("color_blending".into(), Value::Enum(interpretation)),
                    ("opacity".into(), Value::Float(0.73)),
                ]),
            );
            let context = CookContext {
                w: 16,
                h: 8,
                format: OutputFormat::U16,
                seed: 0,
                tile: true,
                inputs: &images,
                input_formats: &[OutputFormat::U16; 3],
                params: &params,
                resource: &|_| None,
                vars: &variables,
            };
            let reference = output_precision::apply((definition.cook)(&context).unwrap().remove(0), context.format);
            let (_, plane, stats) = MaterialPass::execute("blend", &context, &sources, &executor, None).unwrap();
            assert_eq!(stats.readback_bytes, 0);
            let result = plane.download().unwrap();
            assert_eq!(result.kind(), reference.kind());
            let delta = result.data().iter().zip(reference.data()).map(|(&actual, &expected)| (actual - expected).abs()).fold(0.0, f32::max);
            assert!(delta <= 1.01 / 65535.0, "mode {mode}, interpretation {interpretation} exceeds one U16 level: {delta}");
        }
    }
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_channel_means_match_stored_pixels_before_download() {
    let gpu = NativeFilters::new(true, None);
    for kind in [Kind::Gray, Kind::Color] {
        let input = Image::generate(512, 128, kind, |x, y| {
            let code = x + y * 512;
            [code, (code * 73) % 65536, if code == 0 { 1 } else { 0 }, 65535 - code].map(|v| v as f32 / 65535.0)
        })
        .with_integer_sampling(true);
        for format in [OutputFormat::U8, OutputFormat::U16] {
            let (plane, _) = gpu.material_pass(&MaterialPass::Copy, &[Some(MaterialInput::Host(&input))], [512, 128], kind, format, None).unwrap();
            let mean = plane.mean().unwrap();

            assert_eq!(mean, plane.download().unwrap().mean());
        }
    }
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn batched_means_keep_mixed_plane_boundaries_and_aliases() {
    let gpu = NativeFilters::new(true, None);
    let mut planes = Vec::new();
    for (width, kind) in [(73, Kind::Gray), (129, Kind::Color), (254, Kind::Gray)] {
        let source = Image::generate(width, 65, kind, |x, y| {
            let code = (x * 701 + y * 337) % 65536;
            [code, code / 3, 65535 - code, (code * 7) % 65536].map(|v| v as f32 / 65535.0)
        })
        .with_integer_sampling(true);
        let (plane, _) = gpu.material_pass(&MaterialPass::Copy, &[Some(MaterialInput::Host(&source))], [width, 65], kind, OutputFormat::U16, None).unwrap();
        planes.push(plane);
    }
    let batch = [planes[1].as_ref(), planes[0].as_ref(), planes[1].as_ref(), planes[2].as_ref()];
    batch[0].prepare_means(&batch);
    for plane in batch {
        assert_eq!(plane.mean(), Some(plane.download().unwrap().mean()));
    }
}

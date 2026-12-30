#[path = "fx_map_resident.test.rs"]
mod resident;
#[path = "test_log.rs"]
mod test_log;
#[path = "fx_map_traversal_device.test.rs"]
mod traversal;
use crate::compute::NativeFilters;
use test_log::logs;

use craft_texture::{Image, Kind};
use materialcraft_core::{FunctionGraph, OutputFormat, PatternGraph, PatternNodeKind, Value, ValueType};
use materialcraft_nodes::{
    CookContext,
    atomic::{ComputedImage, MaterialImage},
    find, output_precision, resolve_params,
};
use std::{collections::BTreeMap, sync::Arc};

fn graph(pattern: i32, blend: i32, filtering: i32, premultiplied: bool) -> PatternGraph {
    let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
    graph.nodes[0].parameters = BTreeMap::from([
        ("patterntype".into(), Value::Int(pattern)),
        ("patternsize".into(), Value::Float2([0.63, -0.71])),
        ("frameoffset".into(), Value::Float2([0.21, -0.07])),
        ("patternrotation".into(), Value::Float(0.1375)),
        ("patternsuppl".into(), Value::Float(0.41)),
        ("blendingmode".into(), Value::Int(blend)),
        ("opacity".into(), Value::Float4([0.73, 0.39, 0.61, 0.67])),
        ("imagefiltering".into(), Value::Int(filtering)),
        ("imagepremul".into(), Value::Bool(premultiplied)),
    ]);
    graph
}

fn compare(actual: &Image, reference: &Image, format: OutputFormat, label: &str) {
    assert_eq!((actual.width(), actual.height(), actual.kind()), (reference.width(), reference.height(), reference.kind()), "{label}");
    let (index, maximum) = actual
        .data()
        .iter()
        .zip(reference.data())
        .enumerate()
        .map(|(index, (&a, &b))| {
            assert!(a.is_finite() && b.is_finite(), "{label}: non-finite channel at {index}");
            (index, (a - b).abs())
        })
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .unwrap();
    let tolerance = match format {
        OutputFormat::U8 => 1.0 / 255.0,
        OutputFormat::F16 => 0.002,
        _ => 3.0 / 65535.0,
    };
    assert!(maximum <= tolerance, "{label}: maximum channel error {maximum} at {index}, GPU={} CPU={}", actual.data()[index], reference.data()[index]);
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn seeded_noise_stamps_match_every_stored_gray_sample() {
    let executor = NativeFilters::new(true, None);
    for (pattern, lower_left) in [(4, false), (5, false), (6, false), (8, false), (4, true), (5, true), (6, true)] {
        let mut stamps = PatternGraph::with_root(PatternNodeKind::Quadrant);
        let mut opacity = FunctionGraph::constant(Value::Float(0.41));
        opacity.output = Some(opacity.add("rand", &[opacity.output.unwrap()], None));
        let (index, width, offset) = if lower_left {
            // Returning from an unconnected right sibling still rounds the left coordinate
            let child = stamps.add(PatternNodeKind::Quadrant).unwrap();
            stamps.nodes[0].children[2] = Some(child);
            stamps.nodes[0].parameters.insert("branchoffset".into(), Value::Float2([0.25 + 0.5 * f32::EPSILON, 0.03]));
            (1, 1.16, 0.0)
        } else {
            (0, 2.06, 0.11)
        };
        stamps.nodes[index].parameters = BTreeMap::from([
            ("patterntype".into(), Value::Int(pattern)),
            ("patternsize".into(), Value::Float2([width, 1.91])),
            ("frameoffset".into(), Value::Float2([offset, -0.07])),
            ("opacity".into(), Value::Function(Box::new(opacity))),
        ]);
        assert_gray_stamps(&executor, stamps, &format!("shape {pattern}, lower left {lower_left}"));
    }
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn tiled_opacity_rounds_the_quotient_before_wrapping() {
    let mut stamps = PatternGraph::with_root(PatternNodeKind::Iterate);
    stamps.nodes[0].children[1] = Some(stamps.add(PatternNodeKind::Quadrant).unwrap());
    stamps.nodes[0].parameters.insert("numberadded".into(), Value::Int(32));

    // Each strip exposes the low quotient bits for a different divisor
    let mut opacity = FunctionGraph::input("$number", ValueType::Float);
    let index = opacity.output.unwrap();
    let base = opacity.add_constant(Value::Float(3.0));
    let divisor = opacity.add("add", &[index, base], None);
    let magnitude = opacity.add_constant(Value::Float(5.0 * 1_048_576.0));
    let quotient = opacity.add("div", &[magnitude, divisor], None);
    let period = opacity.add_constant(Value::Float(1.0));
    opacity.output = Some(opacity.add("mod", &[quotient, period], None));

    let mut placement = FunctionGraph::input("$number", ValueType::Float);
    let step = placement.add_constant(Value::Float(1.0 / 32.0));
    let dx = placement.add("mul", &[placement.output.unwrap(), step], None);
    let zero = placement.add_constant(Value::Float(0.0));
    placement.output = Some(placement.add("vector2", &[dx, zero], None));
    stamps.nodes[1].parameters = BTreeMap::from([
        ("patterntype".into(), Value::Int(2)),
        ("patternsize".into(), Value::Float2([1.0 / 32.0, 1.0])),
        ("frameoffset".into(), Value::Function(Box::new(placement))),
        ("opacity".into(), Value::Function(Box::new(opacity))),
    ]);

    assert_gray_stamps(&NativeFilters::new(true, None), stamps, "wrapped opacity");
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn conditional_stamps_share_division_code_without_sharing_operands_or_draws() {
    let mut stamps = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let leaf = stamps.add(PatternNodeKind::Quadrant).unwrap();
    stamps.nodes[0].children.fill(Some(leaf));
    let mut opacity = FunctionGraph::input("$pos", ValueType::Float2);
    let position = opacity.output.unwrap();
    let x = opacity.add("swizzle1", &[position], Some(Value::Int(0)));
    let y = opacity.add("swizzle1", &[position], Some(Value::Int(1)));
    let half = opacity.add_constant(Value::Float(0.5));
    let left = opacity.add("lr", &[x, half], None);
    let upper = opacity.add("lr", &[y, half], None);
    let random = opacity.add("rand", &[half], None);
    let a = opacity.add("div", &[random, x], None);
    let b = opacity.add("div", &[random, y], None);
    let c = opacity.add("ifelse", &[upper, a, b], None);
    let d = opacity.add("ifelse", &[left, c, random], None);
    opacity.output = Some(opacity.add("mul", &[d, half], None));
    stamps.nodes[1].parameters = BTreeMap::from([("patterntype".into(), Value::Int(2)), ("opacity".into(), Value::Function(Box::new(opacity)))]);

    assert_gray_stamps(&NativeFilters::new(true, None), stamps, "nested conditional opacity");
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn repeated_quadrant_calls_bind_their_own_arguments_and_literal_rows() {
    use materialcraft_core::{GraphInstance, GraphPort};

    let mut stamps = PatternGraph::with_root(PatternNodeKind::Quadrant);
    for parent in 0..3 {
        let child = stamps.add(PatternNodeKind::Quadrant).unwrap();
        stamps.nodes[parent].children.fill(Some(child));
    }

    for (level, node) in stamps.nodes.iter_mut().enumerate().skip(2) {
        let mut opacity = FunctionGraph::input("$pos", ValueType::Float2);
        let position = opacity.output.unwrap();
        let x = opacity.add("swizzle1", &[position], Some(Value::Int(0)));
        let y = opacity.add("swizzle1", &[position], Some(Value::Int(1)));
        let mut scale = |input, factor| {
            let mut body = FunctionGraph::input("value", ValueType::Float);
            let coefficient = body.add_constant(Value::Float(factor));
            body.output = Some(body.add("mul", &[body.output.unwrap(), coefficient], None));
            let result = opacity.add("instance", &[input], None);
            let call = opacity.nodes.last_mut().unwrap();
            call.instance = Some(GraphInstance {
                graph: "Scale".into(),
                package: String::new(),
                label: String::new(),
                inputs: vec![GraphPort { identifier: "value".into(), type_code: ValueType::Float as u32 }],
                outputs: Vec::new(),
                defaults: BTreeMap::from([("value".into(), Value::Float(0.0))]),
            });
            call.source = Some(Ok(Arc::new(body)));
            result
        };
        let first = scale(x, 0.1 * level as f32);
        let second = scale(y, 0.2 * level as f32);
        let half = opacity.add_constant(Value::Float(0.5));
        let choose = opacity.add("lr", &[x, half], None);
        opacity.output = Some(opacity.add("ifelse", &[choose, first, second], None));
        node.parameters = BTreeMap::from([("patterntype".into(), Value::Int(2)), ("opacity".into(), Value::Function(Box::new(opacity)))]);
    }

    assert_gray_stamps(&NativeFilters::new(true, None), stamps, "repeated calls across tree levels");
}

fn assert_gray_stamps(executor: &NativeFilters, stamps: PatternGraph, label: &str) {
    let definition = find("fx_map").unwrap();
    let format = OutputFormat::U16;
    let variables = BTreeMap::new();
    let params = resolve_params(
        definition,
        &BTreeMap::from([
            ("pattern".into(), Value::PatternGraph(Box::new(stamps))),
            ("background".into(), Value::Color([0.23; 4])),
            ("color_mode".into(), Value::Bool(false)),
        ]),
    );
    let context =
        CookContext { w: 256, h: 256, seed: 17, format, tile: true, inputs: &[], input_formats: &[], params: &params, vars: &variables, resource: &|_| None };
    let reference = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);

    let (actual, _, _) = materialcraft_nodes::pattern::cook_with_material_inputs(&context, &[], false, format, &[], Some(executor), None).unwrap();
    let ComputedImage::Device(plane) = actual else { panic!("expected device stamps") };
    let image = plane.download().unwrap();

    let mismatches = image.data().iter().zip(reference.data()).filter(|(a, b)| a.to_bits() != b.to_bits()).count();
    assert_eq!(mismatches, 0, "{label}");
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn gpu_traversal_branches_and_reads_resident_image_properties() {
    logs();
    let executor = NativeFilters::new(true, None);
    let definition = find("fx_map").unwrap();
    let format = OutputFormat::U16;
    let source_graph = graph(3, 0, 0, false);
    let source = resolve_params(definition, &BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(source_graph)))]));
    let variables = BTreeMap::new();
    let context =
        CookContext { w: 64, h: 32, seed: 1, format, tile: true, inputs: &[], input_formats: &[], params: &source, vars: &variables, resource: &|_| None };
    let (rendered, _, _) = materialcraft_nodes::pattern::cook_with_executor(&context, &[], false, format, None, Some(&executor), None).unwrap();
    let ComputedImage::Device(plane) = rendered else { panic!("source must be resident") };
    let kind = if context.b("color_mode") { Kind::Color } else { Kind::Gray };
    let expected_source = plane.download().unwrap();
    let resident = MaterialImage::new([64, 32], kind, format, plane, || None);

    let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let repeat = pattern.add(PatternNodeKind::Iterate).unwrap();
    let select = pattern.add(PatternNodeKind::Switch).unwrap();
    let draw = pattern.add(PatternNodeKind::Quadrant).unwrap();
    pattern.nodes[0].children[1] = Some(repeat);
    pattern.nodes[0].children[2] = Some(repeat);
    pattern.nodes[1].children[1] = Some(select);
    pattern.nodes[1].parameters.insert("numberadded".into(), Value::Int(3));
    pattern.nodes[2].children[1] = Some(draw);
    let mut branch = FunctionGraph::default();
    let pos = branch.add("get_float2", &[], Some(Value::Text("$pos".into())));
    let sample = branch.add("samplelum", &[pos], Some(Value::Int2([0, 0])));
    let threshold = branch.add("const_float1", &[], Some(Value::Float(0.125)));
    branch.output = Some(branch.add("gt", &[sample, threshold], None));
    pattern.nodes[2].parameters.insert("switch".into(), Value::Function(Box::new(branch)));
    let mut tint = FunctionGraph::default();
    let pos = tint.add("get_float2", &[], Some(Value::Text("$pos".into())));
    let sample = tint.add("samplecol", &[pos], Some(Value::Int2([0, 3])));
    let red = tint.add("swizzle1", &[sample], Some(Value::Int(0)));
    tint.output = Some(tint.add("rand", &[red], None));
    pattern.nodes[3].parameters = BTreeMap::from([
        ("patterntype".into(), Value::Int(2)),
        ("patternsize".into(), Value::Float2([0.75; 2])),
        ("opacity".into(), Value::Function(Box::new(tint))),
    ]);
    let parameters = resolve_params(definition, &BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(pattern)))]));
    let host = CookContext { params: &parameters, inputs: &[None, Some(expected_source)], input_formats: &[format; 2], ..context };
    let device = CookContext { inputs: &[None, None], ..host };
    let expected = output_precision::apply((definition.cook)(&host).unwrap().remove(0), format);
    let (actual, _, stats) =
        materialcraft_nodes::pattern::cook_with_material_inputs(&device, &[], false, format, &[None, Some(&resident)], Some(&executor), None).unwrap();

    let stats = stats.expect("cook must publish a GPU result");
    assert!(stats.readback_bytes > 0 && stats.readback_bytes < resident.plane.bytes(), "read only compact traversal records");
    assert!(stats.dispatches >= 2 && stats.reused_input_bytes > 0);
    assert!(resident.ready_host().is_none(), "properties must sample the resident plane");
    let actual = actual.into_host().unwrap();
    assert!(actual.data().iter().any(|&value| value > 0.0));
    compare(&actual, &expected, format, "GPU switching, iteration, and resident property sampling");
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn color_and_image_fx_maps_match_the_cpu_and_keep_connected_inputs_resident() {
    logs();
    let executor = NativeFilters::new(true, None);
    let definition = find("fx_map").unwrap();
    for kind in [Kind::Gray, Kind::Color] {
        for format in [OutputFormat::U8, OutputFormat::U16, OutputFormat::F16, OutputFormat::F32] {
            let image = output_precision::apply(
                Image::generate(32, 16, kind, |x, y| [x as f32 / 31.0, y as f32 / 15.0, ((x + y) % 7) as f32 / 6.0, ((x + 2 * y) % 5) as f32 / 4.0]),
                format,
            );
            let inputs = [Some(image.clone()), Some(image.clone())];
            let input_formats = [format; 2];
            for pattern in (2..=18).chain([256]) {
                for blend in 0..=2 {
                    for filtering in if pattern == 256 { 0..=2 } else { 1..=1 } {
                        for premultiplied in if pattern == 256 && kind == Kind::Color { vec![false, true] } else { vec![false] } {
                            let params = resolve_params(
                                definition,
                                &BTreeMap::from([
                                    ("pattern".into(), Value::PatternGraph(Box::new(graph(pattern, blend, filtering, premultiplied)))),
                                    ("color_mode".into(), Value::Bool(kind == Kind::Color)),
                                ]),
                            );
                            let vars = BTreeMap::new();
                            let context = CookContext {
                                w: 64,
                                h: 32,
                                seed: 1,
                                format,
                                tile: true,
                                inputs: &inputs,
                                input_formats: &input_formats,
                                params: &params,
                                vars: &vars,
                                resource: &|_| None,
                            };
                            let reference = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);
                            let (actual, _, stats) =
                                materialcraft_nodes::pattern::cook_with_executor(&context, &[], false, format, None, Some(&executor), None).unwrap();
                            let stats = stats.expect("FX-Map must use the GPU");
                            if kind == Kind::Gray && format == OutputFormat::U8 && pattern == 2 && blend == 0 {
                                eprintln!("FX-Map adapter: {}", stats.adapter);
                            }
                            assert_eq!(stats.readback_bytes, 0);
                            let ComputedImage::Device(plane) = actual else { panic!("FX-Map must publish a device plane") };
                            let label = format!("{kind:?}/{format:?}/{pattern}/{blend}/{filtering}/{premultiplied}");
                            compare(&plane.download().unwrap(), &reference, format, &label);
                            if pattern == 2 && blend == 0 {
                                let resident = MaterialImage::new([64, 32], kind, format, Arc::clone(&plane), || None);
                                let params = resolve_params(
                                    definition,
                                    &BTreeMap::from([
                                        ("pattern".into(), Value::PatternGraph(Box::new(graph(256, 1, 0, false)))),
                                        ("color_mode".into(), Value::Bool(kind == Kind::Color)),
                                    ]),
                                );
                                let host = reference.clone();
                                let host_context = CookContext { inputs: &[Some(host.clone()), Some(host)], params: &params, ..context };
                                let expected = output_precision::apply((definition.cook)(&host_context).unwrap().remove(0), format);
                                let device_context = CookContext { inputs: &[None, None], params: &params, ..context };
                                let (result, _, stats) = materialcraft_nodes::pattern::cook_with_material_inputs(
                                    &device_context,
                                    &[],
                                    false,
                                    format,
                                    &[Some(&resident), Some(&resident)],
                                    Some(&executor),
                                    None,
                                )
                                .unwrap();
                                let stats = stats.unwrap();
                                assert!(stats.reused_input_bytes > 0);
                                assert_eq!(stats.readback_bytes, 0);
                                assert!(resident.ready_host().is_none());
                                compare(&result.into_host().unwrap(), &expected, format, &label);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn empty_and_rectangular_fx_maps_render_on_the_gpu() {
    logs();
    let executor = NativeFilters::new(true, None);
    let definition = find("fx_map").unwrap();
    for kind in [Kind::Gray, Kind::Color] {
        for pattern in [0, 9, 256] {
            let params = resolve_params(
                definition,
                &BTreeMap::from([
                    ("pattern".into(), Value::PatternGraph(Box::new(graph(pattern, 1, 1, false)))),
                    ("background".into(), Value::Float4([0.1, 0.4, 0.7, 0.9])),
                    ("color_mode".into(), Value::Bool(kind == Kind::Color)),
                ]),
            );
            let vars = BTreeMap::new();
            let context = CookContext {
                w: 73,
                h: 41,
                seed: 1,
                format: OutputFormat::U16,
                tile: true,
                inputs: &[],
                input_formats: &[],
                params: &params,
                vars: &vars,
                resource: &|_| None,
            };
            let reference = output_precision::apply((definition.cook)(&context).unwrap().remove(0), context.format);
            let (actual, _, stats) =
                materialcraft_nodes::pattern::cook_with_executor(&context, &[], false, context.format, None, Some(&executor), None).unwrap();
            assert!(stats.is_some());
            compare(&actual.into_host().unwrap(), &reference, context.format, "rectangular FX-Map");
        }
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn streamed_fx_map_draws_preserve_unsaturated_accumulation_on_device() {
    logs();
    let executor = NativeFilters::new(true, None);
    let definition = find("fx_map").unwrap();
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    for _ in 0..7 {
        let parent = pattern.nodes.len() - 1;
        let child = pattern.add(PatternNodeKind::Quadrant).unwrap();
        pattern.nodes[parent].children[0] = Some(child);
    }
    let iterate = pattern.add(PatternNodeKind::Iterate).unwrap();
    pattern.nodes[7].children[0] = Some(iterate);
    pattern.nodes[8].parameters.insert("numberadded".into(), Value::Int(9000));
    let stamp = pattern.add(PatternNodeKind::Quadrant).unwrap();
    pattern.nodes[8].children[1] = Some(stamp);
    pattern.nodes[9].parameters =
        BTreeMap::from([("patterntype".into(), Value::Int(2)), ("patternsize".into(), Value::Float2([1024.0; 2])), ("opacity".into(), Value::Float(0.0002))]);
    for format in [OutputFormat::U16, OutputFormat::F32] {
        let params = resolve_params(
            definition,
            &BTreeMap::from([
                ("pattern".into(), Value::PatternGraph(Box::new(pattern.clone()))),
                ("roughness".into(), Value::Float(0.0)),
                ("color_mode".into(), Value::Bool(false)),
            ]),
        );
        let vars = BTreeMap::new();
        let context =
            CookContext { w: 4, h: 4, seed: 1, format, tile: false, inputs: &[], input_formats: &[], params: &params, vars: &vars, resource: &|_| None };
        let reference = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);
        let (actual, _, stats) = materialcraft_nodes::pattern::cook_with_executor(&context, &[], false, format, None, Some(&executor), None).unwrap();
        let stats = stats.unwrap();
        assert!(stats.dispatches > 1, "the fixture must cross a device batch boundary");
        assert_eq!(stats.readback_bytes, 0);
        let actual = actual.into_host().unwrap();
        compare(&actual, &reference, format, "streamed draws");
        let (device, _, traversal) = materialcraft_nodes::pattern::cook_with_material_inputs(&context, &[], false, format, &[], Some(&executor), None).unwrap();

        // Crossing a traversal dispatch boundary must preserve all raster chunks
        assert!(traversal.unwrap().dispatches >= stats.dispatches + 2);
        compare(&device.into_host().unwrap(), &reference, format, "streamed GPU records");
        if format == OutputFormat::F32 {
            assert!(actual.data().iter().all(|value| *value > 1.0));
        }
    }
}

#[test]
fn fx_map_atlas_keeps_mip_chains_together_and_respects_both_limits() {
    let image = 2048 * 2048 * 4;
    let chain = image + image / 3;
    let limit = u64::from(2 * image) * 4;
    let offsets = [0, 0, image];
    let total = image + chain;

    let split = super::first_atlas_words(total, &offsets, limit, 5).unwrap();
    assert!(offsets.contains(&split));
    assert!(u64::from(split.max(total - split)) * 4 <= limit);
    assert!(super::first_atlas_words(total, &offsets, limit, 4).is_none());
    assert!(super::first_atlas_words(total, &offsets, u64::from(image) * 4, 5).is_none());
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn fx_map_image_coordinates_and_split_mips_match_cpu() {
    use crate::compute::{blur_device::filter_instance, filter_gpu::FilterGpu};
    use craft_gpu_device::{Preference, Request, open};
    logs();

    // Two full-resolution planes fit one binding until automatic filtering adds mip levels
    let limits = wgpu::Limits { max_storage_buffer_binding_size: 1 << 18, max_storage_buffers_per_shader_stage: 5, ..Default::default() };
    let request = Request { limits: Some(limits), ..Default::default() };
    let opened = open(&filter_instance().unwrap(), None, &Preference::Auto, &request).unwrap();
    let gpu = FilterGpu { info: opened.adapter.get_info(), device: opened.device, queue: opened.queue, health: opened.health };
    let executor = NativeFilters::new(true, Some(gpu));
    let definition = find("fx_map").unwrap();
    let format = OutputFormat::U16;
    let image = Image::generate(128, 64, Kind::Color, |x, y| [x as f32 / 127.0, y as f32 / 63.0, ((x + y) % 3) as f32 / 2.0, 0.8]);
    let image = output_precision::apply(image, format);
    let background = output_precision::apply(Image::filled(128, 64, Kind::Color, [0.2; 4]), format);
    let vars = BTreeMap::new();
    let mut first_mip = None;
    for (label, rotation, size, filtering, split) in [
        ("split atlas", 0.125, [0.31, -0.33], 0, true),
        ("near-axis nearest", 0.000002, [0.63, -0.71], 2, false),
        ("near-axis mip", 0.25000006, [0.31, -0.33], 0, false),
        ("large footprint", 0.0, [131072.0, 0.61], 0, false),
    ] {
        let mut pattern = graph(256, 1, filtering, false);
        pattern.nodes[0].parameters.insert("patternrotation".into(), Value::Float(rotation));
        pattern.nodes[0].parameters.insert("patternsize".into(), Value::Float2(size));
        let params =
            resolve_params(definition, &BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(pattern))), ("color_mode".into(), Value::Bool(true))]));
        let inputs = [split.then(|| background.clone()), Some(image.clone())];
        let context = CookContext {
            w: 128,
            h: 64,
            seed: 1,
            format,
            tile: false,
            inputs: &inputs,
            input_formats: &[format; 2],
            params: &params,
            vars: &vars,
            resource: &|_| None,
        };
        let reference = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);
        let (actual, _, stats) = materialcraft_nodes::pattern::cook_with_executor(&context, &[], false, format, None, Some(&executor), None).unwrap();

        assert!(stats.is_some(), "{label} must use the GPU");
        if !split && filtering == 0 {
            let stats = stats.unwrap();

            assert_eq!(stats.device_copy_bytes, 0, "the first mip should sample the uploaded image directly");

            if let Some((dispatches, uploaded)) = first_mip {
                assert!(stats.dispatches < dispatches);
                assert!(stats.input_upload_bytes < uploaded);
                assert!(stats.reused_input_bytes > 0);
            } else {
                first_mip = Some((stats.dispatches, stats.input_upload_bytes));
            }
        }
        assert!(reference.data().iter().any(|&v| v > 0.3), "{label} must cover pixels");
        compare(&actual.into_host().unwrap(), &reference, format, label);
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn fx_map_image_stamps_fit_four_storage_bindings() {
    use crate::compute::{blur_device::filter_instance, filter_gpu::FilterGpu};
    use craft_gpu_device::{Preference, Request, open};
    logs();
    let request = Request { limits: Some(wgpu::Limits { max_storage_buffers_per_shader_stage: 4, ..Default::default() }), ..Default::default() };
    let opened = open(&filter_instance().unwrap(), None, &Preference::Auto, &request).unwrap();
    let gpu = FilterGpu { info: opened.adapter.get_info(), device: opened.device, queue: opened.queue, health: opened.health };
    let executor = NativeFilters::new(true, Some(gpu));
    let definition = find("fx_map").unwrap();
    let params = resolve_params(
        definition,
        &BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(graph(256, 1, 0, false)))), ("color_mode".into(), Value::Bool(true))]),
    );
    let source = output_precision::apply(Image::generate(64, 32, Kind::Color, |x, y| [x as f32 / 63.0, y as f32 / 31.0, 0.3, 0.8]), OutputFormat::U16);
    let vars = BTreeMap::new();
    let context = CookContext {
        w: 32,
        h: 16,
        seed: 1,
        format: OutputFormat::U16,
        tile: false,
        inputs: &[None, Some(source)],
        input_formats: &[OutputFormat::U16; 2],
        params: &params,
        vars: &vars,
        resource: &|_| None,
    };
    let reference = output_precision::apply((definition.cook)(&context).unwrap().remove(0), context.format);
    let (actual, _, stats) = materialcraft_nodes::pattern::cook_with_executor(&context, &[], false, context.format, None, Some(&executor), None).unwrap();
    assert_eq!(stats.unwrap().readback_bytes, 0);
    compare(&actual.into_host().unwrap(), &reference, context.format, "four storage bindings");
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn deep_fx_map_keeps_scopes_and_draw_order_across_device_dispatches() {
    logs();
    let executor = NativeFilters::new(true, None);
    let definition = find("fx_map").unwrap();

    // A shared subtree produces 65,536 draws, exceeding the old node and visit limits
    // The root variable must survive multiple dispatches
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Dot);
    for _ in 0..65 {
        let parent = pattern.nodes.len() - 1;
        pattern.nodes[parent].children[0] = Some(pattern.add(PatternNodeKind::Dot).unwrap());
    }
    let parent = pattern.nodes.len() - 1;
    pattern.nodes[parent].children[0] = Some(pattern.add(PatternNodeKind::Quadrant).unwrap());
    let mut offset = FunctionGraph::default();
    let pos = offset.add("get_float2", &[], Some(Value::Text("$pos".into())));
    let gain = offset.add("dot", &[pos, pos], None);
    let write = offset.add("set", &[gain], Some(Value::Text("gain".into())));
    let zero = offset.add_constant(Value::Float2([0.0; 2]));
    offset.output = Some(offset.add("sequence", &[write, zero], None));
    pattern.nodes.last_mut().unwrap().parameters.insert("branchoffset".into(), Value::Function(Box::new(offset)));

    // A background stamp pushes the ordered draw stream into a second raster batch
    pattern.nodes.last_mut().unwrap().parameters.insert("patterntype".into(), Value::Int(2));
    pattern.nodes.last_mut().unwrap().parameters.insert("opacity".into(), Value::Float(0.125));
    for _ in 0..8 {
        let parent = pattern.nodes.len() - 1;
        let child = pattern.add(PatternNodeKind::Quadrant).unwrap();
        pattern.nodes[parent].children.fill(Some(child));
    }
    let mut opacity = FunctionGraph::default();
    let gain = opacity.add("get_float1", &[], Some(Value::Text("gain".into())));
    let pos = opacity.add("get_float2", &[], Some(Value::Text("$pos".into())));
    let r2 = opacity.add("dot", &[pos, pos], None);
    opacity.output = Some(opacity.add("mul", &[gain, r2], None));
    pattern.nodes.last_mut().unwrap().parameters =
        BTreeMap::from([("patterntype".into(), Value::Int(2)), ("opacity".into(), Value::Function(Box::new(opacity)))]);
    let stats = check_program(&executor, definition, pattern, 256);
    assert!(stats.dispatches > 2 && stats.reused_input_bytes > 0);
}

fn check_program(
    executor: &NativeFilters,
    definition: &materialcraft_nodes::NodeDefinition,
    pattern: PatternGraph,
    size: u32,
) -> materialcraft_nodes::atomic::BlurExecution {
    let params = resolve_params(
        definition,
        &BTreeMap::from([
            ("pattern".into(), Value::PatternGraph(Box::new(pattern))),
            ("roughness".into(), Value::Float(0.0)),
            ("color_mode".into(), Value::Bool(false)),
        ]),
    );
    let vars = BTreeMap::new();
    let context = CookContext {
        w: size,
        h: size,
        seed: 13,
        format: OutputFormat::F32,
        tile: false,
        inputs: &[],
        input_formats: &[],
        params: &params,
        vars: &vars,
        resource: &|_| None,
    };
    let expected = (definition.cook)(&context).unwrap().remove(0);
    let (actual, _, stats) = materialcraft_nodes::pattern::cook_with_material_inputs(&context, &[], false, context.format, &[], Some(executor), None).unwrap();
    let stats = stats.unwrap();
    assert!(stats.readback_bytes > 0 && stats.dispatches >= 2);
    assert!(matches!(actual, ComputedImage::Device(_)));
    let actual = actual.into_host().unwrap();
    assert!(actual.data().iter().any(|&v| v > 0.0));
    compare(&actual, &expected, context.format, "GPU traversal");
    stats
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn fx_map_loop_carries_local_values_into_a_later_property() {
    logs();
    let executor = NativeFilters::new(true, None);
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let mut offset = FunctionGraph::default();
    let zero = offset.add_constant(Value::Float(0.0));
    let init = offset.add("set", &[zero], Some(Value::Text("alpha".into())));
    let done = offset.add_constant(Value::Bool(false));
    let old = offset.add("get_float1", &[], Some(Value::Text("alpha".into())));
    let increment = offset.add_constant(Value::Float(0.125));
    let plus = offset.add("add", &[old, increment], None);
    let step = offset.add("set", &[plus], Some(Value::Text("alpha".into())));
    offset.output = Some(offset.add("while", &[init, done, step], Some(Value::Int(3))));
    let mut color = FunctionGraph::default();
    color.output = Some(color.add("get_float1", &[], Some(Value::Text("alpha".into()))));
    let child = pattern.add(PatternNodeKind::Quadrant).unwrap();
    pattern.nodes[0].children[0] = Some(child);
    pattern.nodes[0].parameters = BTreeMap::from([("patterntype".into(), Value::Int(2)), ("opacity".into(), Value::Function(Box::new(offset)))]);
    pattern.nodes[1].parameters = BTreeMap::from([("patterntype".into(), Value::Int(2)), ("opacity".into(), Value::Function(Box::new(color)))]);
    check_program(&executor, find("fx_map").unwrap(), pattern, 32);
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn six_level_fx_map_preserves_overlapping_branches_and_shared_random_draws() {
    logs();
    let executor = NativeFilters::new(true, None);
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let branch = pattern.add(PatternNodeKind::Quadrant).unwrap();
    pattern.nodes[0].children.fill(Some(branch));
    let mut opacity = FunctionGraph::default();
    let pos = opacity.add("get_float2", &[], Some(Value::Text("$pos".into())));
    let x = opacity.add("swizzle1", &[pos], Some(Value::Int(0)));
    let half = opacity.add_constant(Value::Float(0.5));
    let left = opacity.add("lr", &[x, half], None);
    let noise = opacity.add("rand", &[half], None);
    let raised = opacity.add("add", &[noise, half], None);
    let selected = opacity.add("ifelse", &[left, noise, raised], None);
    opacity.output = Some(opacity.add("mul", &[selected, noise], None));
    pattern.nodes[1].parameters = BTreeMap::from([
        ("patterntype".into(), Value::Int(2)),
        ("patternsize".into(), Value::Float2([3.0; 2])),
        ("blendingmode".into(), Value::Int(1)),
        ("opacity".into(), Value::Function(Box::new(opacity))),
    ]);
    for _ in 1..6 {
        let parent = pattern.nodes.len() - 1;
        pattern.nodes[parent].children[0] = Some(pattern.add(PatternNodeKind::Quadrant).unwrap());
    }
    check_program(&executor, find("fx_map").unwrap(), pattern, 32);
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn fixed_empty_switch_skips_nested_repetitions_and_unreachable_properties() {
    logs();
    let executor = NativeFilters::new(true, None);
    let definition = find("fx_map").unwrap();
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Iterate);
    let inner = pattern.add(PatternNodeKind::Iterate).unwrap();
    let switch = pattern.add(PatternNodeKind::Switch).unwrap();
    pattern.nodes[0].children[1] = Some(inner);
    pattern.nodes[0].parameters.insert("numberadded".into(), Value::Int(300));
    pattern.nodes[1].children[1] = Some(switch);
    pattern.nodes[1].parameters.insert("numberadded".into(), Value::Int(10_000));
    pattern.nodes[2].parameters.insert("switch".into(), Value::Bool(false));
    pattern.add(PatternNodeKind::Quadrant).unwrap();
    let mut wrong_type = FunctionGraph::default();
    wrong_type.output = Some(wrong_type.add("const_int1", &[], Some(Value::Int(1))));
    pattern.nodes[3].parameters.insert("frameoffset".into(), Value::Function(Box::new(wrong_type)));
    let params = resolve_params(
        definition,
        &BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(pattern))), ("background".into(), Value::Float4([0.75; 4]))]),
    );
    let vars = BTreeMap::new();
    let format = OutputFormat::F32;
    let context = CookContext { w: 4, h: 4, seed: 1, format, tile: false, inputs: &[], input_formats: &[], params: &params, vars: &vars, resource: &|_| None };

    let expected = (definition.cook)(&context).unwrap().remove(0);
    let (actual, _, stats) = materialcraft_nodes::pattern::cook_with_material_inputs(&context, &[], false, format, &[], Some(&executor), None).unwrap();

    assert!(stats.is_some());
    compare(&actual.into_host().unwrap(), &expected, format, "empty switch");
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn fx_map_float_background_filter_handles_cancellation_and_infinity() {
    logs();
    let executor = NativeFilters::new(true, None);
    let definition = find("fx_map").unwrap();
    let params = resolve_params(
        definition,
        &BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(graph(0, 0, 0, false)))), ("color_mode".into(), Value::Bool(false))]),
    );
    let vars = BTreeMap::new();
    let large = (1_u32 << 30) as f32;
    for (format, values) in [(OutputFormat::F32, [large, -large, 1.0, 1.0]), (OutputFormat::F16, [f32::INFINITY, 1.0, 0.0, 0.0])] {
        let source = Image::gray(2, 2, |x, y| values[(x + 2 * y) as usize]);
        let context = CookContext {
            w: 1,
            h: 1,
            seed: 1,
            format,
            tile: false,
            inputs: &[Some(source)],
            input_formats: &[format],
            params: &params,
            vars: &vars,
            resource: &|_| None,
        };

        let expected = (definition.cook)(&context).unwrap().remove(0);
        let (actual, _, stats) = materialcraft_nodes::pattern::cook_with_executor(&context, &[], false, format, None, Some(&executor), None).unwrap();

        assert!(stats.is_some());
        assert_eq!(actual.into_host().unwrap().data(), expected.data());
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn fx_map_rejects_an_overflow_before_output_quantization() {
    logs();
    let executor = NativeFilters::new(true, None);
    let definition = find("fx_map").unwrap();
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    pattern.nodes[0].parameters.insert("patterntype".into(), Value::Int(2));
    pattern.nodes[0].parameters.insert("opacity".into(), Value::Float(3.0e38));
    let params = resolve_params(
        definition,
        &BTreeMap::from([
            ("pattern".into(), Value::PatternGraph(Box::new(pattern))),
            ("color_mode".into(), Value::Bool(false)),
            ("opacity".into(), Value::Float(1.0)),
        ]),
    );
    let vars = BTreeMap::new();
    let format = OutputFormat::F32;
    let context = CookContext {
        w: 4,
        h: 4,
        seed: 1,
        format,
        tile: false,
        inputs: &[Some(Image::gray(4, 4, |_, _| 3.0e38))],
        input_formats: &[format],
        params: &params,
        vars: &vars,
        resource: &|_| None,
    };

    assert!((definition.cook)(&context).is_err());
    let result = materialcraft_nodes::pattern::cook_with_executor(&context, &[], false, format, None, Some(&executor), None);
    assert!(result.is_err());
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn fx_map_preserves_undefined_background_channels() {
    logs();
    let executor = NativeFilters::new(true, None);
    let definition = find("fx_map").unwrap();
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    pattern.nodes[0].parameters =
        BTreeMap::from([("patterntype".into(), Value::Int(17)), ("opacity".into(), Value::Float(0.0)), ("patternsuppl".into(), Value::Float(0.0))]);
    let params =
        resolve_params(definition, &BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(pattern))), ("color_mode".into(), Value::Bool(false))]));
    let vars = BTreeMap::new();
    let format = OutputFormat::F32;
    let inputs = [Some(Image::gray(4, 4, |x, _| if x == 2 { f32::NAN } else { 0.25 }))];
    let context =
        CookContext { w: 4, h: 4, seed: 1, format, tile: false, inputs: &inputs, input_formats: &[format], params: &params, vars: &vars, resource: &|_| None };

    let expected = (definition.cook)(&context).unwrap().remove(0);
    let (actual, _, stats) = materialcraft_nodes::pattern::cook_with_material_inputs(&context, &[], false, format, &[], Some(&executor), None).unwrap();
    let actual = actual.into_host().unwrap();

    assert!(stats.unwrap().readback_bytes > 0);
    assert!(expected.data().iter().any(|v| v.is_nan()));
    assert!(actual.data().iter().zip(expected.data()).all(|(a, b)| a.to_bits() == b.to_bits()));
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn fx_map_validates_grayscale_tint_only_for_a_selected_image() {
    logs();
    let executor = NativeFilters::new(true, None);
    let definition = find("fx_map").unwrap();
    let tint = Value::Float4([f32::INFINITY, 0.0, 0.0, 1.0]);
    for opacity in [
        Value::Function(Box::new(FunctionGraph::input("tint", ValueType::Float4))),
        Value::Function(Box::new(FunctionGraph::constant(tint.clone()))),
        Value::Float4([1.0, 1.0, 1.0, f32::INFINITY]),
    ] {
        let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
        pattern.nodes[0].parameters = BTreeMap::from([
            ("patterntype".into(), Value::Int(1)),
            ("imageindex".into(), Value::Function(Box::new(FunctionGraph::input("slot", ValueType::Integer)))),
            ("opacity".into(), opacity),
        ]);
        let params = resolve_params(
            definition,
            &BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(pattern))), ("color_mode".into(), Value::Bool(false))]),
        );
        let vars = BTreeMap::from([("slot".into(), Value::Int(0)), ("tint".into(), tint.clone())]);
        let format = OutputFormat::F32;
        let context =
            CookContext { w: 4, h: 4, seed: 1, format, tile: false, inputs: &[], input_formats: &[], params: &params, vars: &vars, resource: &|_| None };
        let cook = |context: &CookContext| materialcraft_nodes::pattern::cook_with_material_inputs(context, &[], false, format, &[], Some(&executor), None);

        let expected = (definition.cook)(&context).unwrap().remove(0);
        let (actual, _, stats) = cook(&context).unwrap();
        assert!(stats.is_some());
        compare(&actual.into_host().unwrap(), &expected, format, "no image selected");

        let wired = CookContext { inputs: &[None, Some(Image::gray(4, 4, |_, _| 1.0))], ..context };
        assert!((definition.cook)(&wired).is_err());
        assert!(cook(&wired).is_err());
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn fx_map_bounded_bells_stay_asynchronous_across_float_batches() {
    logs();
    let executor = NativeFilters::new(true, None);
    let definition = find("fx_map").unwrap();
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Iterate);
    pattern.nodes[0].children[1] = Some(pattern.add(PatternNodeKind::Quadrant).unwrap());
    pattern.nodes[0].parameters.insert("numberadded".into(), Value::Int(64));
    pattern.nodes[1].parameters =
        BTreeMap::from([("patterntype".into(), Value::Int(5)), ("blendingmode".into(), Value::Int(0)), ("opacity".into(), Value::Float4([1.0; 4]))]);
    let params = resolve_params(
        definition,
        &BTreeMap::from([
            ("pattern".into(), Value::PatternGraph(Box::new(pattern))),
            ("color_mode".into(), Value::Bool(true)),
            ("roughness".into(), Value::Float(0.0)),
        ]),
    );
    let vars = BTreeMap::new();
    let format = OutputFormat::F32;
    let context = CookContext { w: 4, h: 4, seed: 1, format, tile: false, inputs: &[], input_formats: &[], params: &params, vars: &vars, resource: &|_| None };
    let mut previous = None;
    for _ in 0..2 {
        let (actual, _, stats) =
            materialcraft_nodes::pattern::cook_with_executor(&context, &[], false, format, previous.as_ref(), Some(&executor), None).unwrap();
        let ComputedImage::Device(plane) = actual else { panic!("expected resident result") };
        assert_eq!(stats.unwrap().readback_bytes, 0);
        previous = Some(MaterialImage::new([4, 4], Kind::Color, format, plane, || None));
    }

    let result = previous.unwrap();
    assert!(result.host().unwrap().data().iter().any(|&v| v > 1.0));
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn gray_bitmap_tints_preserve_rounded_coverage_at_every_stored_level() {
    let gpu = NativeFilters::new(true, None);
    let definition = find("fx_map").unwrap();
    let mut pattern = graph(256, 1, 2, false);
    let fields = &mut pattern.nodes[0].parameters;
    fields.insert("patternsize".into(), Value::Float2([1.0; 2]));
    fields.insert("frameoffset".into(), Value::Float2([0.0; 2]));
    fields.insert("patternrotation".into(), Value::Float(0.0));
    fields.insert("opacity".into(), Value::Float(0.62345));
    let params =
        resolve_params(definition, &BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(pattern))), ("color_mode".into(), Value::Bool(false))]));
    let source = Image::gray(256, 256, |x, y| (y * 256 + x) as f32 / 65535.0).with_integer_sampling(true);
    let format = OutputFormat::U16;
    let context = CookContext {
        w: 256,
        h: 256,
        seed: 0,
        format,
        tile: true,
        inputs: &[None, Some(source)],
        input_formats: &[format; 2],
        params: &params,
        vars: &BTreeMap::new(),
        resource: &|_| None,
    };
    let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);
    let (output, _, _) = materialcraft_nodes::pattern::cook_with_executor(&context, &[], false, format, None, Some(&gpu), None).unwrap();
    let ComputedImage::Device(plane) = output else { panic!("expected device stamps") };
    let image = plane.download().unwrap();

    assert!(expected.data().windows(2).any(|pair| pair[0] != pair[1]));

    let mismatches = image.data().iter().zip(expected.data()).filter(|(a, b)| a != b).count();

    assert_eq!(mismatches, 0);
}

use crate::compute::NativeFilters;
use craft_texture::{Image, Kind};
use materialcraft_core::{FunctionGraph, OutputFormat, PatternGraph, PatternNodeKind, Value};
use materialcraft_nodes::{
    CookContext,
    atomic::{BlurAxis, BlurExecution, BlurExecutor, ComputedImage, MaterialPlane},
    find,
    pattern::{GpuRaster, GpuTraversal, ResidentQuadrants, TRAVERSAL_WORDS, cook_with_material_inputs},
    resolve_params,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, atomic::AtomicBool},
};

// Exhaust the resident budget to exercise the host-planned raster on the same adapter.
struct HostPlanned<'a>(&'a NativeFilters);

impl BlurExecutor for HostPlanned<'_> {
    fn execute(&self, image: &Image, passes: &[BlurAxis], destination: OutputFormat, cancel: Option<&AtomicBool>) -> Option<(Image, BlurExecution)> {
        self.0.execute(image, passes, destination, cancel)
    }

    fn require_fx_map_gpu(&self) -> bool {
        true
    }

    fn fx_map_resident(
        &self,
        job: &GpuTraversal<'_>,
        params: &ResidentQuadrants,
        format: OutputFormat,
        cancel: Option<&AtomicBool>,
    ) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        let limited = ResidentQuadrants { sample_limit: 0, levels: params.levels.clone(), ..*params };
        assert!(self.0.fx_map_resident(job, &limited, format, cancel).is_none(), "published a partial image after exceeding the sample budget");
        None
    }

    fn fx_map_traversal(&self, job: &GpuTraversal<'_>, cancel: Option<&AtomicBool>) -> Option<(Vec<[u32; TRAVERSAL_WORDS]>, BlurExecution)> {
        self.0.fx_map_traversal(job, cancel)
    }

    fn fx_map(&self, batch: &GpuRaster<'_>, format: OutputFormat, cancel: Option<&AtomicBool>) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        self.0.fx_map(batch, format, cancel)
    }
}

fn overlapping_quadrants(depth: usize) -> PatternGraph {
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    for parent in 0..depth {
        let child = pattern.add(PatternNodeKind::Quadrant).unwrap();
        pattern.nodes[parent].children.fill(Some(child));
    }

    let mut opacity = FunctionGraph::default();
    let unit = opacity.add_constant(Value::Float(1.0));
    opacity.output = Some(opacity.add("rand", &[unit], None));
    let mut offset = FunctionGraph::default();
    let range = offset.add_constant(Value::Float(0.75));
    let x = offset.add("rand", &[range], None);
    let y = offset.add("rand", &[range], None);
    offset.output = Some(offset.add("vector2", &[x, y], None));

    let first = depth.min(7);
    for node in &mut pattern.nodes[..first] {
        node.parameters.insert("patterntype".into(), Value::Int(0));
    }
    for node in &mut pattern.nodes[first..] {
        node.parameters = BTreeMap::from([
            ("patterntype".into(), Value::Int(11)),
            ("patternsize".into(), Value::Float2([3.0, 10.0])),
            ("opacity".into(), Value::Function(Box::new(opacity.clone()))),
            ("frameoffset".into(), Value::Function(Box::new(offset.clone()))),
        ]);
    }

    pattern
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_quadrants_match_host_planned_raster_bit_for_bit() {
    super::logs();
    let gpu = NativeFilters::new(true, None);
    check(&gpu, overlapping_quadrants(10), OutputFormat::F32, [256, 64]);

    // An 8K axis shares bins across workgroups while retaining the same wrapped stamp order
    let (host, resident, _) = compare_pixels(&gpu, overlapping_quadrants(5), OutputFormat::U16, [8192, 64], &[], 0.265924);
    assert!(resident < host);

    // A fixed-size noise source can be smaller than the tree's grid of leaf stamps.
    let mut tiny = overlapping_quadrants(5);
    let params = &mut tiny.nodes[5].parameters;
    params.insert("patterntype".into(), Value::Int(2));
    params.remove("frameoffset");
    params.remove("patternsize");
    check(&gpu, tiny, OutputFormat::U16, [16, 16]);
    // The shorter tree uses a maximum blend and covers both sides of the wrap.
    let mut pattern = overlapping_quadrants(7);
    let params = &mut pattern.nodes[7].parameters;
    params.insert("blendingmode".into(), Value::Int(1));
    params.insert("patterntype".into(), Value::Int(6));
    params.insert("patternsize".into(), Value::Float2([1.0, 5.0]));
    check(&gpu, pattern, OutputFormat::U16, [512, 128]);
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_fractional_quadrants_preserve_wrapped_additive_order() {
    super::logs();
    let gpu = NativeFilters::new(true, None);
    let mut size = FunctionGraph::default();
    let minimum = size.add_constant(Value::Float(0.4));
    let range = size.add_constant(Value::Float(1.6));
    let x = size.add("rand", &[range], None);
    let y = size.add("rand", &[range], None);
    let width = size.add("add", &[minimum, x], None);
    let height = size.add("add", &[minimum, y], None);
    size.output = Some(size.add("vector2", &[width, height], None));

    for (shape, rotation) in [(3, 0.0), (8, 0.25), (13, 0.25)] {
        let mut pattern = overlapping_quadrants(8);
        for node in &mut pattern.nodes[7..] {
            node.parameters.insert("patterntype".into(), Value::Int(shape));
            node.parameters.insert("patternrotation".into(), Value::Float(rotation));
            node.parameters.insert("patternsize".into(), Value::Function(Box::new(size.clone())));
            let Some(Value::Function(opacity)) = node.parameters.get_mut("opacity") else { panic!("expected animated opacity") };
            let base = opacity.add_constant(Value::Float(1.0));
            opacity.output = Some(opacity.add("add", &[base, opacity.output.unwrap()], None));
        }
        check(&gpu, pattern, OutputFormat::F32, [1024, 512]);
    }
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_shallow_quadrants_keep_child_order_with_rotating_stamps() {
    super::logs();
    let gpu = NativeFilters::new(true, None);
    let mut turns = FunctionGraph::default();
    let unit = turns.add_constant(Value::Float(1.0));
    turns.output = Some(turns.add("rand", &[unit], None));
    for (depth, rotation) in [(5, Value::Float(0.0)), (6, Value::Float(0.127)), (7, Value::Function(Box::new(turns)))] {
        let mut pattern = overlapping_quadrants(depth);
        let params = &mut pattern.nodes[depth].parameters;
        params.insert("patterntype".into(), Value::Int(8));
        params.insert("patternsize".into(), Value::Float2([5.0, 1.0]));
        params.insert("patternrotation".into(), rotation);
        check(&gpu, pattern, OutputFormat::F32, [128, 128]);
    }
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_multiperiod_stamps_preserve_overlaps_and_traversal_order() {
    super::logs();
    let gpu = NativeFilters::new(true, None);
    for depth in [5, 9] {
        let mut pattern = overlapping_quadrants(depth);
        let last = pattern.nodes[depth].parameters.clone();
        let mut extent = FunctionGraph::default();
        let range = extent.add_constant(Value::Float(7.0));
        let height = extent.add_constant(Value::Float(1.5));
        let width = extent.add("rand", &[range], None);
        extent.output = Some(extent.add("vector2", &[width, height], None));
        for node in &mut pattern.nodes[1..] {
            node.parameters = last.clone();
            node.parameters.insert("patternsize".into(), Value::Function(Box::new(extent.clone())));
        }
        pattern.nodes[1].parameters.insert("patternsize".into(), Value::Float2([1.5, 7.0]));
        check(&gpu, pattern, OutputFormat::F32, if depth == 5 { [64, 64] } else { [256, 128] });
    }
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_deep_branches_keep_wrapped_additive_order() {
    super::logs();
    let gpu = NativeFilters::new(true, None);
    let mut pattern = overlapping_quadrants(9);
    for node in &mut pattern.nodes[7..] {
        node.parameters.insert("patterntype".into(), Value::Int(6));
    }

    let branch = pattern.add(PatternNodeKind::Quadrant).unwrap();
    let children = pattern.nodes[1].children.clone();
    let alternate = pattern.nodes.last_mut().unwrap();
    alternate.children = children;
    alternate.parameters.insert("patterntype".into(), Value::Int(0));
    alternate.parameters.insert("branchoffset".into(), Value::Float2([0.03, -0.07]));
    pattern.nodes[0].children[..2].fill(Some(branch));

    for width in [2.0, 5.0] {
        for node in &mut pattern.nodes[7..=9] {
            node.parameters.insert("patternsize".into(), Value::Float2([width, 5.0]));
        }

        let (host_bytes, resident_bytes, _) = compare_tiled(&gpu, pattern.clone(), OutputFormat::F32, [256, 256], &[], 0.265924, (1, 1.0));
        assert!(resident_bytes < host_bytes / 100, "resident {resident_bytes}, host {host_bytes}");
    }
}

fn check(gpu: &NativeFilters, pattern: PatternGraph, format: OutputFormat, [w, h]: [u32; 2]) {
    compare(gpu, pattern, format, [w, h], &[]);
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_repeated_subtrees_keep_the_accumulator_after_early_completion() {
    super::logs();
    let gpu = NativeFilters::new(true, None);
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Iterate);
    let switch = pattern.add(PatternNodeKind::Switch).unwrap();
    pattern.nodes[0].children[1] = Some(switch);
    pattern.nodes[0].parameters.insert("numberadded".into(), Value::Int(16));
    let mut branch = FunctionGraph::default();
    let unit = branch.add_constant(Value::Float(1.0));
    let threshold = branch.add_constant(Value::Float(0.125));
    let roll = branch.add("rand", &[unit], None);
    branch.output = Some(branch.add("gt", &[roll, threshold], None));
    pattern.nodes[1].parameters.insert("switch".into(), Value::Function(Box::new(branch)));

    let child = pattern.add(PatternNodeKind::Quadrant).unwrap();
    pattern.nodes[1].children[1] = Some(child);
    for parent in 2..7 {
        let next = pattern.add(PatternNodeKind::Quadrant).unwrap();
        pattern.nodes[parent].children.fill(Some(next));
        pattern.nodes[parent].parameters.insert("patterntype".into(), Value::Int(0));
    }
    let mut leaf = overlapping_quadrants(0).nodes.remove(0).parameters;
    leaf.insert("patterntype".into(), Value::Int(16));
    leaf.insert("patternsize".into(), Value::Float2([1.5, 0.5]));
    leaf.insert("blendingmode".into(), Value::Int(1));
    pattern.nodes[7].parameters = leaf;

    for span in [1.0, 4.0] {
        if span > 1.0 {
            let mut size = FunctionGraph::default();
            size.output = Some(size.add_constant(Value::Float2([0.5, 20.0])));
            pattern.nodes[7].parameters.insert("patternsize".into(), Value::Function(Box::new(size)));
            pattern.nodes[7].parameters.insert("patternrotation".into(), Value::Float(0.125));
            pattern.nodes[7].parameters.insert("branchoffset".into(), Value::Float2([-1.9, 1.85]));
        }
        let (host_bytes, resident_bytes, _) = compare_tiled(&gpu, pattern.clone(), OutputFormat::F32, [128, 128], &[], 0.3, (3, span));
        assert!(host_bytes > 8192 * 64 && resident_bytes < host_bytes / 100);
    }
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_switched_iterations_keep_skipped_visits_in_order() {
    super::logs();
    let gpu = NativeFilters::new(true, None);
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Iterate);
    let switch = pattern.add(PatternNodeKind::Switch).unwrap();
    let leaf = pattern.add(PatternNodeKind::Quadrant).unwrap();
    pattern.nodes[0].children[1] = Some(switch);
    let mut initialize = FunctionGraph::default();
    let zero = initialize.add_constant(Value::Float(0.0));
    let count = initialize.add_constant(Value::Int(768));
    let reset = initialize.add("set", &[zero], Some(Value::Text("counter".into())));
    initialize.output = Some(initialize.add("sequence", &[reset, count], None));
    pattern.nodes[0].parameters.insert("numberadded".into(), Value::Function(Box::new(initialize)));
    pattern.nodes[1].children[1] = Some(leaf);
    let mut branch = FunctionGraph::default();
    let unit = branch.add_constant(Value::Float(1.0));
    let threshold = branch.add_constant(Value::Float(0.375));
    let roll = branch.add("rand", &[unit], None);
    branch.output = Some(branch.add("gt", &[roll, threshold], None));
    pattern.nodes[1].parameters.insert("switch".into(), Value::Function(Box::new(branch)));
    let mut increment = FunctionGraph::default();
    let current = increment.add("get_float1", &[], Some(Value::Text("counter".into())));
    let delta = increment.add_constant(Value::Float(0.001));
    let next = increment.add("add", &[current, delta], None);
    increment.output = Some(increment.add("set", &[next], Some(Value::Text("counter".into()))));
    let mut draw = overlapping_quadrants(0).nodes.remove(0).parameters;
    draw.insert("opacity".into(), Value::Function(Box::new(increment)));
    draw.insert("patterntype".into(), Value::Int(6));
    draw.insert("patternsize".into(), Value::Float2([0.09, 0.08]));
    pattern.nodes[2].parameters = draw;
    check(&gpu, pattern, OutputFormat::F32, [64, 64]);
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_bitmap_iterations_keep_a_nonuniform_background_under_dynamic_draws() {
    super::logs();
    let gpu = NativeFilters::new(true, None);
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Iterate);
    let leaf = pattern.add(PatternNodeKind::Quadrant).unwrap();
    pattern.nodes[0].children[1] = Some(leaf);
    let integer = |n| {
        let mut graph = FunctionGraph::default();
        graph.output = Some(graph.add_constant(Value::Int(n)));
        Value::Function(Box::new(graph))
    };
    pattern.nodes[0].parameters.insert("numberadded".into(), integer(30));
    pattern.nodes[1].parameters = BTreeMap::from([
        ("patterntype".into(), integer(1)),
        ("blendingmode".into(), integer(0)),
        ("imagefiltering".into(), integer(1)),
        ("patternsize".into(), Value::Float2([0.25, 0.5])),
    ]);
    let background = Image::gray(64, 64, |x, y| (x + 2 * y) as f32 / 256.0);
    let source = Image::filled(16, 16, Kind::Gray, [0.01; 4]);
    let inputs = [Some(background), Some(source)];
    let (host_bytes, resident_bytes, _) = compare_pixels(&gpu, pattern, OutputFormat::F32, [64, 64], &inputs, 0.5);
    let record_bytes = std::mem::size_of::<[u32; TRAVERSAL_WORDS]>() as u64;
    assert!(resident_bytes < record_bytes && host_bytes > record_bytes, "resident {resident_bytes}, host {host_bytes}");
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_bitmap_iterations_keep_rotated_draws_on_device_across_blocks() {
    super::logs();
    let gpu = NativeFilters::new(true, None);
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Iterate);
    let leaf = pattern.add(PatternNodeKind::Quadrant).unwrap();
    pattern.nodes[0].children[1] = Some(leaf);
    pattern.nodes[0].parameters.insert("numberadded".into(), Value::Int(16800));
    let mut rotation = FunctionGraph::default();
    let unit = rotation.add_constant(Value::Float(1.0));
    rotation.output = Some(rotation.add("rand", &[unit], None));
    let mut offset = FunctionGraph::default();
    let range = offset.add_constant(Value::Float(1.0));
    let x = offset.add("rand", &[range], None);
    let y = offset.add("rand", &[range], None);
    offset.output = Some(offset.add("vector2", &[x, y], None));
    pattern.nodes[1].parameters = BTreeMap::from([
        ("patterntype".into(), Value::Int(1)),
        ("patternsize".into(), Value::Float2([0.009, 0.008])),
        ("patternrotation".into(), Value::Function(Box::new(rotation))),
        ("frameoffset".into(), Value::Function(Box::new(offset))),
        ("blendingmode".into(), Value::Int(2)),
        ("imagefiltering".into(), Value::Int(0)),
    ]);
    let mut shapes = pattern.clone();
    shapes.nodes[1].parameters.insert("patterntype".into(), Value::Int(8));
    compare(&gpu, shapes, OutputFormat::U16, [256, 256], &[]);
    let image = Image::filled(128, 128, Kind::Gray, [0.75; 4]);
    compare(&gpu, pattern, OutputFormat::U16, [256, 256], &[None, Some(image)]);
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_cells_1_rotated_stamps_stay_on_device_at_2k() {
    super::logs();
    let gpu = NativeFilters::new(true, None);
    // Cells 1 at distance 14. Randomize centers across the wrap to isolate tile binning.
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Iterate);
    let leaf = pattern.add(PatternNodeKind::Quadrant).unwrap();
    pattern.nodes[0].children[1] = Some(leaf);
    pattern.nodes[0].parameters.insert("numberadded".into(), Value::Int(29 * 29));
    let mut turns = FunctionGraph::default();
    let unit = turns.add_constant(Value::Float(1.0));
    let x = turns.add("rand", &[unit], None);
    turns.output = Some(x);
    let mut offset = turns.clone();
    let y = offset.add("rand", &[unit], None);
    offset.output = Some(offset.add("vector2", &[x, y], None));
    pattern.nodes[1].parameters = BTreeMap::from([
        ("patterntype".into(), Value::Int(4)),
        ("patternsize".into(), Value::Float2([5.0 / 29.0; 2])),
        ("patternrotation".into(), Value::Function(Box::new(turns))),
        ("branchoffset".into(), Value::Function(Box::new(offset))),
        ("blendingmode".into(), Value::Int(1)),
    ]);

    let (host_bytes, resident_bytes, _) = compare_pixels(&gpu, pattern, OutputFormat::U16, [2048; 2], &[], 1.0);
    // The full traversal fits in a fraction of this image. Only status words should return.
    let record_bytes = std::mem::size_of::<[u32; TRAVERSAL_WORDS]>() as u64;
    assert!(resident_bytes < record_bytes && host_bytes > record_bytes, "resident {resident_bytes}, host {host_bytes}");
}

fn compare(gpu: &NativeFilters, pattern: PatternGraph, format: OutputFormat, size: [u32; 2], inputs: &[Option<Image>]) {
    let (host_bytes, resident_bytes, image_bytes) = compare_pixels(gpu, pattern, format, size, inputs, 0.265924);
    assert!(host_bytes > image_bytes, "expected traversal records, got {host_bytes} bytes");
    assert!(resident_bytes < image_bytes, "resident path read back {resident_bytes} bytes");
}

fn compare_pixels(
    gpu: &NativeFilters,
    pattern: PatternGraph,
    format: OutputFormat,
    [w, h]: [u32; 2],
    inputs: &[Option<Image>],
    opacity: f32,
) -> (u64, u64, u64) {
    compare_tiled(gpu, pattern, format, [w, h], inputs, opacity, (3, 1.0))
}

fn compare_tiled(
    gpu: &NativeFilters,
    pattern: PatternGraph,
    format: OutputFormat,
    [w, h]: [u32; 2],
    inputs: &[Option<Image>],
    opacity: f32,
    (tiling, span): (i32, f32),
) -> (u64, u64, u64) {
    let low = (1.0 - span) * 0.5;
    let window = Value::Float4([low, low + span, low, low + span]);
    let params = resolve_params(
        find("fx_map").unwrap(),
        &BTreeMap::from([
            ("pattern".into(), Value::PatternGraph(Box::new(pattern))),
            ("color_mode".into(), Value::Bool(false)),
            ("opacity".into(), Value::Float(opacity)),
            ("render_region".into(), window.clone()),
            ("tiling_region".into(), window),
        ]),
    );
    let vars = BTreeMap::from([("$tiling".into(), Value::Int(tiling))]);
    let context = CookContext { w, h, seed: 17, format, tile: true, inputs, input_formats: &[], params: &params, vars: &vars, resource: &|_| None };
    let render = |executor: &dyn BlurExecutor| {
        let (output, _, stats) = cook_with_material_inputs(&context, &[], false, format, &[], Some(executor), None).unwrap();
        let ComputedImage::Device(plane) = output else { panic!("expected GPU raster") };
        let image = plane.download().unwrap();
        assert_eq!((image.width(), image.height(), image.kind()), (context.w, context.h, Kind::Gray));

        (image, stats.unwrap())
    };

    let (actual, resident) = render(gpu);
    let (reference, host) = render(&HostPlanned(gpu));
    let (host_bytes, resident_bytes) = (host.readback_bytes, resident.readback_bytes);

    if !inputs.is_empty() {
        let (again, warm) = render(gpu);

        assert_eq!(again.data(), actual.data());
        assert!(warm.input_upload_bytes < resident.input_upload_bytes);
        assert!(warm.dispatches < resident.dispatches);
        assert!(warm.reused_input_bytes > resident.reused_input_bytes);

        gpu.set_preview_storage_limit(0);
        let (rebuilt, cold) = render(gpu);

        assert_eq!(rebuilt.data(), actual.data());
        assert_eq!(cold.input_upload_bytes, resident.input_upload_bytes);
    }

    let image_bytes = std::mem::size_of_val(reference.data()) as u64;
    assert!(reference.data().windows(2).any(|pair| pair[0] != pair[1]), "expected varying stamp contributions");
    let mut differences = actual.data().iter().zip(reference.data()).enumerate().filter(|(_, (a, b))| a.to_bits() != b.to_bits());
    if let Some((index, (a, b))) = differences.next() {
        let width = context.w as usize;
        panic!("{} mismatches, first at ({}, {}), resident={a:?}, host-planned={b:?}", 1 + differences.count(), index % width, index / width);
    }
    (host_bytes, resident_bytes, image_bytes)
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_partial_quadrants_preserve_leaf_and_parent_draw_order() {
    super::logs();
    let gpu = NativeFilters::new(true, None);
    for (gap, draw_parent) in [(2, false), (0, true)] {
        let mut pattern = overlapping_quadrants(7);
        pattern.nodes[6].children[gap] = None;
        pattern.nodes[7].parameters.insert("patterntype".into(), Value::Int(8));
        if draw_parent {
            pattern.nodes[6].parameters = pattern.nodes[7].parameters.clone();
        }
        let (host_bytes, resident_bytes, _) = compare_tiled(&gpu, pattern, OutputFormat::F32, [256, 256], &[], 0.25, (3, 1.0));
        assert!(resident_bytes < host_bytes / 100);
    }
}

#[path = "fx_map_resident_wave.test.rs"]
mod wave;

#[path = "fx_map_resident_sparse.test.rs"]
mod sparse;

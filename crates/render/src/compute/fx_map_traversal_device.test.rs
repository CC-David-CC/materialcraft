use crate::compute::NativeFilters;
use craft_texture::Image;
use materialcraft_core::{FunctionGraph, OutputFormat, PatternGraph, PatternNodeKind, Value};
use materialcraft_nodes::{
    CookContext,
    atomic::{BlurAxis, BlurExecution, BlurExecutor, ComputedImage, MaterialPlane},
    find,
    pattern::{GpuRaster, GpuTraversal, TRAVERSAL_WORDS, cook_with_material_inputs},
    resolve_params,
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

type Record = [u32; TRAVERSAL_WORDS];

struct Capture<'a> {
    gpu: &'a NativeFilters,
    traversal: OnceLock<Vec<Record>>,
    compare_quadrants: bool,
    short_iterations: bool,
}

impl BlurExecutor for Capture<'_> {
    fn execute(&self, image: &Image, passes: &[BlurAxis], destination: OutputFormat, cancel: Option<&AtomicBool>) -> Option<(Image, BlurExecution)> {
        self.gpu.execute(image, passes, destination, cancel)
    }

    fn require_fx_map_gpu(&self) -> bool {
        true
    }

    fn fx_map_traversal(&self, job: &GpuTraversal<'_>, cancel: Option<&AtomicBool>) -> Option<(Vec<Record>, BlurExecution)> {
        if self.short_iterations {
            job.previous_records.store(job.max_records, Ordering::Relaxed);
        }
        let (records, stats) = self.gpu.fx_map_traversal(job, cancel)?;
        if self.short_iterations {
            let (cached, compact) = self.gpu.fx_map_traversal(job, cancel)?;
            assert_eq!(cached, records);
            assert!(compact.readback_bytes < stats.readback_bytes);
            assert_eq!(compact.dispatches, stats.dispatches);
            job.previous_records.store(2, Ordering::Relaxed);
            let (grown, recovered) = self.gpu.fx_map_traversal(job, cancel)?;
            assert_eq!(grown, records, "traversal grew beyond the predicted readback");
            assert_eq!(recovered.dispatches, stats.dispatches);
            assert!(recovered.readback_bytes >= std::mem::size_of_val(records.as_slice()) as u64);
        } else {
            assert!(stats.dispatches > 1 && stats.readback_bytes > 0, "expected multiple GPU traversal dispatches");
        }
        if self.compare_quadrants {
            compare_quadrants(self.gpu, job, &records);
        }

        assert!(self.traversal.set(records.clone()).is_ok());
        Some((records, stats))
    }

    fn fx_map(&self, batch: &GpuRaster<'_>, format: OutputFormat, cancel: Option<&AtomicBool>) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        self.gpu.fx_map(batch, format, cancel)
    }
}

fn iterations(gpu: &NativeFilters, seed: u32, columns: i32, rows: i32, first_child: bool, short_iterations: bool) -> Vec<Record> {
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Iterate);
    let leaf = pattern.add(PatternNodeKind::Quadrant).unwrap();
    pattern.nodes[0].children[0] = first_child.then_some(leaf);
    pattern.nodes[0].children[1] = Some(leaf);
    let mut count = FunctionGraph::default();
    let x = count.add("get_integer1", &[], Some(Value::Text("columns".into())));
    let y = count.add("get_integer1", &[], Some(Value::Text("rows".into())));
    count.output = Some(count.add("mul", &[x, y], None));
    pattern.nodes[0].parameters = BTreeMap::from([("numberadded".into(), Value::Function(Box::new(count))), ("randomseed".into(), Value::Int(37))]);

    let mut rotation = FunctionGraph::default();
    let number = rotation.add("get_float1", &[], Some(Value::Text("$number".into())));
    let step = rotation.add_constant(Value::Float(1.0 / 32768.0));
    rotation.output = Some(rotation.add("mul", &[number, step], None));
    let mut opacity = FunctionGraph::default();
    let gain = opacity.add("get_float1", &[], Some(Value::Text("gain".into())));
    opacity.output = Some(opacity.add("rand", &[gain], None));
    pattern.nodes[1].parameters = BTreeMap::from([
        ("patterntype".into(), Value::Int(2)),
        ("patternrotation".into(), Value::Function(Box::new(rotation))),
        ("opacity".into(), Value::Function(Box::new(opacity))),
        ("randomseed".into(), Value::Int(13)),
    ]);

    let params = resolve_params(
        find("fx_map").unwrap(),
        &BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(pattern))), ("color_mode".into(), Value::Bool(false))]),
    );
    let vars = BTreeMap::from([("columns".into(), Value::Int(columns)), ("rows".into(), Value::Int(rows)), ("gain".into(), Value::Float(0.75))]);
    let format = OutputFormat::F32;
    let context = CookContext { w: 4, h: 4, seed, format, tile: false, inputs: &[], input_formats: &[], params: &params, vars: &vars, resource: &|_| None };
    let capture = Capture { gpu, traversal: OnceLock::new(), compare_quadrants: false, short_iterations };
    let (output, _, _) = cook_with_material_inputs(&context, &[], false, format, &[], Some(&capture), None).unwrap();
    assert!(matches!(output, ComputedImage::Device(_)));
    capture.traversal.into_inner().unwrap()
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn repeated_short_iterations_reuse_the_readback_size_and_recover_missing_draws() {
    super::logs();
    let gpu = NativeFilters::new(true, None);
    let records = iterations(&gpu, 41, 12, 9, false, true);
    assert_eq!(records.len() - 2, 12 * 9);
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn parallel_iterations_match_serial_draws_across_dispatches() {
    super::logs();
    let gpu = NativeFilters::new(true, None);
    // Cover a partial final workgroup and repeated dispatches with a changing seed
    for (seed, columns, rows) in [(17, 140, 120), (u32::MAX, 137, 65)] {
        let parallel = iterations(&gpu, seed, columns, rows, false, false);
        let serial = iterations(&gpu, seed, columns, rows, true, false);

        // The extra first child forces serial traversal without consuming an iteration seed
        let [header, root, draws @ ..] = parallel.as_slice() else { panic!("missing parallel root") };
        let [serial_header, serial_root, _, reference @ ..] = serial.as_slice() else { panic!("missing serial first child") };
        assert_eq!(&header[1..], &serial_header[1..]);
        assert_eq!(root, serial_root);
        assert_eq!(draws.len(), (columns * rows) as usize);
        assert_eq!(draws.len(), reference.len());
        for (index, (actual, expected)) in draws.iter().zip(reference).enumerate() {
            assert_eq!(actual, expected, "seed {seed}, iteration {index}");
        }
    }
}

fn compare_quadrants(gpu: &NativeFilters, job: &GpuTraversal<'_>, records: &[Record]) {
    const PARALLEL: &str = include_str!("../../../nodes/src/pattern/parallel_quadrants.wgsl");
    const SERIAL: &str = include_str!("../../../nodes/src/pattern/serial_traversal.wgsl");
    assert!(job.quadrant_groups > 0, "expected a regular tree to select parallel traversal");
    const STACK: &str = include_str!("../../../nodes/src/pattern/traversal_stack.wgsl");

    // The serial reference uses the same program and node table with its own continuation stack
    let count = job.max_records;
    let capacity = (job.state_bytes - 16) / 32;
    let serial = SERIAL.replace(", ROOT,", ", constants[TREE_ROW].x,");
    let entry = format!("const RECORDS = {count}u;\nconst STACK_SIZE = {capacity}u;\n{STACK}\n{serial}");
    let source = job.source.replacen(PARALLEL, &entry, 1);
    assert_ne!(source.as_str(), job.source.as_ref(), "failed to select the serial reference");
    let reference = GpuTraversal {
        source: source.into(),
        constants: job.constants.clone(),
        sampled_images: job.sampled_images.clone(),
        max_records: job.max_records,
        previous_records: job.previous_records.clone(),
        state_bytes: job.state_bytes,
        visit_limit: job.visit_limit,
        quadrant_groups: 0,
    };
    let (serial, _) = gpu.fx_map_traversal(&reference, None).expect("serial quadrant traversal");

    assert_eq!(records.len(), serial.len());
    assert_eq!(records[0], serial[0]);
    for (index, (actual, expected)) in records.iter().zip(&serial).enumerate().skip(1) {
        if expected[10] == 0 {
            // Routing visits only define depth, shape, pending siblings and node identity
            assert_eq!(actual[9..11], expected[9..11], "routing depth or shape at visit {index}");
            assert_eq!(actual[14..], expected[14..], "routing state at visit {index}");
        } else {
            assert_eq!(actual, expected, "quadrant draw at visit {index}");
        }
    }

    // The limit counts visits without the header. Reject a partial final block
    let visits = records.len() - 1;
    let limited = GpuTraversal { source: job.source.clone(), quadrant_groups: job.quadrant_groups, visit_limit: visits - 1, ..reference };
    assert!(gpu.fx_map_traversal(&limited, None).is_none(), "truncated tree accepted as complete");
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn parallel_quadrants_preserve_serial_depth_first_order_and_seed_across_dispatches() {
    const LEVELS: usize = 9;

    super::logs();
    let gpu = NativeFilters::new(true, None);
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    for parent in 0..LEVELS - 1 {
        let child = pattern.add(PatternNodeKind::Quadrant).unwrap();
        pattern.nodes[parent].children.fill(Some(child));
    }

    let mut opacity = FunctionGraph::default();
    let unit = opacity.add_constant(Value::Float(1.0));
    opacity.output = Some(opacity.add("rand", &[unit], None));
    let mut offset = FunctionGraph::default();
    let x = offset.add_constant(Value::Float(-0.037));
    let range = offset.add_constant(Value::Float(0.042));
    let y = offset.add("rand", &[range], None);
    offset.output = Some(offset.add("vector2", &[x, y], None));
    for (seed, sparse) in [(17, false), (u32::MAX, true)] {
        let branch = if sparse { Value::Function(Box::new(offset.clone())) } else { Value::Float2([-0.037, 0.021]) };
        for (depth, node) in pattern.nodes.iter_mut().enumerate() {
            let draw = !sparse || depth % 2 != 0 || depth == LEVELS - 1;
            node.parameters = BTreeMap::from([
                ("patterntype".into(), Value::Int(if draw { 2 } else { 0 })),
                ("randomseed".into(), Value::Int(7 + depth as i32)),
                ("opacity".into(), Value::Function(Box::new(opacity.clone()))),
                ("branchoffset".into(), branch.clone()),
                ("frameoffset".into(), Value::Float2([-0.11, -0.07])),
                ("patternsize".into(), Value::Float2([0.75, -0.5])),
            ]);
        }

        let params = resolve_params(
            find("fx_map").unwrap(),
            &BTreeMap::from([("pattern".into(), Value::PatternGraph(Box::new(pattern.clone()))), ("color_mode".into(), Value::Bool(false))]),
        );
        let vars = BTreeMap::new();
        let format = OutputFormat::F32;
        let context = CookContext { w: 4, h: 4, seed, format, tile: false, inputs: &[], input_formats: &[], params: &params, vars: &vars, resource: &|_| None };
        let capture = Capture { gpu: &gpu, traversal: OnceLock::new(), compare_quadrants: true, short_iterations: false };
        let (output, _, _) = cook_with_material_inputs(&context, &[], false, format, &[], Some(&capture), None).unwrap();

        assert!(matches!(output, ComputedImage::Device(_)));
        let records = capture.traversal.into_inner().unwrap();
        let visits = &records[1..];
        assert_eq!(visits.len(), (0..LEVELS).map(|depth| 4_usize.pow(depth as u32)).sum::<usize>());
        assert!(visits.iter().any(|draw| draw[10] != 0 && f32::from_bits(draw[0]) < 0.0));
        let mut leaves = visits.iter().filter(|draw| draw[9] as usize == LEVELS - 1);
        let first = leaves.next().unwrap();
        assert!(leaves.any(|leaf| leaf[8] != first[8]), "leaf seeds must affect the random opacity");
    }
}

use crate::{Cache, NodeOutput, Options, cook};
use craft_texture::{Image, Kind};
use materialcraft_core::{FunctionGraph, Graph, OutputFormat, Package, Value};
use materialcraft_nodes::atomic::BlurExecutor;
use std::sync::{Arc, Mutex, atomic::AtomicBool};

mod test_executor;
mod test_plane;
mod test_thumbnail;
mod test_value;
mod unreadable_plane;
use test_executor::TestExecutor;
use test_plane::TestPlane;

#[test]
fn automatic_preview_releases_shared_inputs_before_image_and_value_recovery() {
    let mut graph = Graph::new("Preview");
    graph.size = [7; 2];
    let source = graph.add_node("uniform", [0.0; 2]);
    graph.node_mut(source).unwrap().params.insert("color".into(), Value::Color([0.21, 0.43, 0.65, 1.0]));
    let transform = graph.add_node("transformation", [0.0; 2]);
    let value = graph.add_node("value_processor", [0.0; 2]);
    let pixel = graph.add_node("pixel_processor", [0.0; 2]);
    graph.connect(source, "output", transform, "input").unwrap();
    graph.connect(source, "output", value, "input0").unwrap();
    graph.connect(source, "output", pixel, "input0").unwrap();
    let mut sample = FunctionGraph::constant(Value::Float2([0.25, 0.6]));
    sample.output = Some(sample.add("samplecol", &[sample.output.unwrap()], Some(Value::Int2([0, 1]))));
    graph.node_mut(value).unwrap().params.insert("function".into(), Value::Function(Box::new(sample)));
    let mut sample = FunctionGraph::input("$pos", materialcraft_core::ValueType::Float2);
    sample.output = Some(sample.add("samplelum", &[sample.output.unwrap()], Some(Value::Int2([0, 3]))));
    graph.node_mut(pixel).unwrap().params.insert("function".into(), Value::Function(Box::new(sample)));
    let mut package = Package::new("Preview");
    package.graphs.push(graph);
    let oracle = cook(&package, 0, &Options::new(&|_| None), &Mutex::new(Cache::default()));
    let executor = Arc::new(TestExecutor { functions: true, retry_failed_downloads: true, pressure: AtomicBool::new(true), ..Default::default() });
    let cache = Arc::new(Mutex::new(Cache::default()));
    let plane = Mutex::new(None);
    let finished = |id, node: &crate::NodeResult| {
        if id == source
            && let NodeOutput::Device(image) = &node.outputs[0]
        {
            *plane.lock().unwrap() = Some(Arc::downgrade(&image.plane));
        }
    };
    let observer = crate::CookObserver { focus: None, previous_ms: Default::default(), finished: &finished };
    let mut options = Options::new(&|_| None);
    options.observer = Some(&observer);
    options.blur_executor = Some(executor.as_ref());
    options.keep_device_outputs = true;
    options.enable_editor_preview(&package, 0, Arc::new(|_| None), Some(executor.clone()), &cache, None, [transform, value, pixel].into());

    let result = cook(&package, 0, &options, &cache);

    assert!(result.nodes[&source].outputs[0].is_thumbnail());
    assert!(plane.lock().unwrap().as_ref().unwrap().upgrade().is_none());
    assert!(matches!(result.nodes[&value].outputs[0], NodeOutput::DeviceValue(_)));
    assert!(matches!(result.nodes[&transform].outputs[0], NodeOutput::Device(_)));
    assert!(matches!(result.nodes[&pixel].outputs[0], NodeOutput::Device(_)));
    assert_eq!(result.gpu_work.readback_bytes, 0);
    assert_eq!(result.image(transform, 0).unwrap(), oracle.image(transform, 0).unwrap());
    assert_eq!(result.value(value, 0).unwrap(), oracle.value(value, 0).unwrap());
    assert_eq!(result.image(pixel, 0).unwrap(), oracle.image(pixel, 0).unwrap());
}

#[test]
fn nested_uniform_retries_vector_functions_with_current_bindings() {
    let mut graph = Graph::new("Uniform");
    graph.size = [4; 2];
    let uniform = graph.add_node("uniform", [0.0; 2]);
    let node = graph.node_mut(uniform).unwrap();
    node.params.insert("color_mode".into(), Value::Bool(false));
    let mut function = FunctionGraph::input("rgba", materialcraft_core::ValueType::Float4);
    let zero = function.add_constant(Value::Float4([0.0; 4]));
    function.output = Some(function.add("max", &[function.output.unwrap(), zero], None));
    node.functions.insert("color".into(), function);
    let mut package = Package::new("Uniform");
    package.graphs.push(graph);
    let cache = Mutex::new(Cache::default());
    let executor = TestExecutor { retry_failed_downloads: true, ..Default::default() };
    let mut options = Options::new(&|_| None);
    options.depth = 1;
    options.blur_executor = Some(&executor);
    options.keep_device_outputs = true;

    for rgba in [[0.25, -0.5, 0.125, 1.0], [1.0, 0.5, 0.75, 0.25]] {
        options.overrides.insert("rgba".into(), Value::Float4(rgba));
        let result = cook(&package, 0, &options, &cache);
        let oracle = cook(&package, 0, &Options { blur_executor: None, ..options.clone() }, &Mutex::new(Cache::default()));

        assert!(matches!(result.nodes[&uniform].outputs[0], NodeOutput::Device(_)));
        assert!(!result.nodes[&uniform].parameters.contains_key("color"));
        assert_eq!(result.image(uniform, 0).unwrap(), oracle.image(uniform, 0).unwrap());
    }
}

#[test]
fn nested_blend_retries_opacity_on_failed_readback_and_invalidates_changed_inputs() {
    use materialcraft_core::ValueType;

    for (identifier, key) in [("amount", "amount"), ("%amount", "amount"), ("", "")] {
        let mut graph = Graph::new("Opacity");
        graph.size = [4; 2];
        let source = graph.add_node("uniform", [0.0; 2]);
        graph.node_mut(source).unwrap().params.insert("color".into(), Value::Color([1.0; 4]));
        let blend = graph.add_node("blend", [0.0; 2]);
        graph.connect(source, "output", blend, "foreground").unwrap();
        let mut function = FunctionGraph::input(identifier, ValueType::Float);
        if identifier.is_empty() {
            function.nodes[0].value = None;
        }

        let scale = function.add_constant(Value::Float(0.5));
        function.output = Some(function.add("mul", &[function.output.unwrap(), scale], None));
        graph.node_mut(blend).unwrap().functions.insert("opacity".into(), function);
        let mut package = Package::new("Opacity");
        package.graphs.push(graph);
        let cache = Mutex::new(Cache::default());
        let executor = TestExecutor { retry_failed_downloads: true, ..Default::default() };
        let mut options = Options::new(&|_| None);
        options.depth = 1;
        options.blur_executor = Some(&executor);
        options.keep_device_outputs = true;

        for amount in [0.25, 0.75] {
            options.overrides.insert(key.into(), Value::Float(amount));
            let result = cook(&package, 0, &options, &cache);
            let oracle = cook(&package, 0, &Options { blur_executor: None, ..options.clone() }, &Mutex::new(Cache::default()));

            assert!(matches!(result.nodes[&blend].outputs[0], NodeOutput::Device(_)));
            assert_eq!(result.image(blend, 0).unwrap(), oracle.image(blend, 0).unwrap());
        }
    }
}

#[test]
fn directional_warp_restores_both_properties_and_invalidates_each_independently() {
    use materialcraft_core::ValueType;

    let mut graph = Graph::new("Nested direction");
    graph.size = [7; 2];
    let input = graph.add_node("input_grayscale", [0.0; 2]);
    graph.node_mut(input).unwrap().params.insert("identifier".into(), Value::Text("source".into()));
    let warp = graph.add_node("directional_warp", [0.0; 2]);
    for port in ["input", "intensity_input"] {
        graph.connect(input, "output", warp, port).unwrap();
    }
    for name in ["angle", "intensity"] {
        let mut function = FunctionGraph::input(name, ValueType::Float);
        let half = function.add_constant(Value::Float(0.5));
        function.output = Some(function.add("mul", &[function.output.unwrap(), half], None));
        graph.node_mut(warp).unwrap().functions.insert(name.into(), function);
    }

    let mut package = Package::new("Direction");
    package.graphs.push(graph);
    let cache = Mutex::new(Cache::default());
    let executor = TestExecutor { retry_failed_downloads: true, ..Default::default() };
    let mut options = Options::new(&|_| None);
    options.depth = 1;
    options.blur_executor = Some(&executor);
    options.keep_device_outputs = true;
    options.inputs.insert("source".into(), Image::gray(128, 128, |x, y| ((x + 3 * y) % 17) as f32 / 16.0));
    let mut previous = None;
    for (angle, intensity) in [(0.0, 8.0), (0.5, 8.0), (0.5, -12.0)] {
        options.overrides.insert("angle".into(), Value::Float(angle));
        options.overrides.insert("intensity".into(), Value::Float(intensity));
        let result = cook(&package, 0, &options, &cache);
        let oracle = cook(&package, 0, &Options { blur_executor: None, ..options.clone() }, &Mutex::new(Cache::default()));
        assert!(matches!(result.nodes[&warp].outputs[0], NodeOutput::Device(_)));
        let image = result.image(warp, 0).unwrap();
        assert_eq!(image, oracle.image(warp, 0).unwrap());
        assert_ne!(previous.as_ref(), Some(image));
        previous = Some(image.clone());
    }
}

#[test]
fn nested_assignment_cannot_change_an_earlier_direction_on_retry() {
    use materialcraft_core::{GraphInstance, ValueType};
    use std::{borrow::Cow, collections::BTreeMap};

    let mut graph = Graph::new("Direction");
    let warp = graph.add_node("directional_warp", [0.0; 2]);
    let node = graph.node_mut(warp).unwrap();
    let mut angle = FunctionGraph::input("phase", ValueType::Float);
    angle.output = Some(angle.add("abs", &[angle.output.unwrap()], None));
    node.functions.insert("angle".into(), angle);

    let mut body = FunctionGraph::default();
    let value = body.add_constant(Value::Float(3.0));
    body.output = Some(body.add("set", &[value], Some(Value::Text("phase".into()))));
    let mut intensity = FunctionGraph::default();
    intensity.output = Some(intensity.add("instance", &[], None));
    let call = intensity.nodes.last_mut().unwrap();
    call.instance = Some(GraphInstance {
        graph: "Write".into(),
        package: String::new(),
        label: String::new(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        defaults: BTreeMap::new(),
    });
    call.source = Some(Ok(Arc::new(body)));
    node.functions.insert("intensity".into(), intensity);

    let before = Value::Float(0.25);
    let mut variables = Cow::Owned(BTreeMap::from([("phase".to_owned(), before.clone())]));
    let values = crate::parameter::resolve_parameters(
        &Package::new("Direction"),
        node,
        materialcraft_nodes::find("directional_warp"),
        &mut variables,
        Default::default(),
        &[],
        None,
        &["angle", "intensity"],
    )
    .unwrap();
    assert_ne!(variables["phase"], before);
    assert_eq!(values.values["angle"], before);
    assert_eq!(values.values["intensity"], variables["phase"]);
}

#[test]
fn nested_warp_retries_intensity_and_declines_programs_outside_cook_limits() {
    use materialcraft_core::ValueType;

    let mut graph = Graph::new("Warp intensity");
    graph.size = [8; 2];
    let source = graph.add_node("input_grayscale", [0.0; 2]);
    graph.node_mut(source).unwrap().params.insert("identifier".into(), Value::Text("source".into()));
    let warp = graph.add_node("warp", [0.0; 2]);
    graph.connect(source, "output", warp, "input").unwrap();
    graph.connect(source, "output", warp, "gradient").unwrap();
    let mut function = FunctionGraph::input("amount", ValueType::Float);
    let factor = function.add_constant(Value::Float(0.5));
    function.output = Some(function.add("mul", &[function.output.unwrap(), factor], None));
    graph.node_mut(warp).unwrap().functions.insert("intensity".into(), function);
    let mut package = Package::new("Warp intensity");
    package.graphs.push(graph);
    let cache = Mutex::new(Cache::default());
    let executor = TestExecutor { retry_failed_downloads: true, ..Default::default() };
    let mut options = Options::new(&|_| None);
    options.depth = 1;
    options.blur_executor = Some(&executor);
    options.keep_device_outputs = true;
    options.inputs.insert("source".into(), Image::gray(256, 256, |x, y| ((x + 3 * y) % 17) as f32 / 16.0));

    for (amount, deferred) in [(-0.75, true), (1.25, true), (1200.0, false)] {
        options.overrides.insert("amount".into(), Value::Float(amount));
        let result = cook(&package, 0, &options, &cache);
        let oracle = cook(&package, 0, &Options { blur_executor: None, ..options.clone() }, &Mutex::new(Cache::default()));

        assert_eq!(matches!(result.nodes[&warp].outputs[0], NodeOutput::Device(_)), deferred);
        assert_eq!(result.image(warp, 0).unwrap(), oracle.image(warp, 0).unwrap());
    }
}

#[test]
fn refused_scalar_keeps_blend_and_small_warp_on_device_with_host_settings() {
    use materialcraft_core::ValueType;

    let mut graph = Graph::new("Filter fallback");
    graph.size = [7; 2];
    let source = graph.add_node("input_grayscale", [0.0; 2]);
    graph.node_mut(source).unwrap().params.insert("identifier".into(), Value::Text("source".into()));
    let warp = graph.add_node("warp", [0.0; 2]);
    graph.connect(source, "output", warp, "input").unwrap();
    graph.connect(source, "output", warp, "gradient").unwrap();
    let blend = graph.add_node("blend", [0.0; 2]);
    graph.connect(warp, "output", blend, "foreground").unwrap();
    let mut function = FunctionGraph::input("amount", ValueType::Float);
    let factor = function.add_constant(Value::Float(0.5));
    function.output = Some(function.add("mul", &[function.output.unwrap(), factor], None));
    graph.node_mut(warp).unwrap().functions.insert("intensity".into(), function.clone());
    graph.node_mut(blend).unwrap().functions.insert("opacity".into(), function);
    let mut package = Package::new("Filter fallback");
    package.graphs.push(graph);
    let executor = TestExecutor { static_filters_only: true, retry_failed_downloads: true, ..Default::default() };
    let mut options = Options::new(&|_| None);
    options.depth = 1;
    options.blur_executor = Some(&executor);
    options.keep_device_outputs = true;
    options.inputs.insert("source".into(), Image::gray(128, 128, |x, y| ((x + 3 * y) % 17) as f32 / 16.0));
    options.overrides.insert("amount".into(), Value::Float(0.75));

    let result = cook(&package, 0, &options, &Mutex::new(Cache::default()));
    let oracle = cook(&package, 0, &Options { blur_executor: None, ..options }, &Mutex::new(Cache::default()));

    for node in [warp, blend] {
        assert!(matches!(result.nodes[&node].outputs[0], NodeOutput::Device(_)));
        assert_eq!(result.image(node, 0).unwrap(), oracle.image(node, 0).unwrap());
    }
}

#[test]
fn editor_replays_caller_images_and_invalidates_changed_arguments() {
    let mut graph = Graph::new("Preview");
    graph.size = [7; 2];
    let input = graph.add_node("input_color", [0.0; 2]);
    graph.node_mut(input).unwrap().params.insert("identifier".into(), Value::Text("source".into()));
    let transform = graph.add_node("transformation", [0.0; 2]);
    graph.connect(input, "output", transform, "input").unwrap();
    let ink = graph.add_node("uniform", [0.0; 2]);
    graph.node_mut(ink).unwrap().functions.insert("color".into(), FunctionGraph::input("ink", materialcraft_core::ValueType::Float4));
    let mut package = Package::new("Preview");
    package.graphs.push(graph);
    let executor = Arc::new(TestExecutor::default());
    let cache = Arc::new(Mutex::new(Cache::default()));
    let preview = |image: &Image, level, previous| {
        let mut options = Options::new(&|_| None);
        options.blur_executor = Some(executor.as_ref());
        options.keep_device_outputs = true;
        options.inputs.insert("source".into(), image.clone());
        options.overrides.insert("ink".into(), Value::Float4([level; 4]));
        options.enable_editor_preview(&package, 0, Arc::new(|_| None), Some(executor.clone()), &cache, previous, [ink].into());
        cook(&package, 0, &options, &cache)
    };
    let a = Image::filled(128, 128, Kind::Color, [0.25; 4]);
    let b = Image::filled(128, 128, Kind::Color, [0.75; 4]);
    let first = preview(&a, 0.25, None);
    assert!(first.nodes[&transform].outputs[0].is_thumbnail());
    let held = first.nodes[&transform].outputs.clone();
    let old = first.image(ink, 0).unwrap().clone();
    let second = preview(&a, 0.75, Some(first));
    assert_ne!(second.image(ink, 0), Some(&old));
    let third = preview(&b, 0.75, Some(second));
    assert!(held[0].as_image().unwrap().mean()[0] < third.image(transform, 0).unwrap().mean()[0]);
}

#[test]
fn small_intermediates_do_not_escape_a_zero_preview_budget() {
    let mut graph = Graph::new("Preview");
    graph.size = [5; 2];
    let source = graph.add_node("uniform", [0.0; 2]);
    let consumer = graph.add_node("transformation", [0.0; 2]);
    graph.connect(source, "output", consumer, "input").unwrap();
    let mut package = Package::new("Preview");
    package.graphs.push(graph);
    let executor = Arc::new(TestExecutor { pressure: AtomicBool::new(true), ..Default::default() });
    let cache = Arc::new(Mutex::new(Cache::default()));
    let mut options = Options::new(&|_| None);
    options.blur_executor = Some(executor.as_ref());
    options.keep_device_outputs = true;
    options.enable_editor_preview(&package, 0, Arc::new(|_| None), Some(executor.clone()), &cache, None, [consumer].into());

    let result = cook(&package, 0, &options, &cache);

    assert!(result.preview_cache.is_empty());
    assert!(result.nodes[&source].outputs[0].is_thumbnail());
    assert!(!result.nodes[&consumer].outputs[0].is_thumbnail());
    assert_eq!(result.image(source, 0), result.image(consumer, 0));
}

#[test]
fn failed_compaction_stays_charged_and_other_images_can_still_retire() {
    let mut graph = Graph::new("Preview");
    graph.size = [7; 2];
    let source = graph.add_node("uniform", [0.0; 2]);
    let other = graph.add_node("transformation", [0.0; 2]);
    graph.connect(source, "output", other, "input").unwrap();

    // Two consumers make both images candidates when the initial budget permits
    for from in [source, other, other] {
        let target = graph.add_node("transformation", [0.0; 2]);
        graph.connect(from, "output", target, "input").unwrap();
    }
    let mut package = Package::new("Preview");
    package.graphs.push(graph);
    for initially_full in [false, true] {
        let executor = Arc::new(TestExecutor { block_uniform_compaction: true, pressure: AtomicBool::new(initially_full), ..Default::default() });
        let cache = Arc::new(Mutex::new(Cache::default()));
        let mut options = Options::new(&|_| None);
        options.blur_executor = Some(executor.as_ref());
        options.keep_device_outputs = true;
        options.enable_editor_preview(&package, 0, Arc::new(|_| None), Some(executor.clone()), &cache, None, Default::default());
        let mut result = cook(&package, 0, &options, &cache);
        assert_eq!(result.nodes[&other].outputs[0].is_thumbnail(), initially_full);
        executor.pressure.store(true, std::sync::atomic::Ordering::Relaxed);
        result.trim_preview_cache();
        let NodeOutput::Device(image) = &result.nodes[&source].outputs[0] else { panic!("missing device image") };
        assert_eq!(result.preview_cache.bytes(), image.plane.bytes());
        assert!(result.preview_cache.bytes() > result.preview_cache.budget());
        assert!(result.nodes[&other].outputs[0].is_thumbnail());
    }
}

#[test]
fn first_edit_of_a_shared_output_reuses_its_input_until_memory_pressure() {
    let mut graph = Graph::new("Preview");
    graph.size = [8; 2];
    let source = graph.add_node("uniform", [0.0; 2]);
    let input = graph.add_node("transformation", [0.0; 2]);
    let filter = graph.add_node("transformation", [0.0; 2]);
    let branch = graph.add_node("dot", [0.0; 2]);
    let consumer = graph.add_node("transformation", [0.0; 2]);
    let first = graph.add_node("output", [0.0; 2]);
    let second = graph.add_node("output", [0.0; 2]);
    for (from, to) in [(source, input), (input, filter), (filter, branch), (branch, first), (branch, consumer), (consumer, second)] {
        graph.connect(from, "output", to, "input").unwrap();
    }

    let mut package = Package::new("Preview");
    package.graphs.push(graph);
    let executor = Arc::new(TestExecutor::default());
    let cache = Arc::new(Mutex::new(Cache::default()));
    let preview = |package: &Package, previous| {
        let mut options = Options::new(&|_| None);
        options.blur_executor = Some(executor.as_ref());
        options.keep_device_outputs = true;
        options.enable_editor_preview(package, 0, Arc::new(|_| None), Some(executor.clone()), &cache, previous, Default::default());
        cook(package, 0, &options, &cache)
    };

    let initial = preview(&package, None);
    assert!(initial.nodes[&source].outputs[0].is_thumbnail());
    assert!(!initial.nodes[&input].outputs[0].is_thumbnail());
    assert!(initial.preview_cache.bytes() <= initial.preview_cache.budget());

    package.graphs[0].node_mut(filter).unwrap().params.insert("filtering".into(), Value::Enum(1));
    let mut edited = preview(&package, Some(initial));

    assert!(edited.nodes[&input].cached);
    assert!(!edited.nodes[&filter].cached);
    assert!(!edited.nodes[&consumer].cached);
    assert_eq!(edited.gpu_work.readback_bytes, 0);

    executor.pressure.store(true, std::sync::atomic::Ordering::Relaxed);
    edited.trim_preview_cache();

    assert!(edited.nodes[&input].outputs[0].is_thumbnail());
    assert!(!edited.nodes[&first].outputs[0].is_thumbnail());
    assert!(!edited.nodes[&second].outputs[0].is_thumbnail());
}

#[test]
fn speculative_inputs_yield_to_shared_and_edited_inputs_under_a_tight_budget() {
    let mut graph = Graph::new("Preview");
    graph.size = [8; 2];
    let shared = graph.add_node("uniform", [0.0; 2]);
    graph.node_mut(shared).unwrap().params.insert("color_mode".into(), Value::Bool(false));
    let speculative = graph.add_node("transformation", [0.0; 2]);
    let filter = graph.add_node("normal", [0.0; 2]);
    let edited = graph.add_node("normal", [0.0; 2]);
    let first = graph.add_node("output", [0.0; 2]);
    let second = graph.add_node("output", [0.0; 2]);
    for (from, to) in [(shared, speculative), (shared, edited), (speculative, filter), (filter, first), (filter, second)] {
        graph.connect(from, "output", to, "input").unwrap();
    }

    // Leave room for one 256 KiB plane in the optional cache
    const GIB: u64 = 1 << 30;
    const MIB: u64 = 1 << 20;
    let executor = Arc::new(TestExecutor { memory: Some((3 * GIB + 2 * MIB, 3 * GIB)), ..Default::default() });
    let cache = Arc::new(Mutex::new(Cache::default()));
    let mut package = Package::new("Preview");
    package.graphs.push(graph);
    let mut previous = None;
    for intensity in [1.0, 0.75, 0.5] {
        package.graphs[0].node_mut(edited).unwrap().params.insert("intensity".into(), Value::Float(intensity));
        let mut options = Options::new(&|_| None);
        options.blur_executor = Some(executor.as_ref());
        options.keep_device_outputs = true;
        let editing = previous.is_some();
        options.enable_editor_preview(&package, 0, Arc::new(|_| None), Some(executor.clone()), &cache, previous.take(), Default::default());

        let result = cook(&package, 0, &options, &cache);

        assert!(result.nodes.values().all(|node| node.error.is_none()));
        assert!(!result.nodes[&shared].outputs[0].is_thumbnail());
        assert!(result.nodes[&speculative].outputs[0].is_thumbnail());
        assert!(result.preview_cache.bytes() <= result.preview_cache.budget());
        assert!(result.preview_cache.bytes() * 2 > result.preview_cache.budget());
        if editing {
            assert!(result.nodes[&shared].cached);
            assert!(!result.nodes[&edited].cached);
        }

        previous = Some(result);
    }
}

#[test]
fn missing_memory_samples_preserve_reused_planes_without_funding_replacements() {
    use std::sync::atomic::Ordering;

    let mut graph = Graph::new("Preview");
    graph.size = [8; 2];
    let input = graph.add_node("uniform", [0.0; 2]);
    let filter = graph.add_node("transformation", [0.0; 2]);
    let other = graph.add_node("transformation", [0.0; 2]);
    // The pinned branch must not alias the optional filter through cook reuse
    graph.node_mut(other).unwrap().params.insert("offset".into(), Value::Float2([0.25, 0.0]));
    let left = graph.add_node("transformation", [0.0; 2]);
    let right = graph.add_node("transformation", [0.0; 2]);
    for (from, to) in [(input, filter), (input, other), (filter, left), (filter, right)] {
        graph.connect(from, "output", to, "input").unwrap();
    }

    let mut package = Package::new("Preview");
    package.graphs.push(graph);
    let executor = Arc::new(TestExecutor { reserved: Some(1 << 30), ..Default::default() });
    let cache = Arc::new(Mutex::new(Cache::default()));
    let preview = |package: &Package, previous| {
        let mut options = Options::new(&|_| None);
        options.blur_executor = Some(executor.as_ref());
        options.keep_device_outputs = true;
        options.enable_editor_preview(package, 0, Arc::new(|_| None), Some(executor.clone()), &cache, previous, [left, right, other].into());
        cook(package, 0, &options, &cache)
    };

    let mut result = preview(&package, None);
    assert!(!result.nodes[&input].outputs[0].is_thumbnail());
    assert!(!result.nodes[&filter].outputs[0].is_thumbnail());
    let original = result.preview_cache.bytes();
    executor.unavailable.store(true, Ordering::Relaxed);
    for mode in [1, 0] {
        package.graphs[0].node_mut(filter).unwrap().params.insert("filtering".into(), Value::Enum(mode));
        result = preview(&package, Some(result));
        assert!(result.nodes[&input].cached);
        assert_eq!(result.preview_cache.admission(), 0, "a missing reading cannot fund replacements after a measured cook");
        assert!(!result.nodes[&input].outputs[0].is_thumbnail());
        assert!(result.nodes[&filter].outputs[0].is_thumbnail());
        assert!(!result.nodes[&right].outputs[0].is_thumbnail());
        assert!(result.preview_cache.bytes() < original);
        assert!(result.preview_cache.bytes() <= result.preview_cache.budget());
    }

    executor.unavailable.store(false, Ordering::Relaxed);
    executor.pressure.store(true, Ordering::Relaxed);
    result = preview(&package, Some(result));
    assert!(result.preview_cache.is_empty());
    assert!(result.nodes[&input].outputs[0].is_thumbnail());
    assert!(!result.nodes[&right].outputs[0].is_thumbnail());
}

#[test]
fn a_large_reference_finishes_a_multi_input_blend_before_holding_a_longer_single_input_branch() {
    let mut graph = Graph::new("Nested");
    graph.size = [13; 2];
    let source = graph.add_node("uniform", [0.0; 2]);
    let foreground = graph.add_node("transformation", [0.0; 2]);
    let background = graph.add_node("uniform", [0.0; 2]);
    let mask = graph.add_node("uniform", [0.0; 2]);
    let wide = graph.add_node("blend", [0.0; 2]);
    graph.connect(source, "output", foreground, "input").unwrap();
    graph.connect(foreground, "output", wide, "foreground").unwrap();
    graph.connect(background, "output", wide, "background").unwrap();
    graph.connect(mask, "output", wide, "mask").unwrap();

    let start = graph.add_node("uniform", [0.0; 2]);
    let mut previous = start;
    for _ in 0..3 {
        let next = graph.add_node("transformation", [0.0; 2]);
        graph.connect(previous, "output", next, "input").unwrap();
        previous = next;
    }
    let join = graph.add_node("blend", [0.0; 2]);
    graph.connect(previous, "output", join, "foreground").unwrap();
    graph.connect(wide, "output", join, "background").unwrap();

    // Exercise the oversized parent schedule with small individual buffers
    for node in &mut graph.nodes {
        node.base.size_mode = materialcraft_core::SizeMode::Absolute;
        node.base.size = [4; 2];
    }
    let mut package = Package::new("Material");
    package.graphs.push(graph);
    let executor = TestExecutor::default();
    let order = Mutex::new(Vec::new());
    let finished = |id, _: &crate::NodeResult| order.lock().unwrap().push(id);
    let mut options = Options::new(&|_| None);
    options.depth = 1;
    options.only = Some(vec![join]);
    options.blur_executor = Some(&executor);
    let observer = crate::CookObserver { focus: None, previous_ms: Default::default(), finished: &finished };
    options.observer = Some(&observer);

    let cooked = cook(&package, 0, &options, &Mutex::new(Cache::new(0)));

    assert!(cooked.nodes[&join].error.is_none());
    let order = order.into_inner().unwrap();
    let position = |id| order.iter().position(|&entry| entry == id).unwrap();
    assert!(position(wide) < position(start));
}

#[test]
fn a_distant_input_survives_a_checkpoint_and_a_refused_restore() {
    let mut graph = Graph::new("Preview");
    graph.size = [13; 2];
    let source = graph.add_node("uniform", [0.0; 2]);
    let first = graph.add_node("transformation", [0.0; 2]);
    let second = graph.add_node("transformation", [0.0; 2]);
    let blend = graph.add_node("blend", [0.0; 2]);
    graph.node_mut(source).unwrap().params.insert("color".into(), Value::Color([0.8, 0.4, 0.2, 1.0]));
    for node in &mut graph.nodes {
        node.base.size_mode = materialcraft_core::SizeMode::Absolute;
        node.base.size = if node.id == source { [11; 2] } else { [5; 2] };
    }
    graph.connect(source, "output", first, "input").unwrap();
    graph.connect(first, "output", second, "input").unwrap();
    graph.connect(second, "output", blend, "background").unwrap();
    graph.connect(source, "output", blend, "foreground").unwrap();
    let mut package = Package::new("Preview");
    package.graphs.push(graph);

    let run = |pressure| {
        let cache = Arc::new(Mutex::new(Cache::new(0)));
        let executor = Arc::new(TestExecutor { pressure: AtomicBool::new(pressure), ..Default::default() });
        let mut options = Options::new(&|_| None);
        options.blur_executor = Some(executor.as_ref());
        options.keep_device_outputs = true;
        options.enable_editor_preview(&package, 0, Arc::new(|_| None), Some(executor.clone()), &cache, None, [blend].into());
        let result = cook(&package, 0, &options, &cache);
        assert!(result.nodes.values().all(|node| node.error.is_none()));
        assert!(result.nodes[&source].outputs[0].is_thumbnail());
        (result.gpu_work.input_upload_bytes, result.image(blend, 0).unwrap().clone())
    };
    let (uploaded, restored) = run(false);
    let (declined, fallback) = run(true);

    assert!(uploaded > declined);
    assert_eq!(restored, fallback);
    assert!(restored.data().iter().any(|&value| value > 0.0));
}

#[test]
fn memory_pressure_evicts_shared_images_and_keeps_the_selected_output() {
    let mut graph = Graph::new("Preview");
    graph.size = [8; 2];
    let source = graph.add_node("uniform", [0.0; 2]);
    let first = graph.add_node("transformation", [0.0; 2]);
    let second = graph.add_node("transformation", [0.0; 2]);
    for target in [first, second] {
        graph.connect(source, "output", target, "input").unwrap();
    }
    let mut package = Package::new("Preview");
    package.graphs.push(graph);
    let executor = Arc::new(TestExecutor::default());
    let cache = Arc::new(Mutex::new(Cache::default()));
    let mut options = Options::new(&|_| None);
    options.blur_executor = Some(executor.as_ref());
    options.keep_device_outputs = true;
    options.enable_editor_preview(&package, 0, Arc::new(|_| None), Some(executor.clone()), &cache, None, [first].into());
    let mut result = cook(&package, 0, &options, &cache);
    assert!(result.preview_cache.bytes() > 0);
    assert!(!result.nodes[&source].outputs[0].is_thumbnail());
    executor.pressure.store(true, std::sync::atomic::Ordering::Relaxed);
    result.trim_preview_cache();
    assert!(result.preview_cache.is_empty());
    assert!(result.nodes[&source].outputs[0].is_thumbnail());
    assert!(!result.nodes[&first].outputs[0].is_thumbnail());
    assert_eq!(result.image(first, 0).unwrap(), result.image(source, 0).unwrap());
}

#[test]
fn editor_reuses_compact_intermediates_and_restores_full_pixels_on_selection() {
    let mut graph = Graph::new("Preview");
    graph.size = [8; 2];
    let source = graph.add_node("uniform", [0.0; 2]);
    graph.node_mut(source).unwrap().params.insert("color".into(), Value::Color([0.123, 0.456, 0.789, 1.0]));
    let first = graph.add_node("transformation", [0.0; 2]);
    let second = graph.add_node("transformation", [0.0; 2]);
    let output = graph.add_node("output", [0.0; 2]);
    let other = graph.add_node("uniform", [0.0; 2]);
    for (from, to) in [(source, first), (first, second), (second, output)] {
        graph.connect(from, "output", to, "input").unwrap();
    }
    let mut package = Package::new("Preview");
    package.graphs.push(graph);
    let executor: Arc<dyn BlurExecutor> = Arc::new(TestExecutor::default());
    let cache = Arc::new(Mutex::new(Cache::default()));
    let preview = |package: &Package, previous, pinned| {
        let mut options = Options::new(&|_| None);
        options.blur_executor = Some(executor.as_ref());
        options.keep_device_outputs = true;
        options.enable_editor_preview(package, 0, Arc::new(|_| None), Some(executor.clone()), &cache, previous, pinned);
        cook(package, 0, &options, &cache)
    };

    let initial = preview(&package, None, [source].into());
    assert!(initial.nodes[&first].outputs[0].is_thumbnail());
    assert!(!initial.nodes[&source].outputs[0].is_thumbnail());
    assert!(matches!(initial.nodes[&source].outputs[0], NodeOutput::Device(_)));
    assert!(initial.nodes[&first].outputs[0].ready_image().is_none());
    let expected = initial.image(output, 0).unwrap().clone();

    package.graphs[0].node_mut(other).unwrap().params.insert("color".into(), Value::Color([0.25; 4]));
    let edited = preview(&package, Some(initial), [source].into());
    assert!(edited.nodes[&first].outputs[0].is_thumbnail());
    assert!(edited.nodes[&first].cached);
    assert!(!edited.gpu_work.operations.contains_key("transformation"));
    let compact = edited.nodes[&first].outputs.clone();

    let selected = preview(&package, Some(edited), [first].into());
    assert!(!selected.nodes[&first].outputs[0].is_thumbnail());
    assert!(matches!(selected.nodes[&first].outputs[0], NodeOutput::Device(_)));
    assert_eq!(selected.image(first, 0), Some(&expected));
    assert_eq!(selected.image(output, 0), Some(&expected));

    // A held preview must replay its own snapshot even after its source changes
    package.graphs[0].node_mut(source).unwrap().params.insert("color".into(), Value::Color([0.75; 4]));
    let changed = preview(&package, Some(selected), [first].into());
    assert_ne!(changed.image(output, 0).unwrap(), &expected);
    assert_eq!(compact[0].as_image(), Some(&expected));
}

#[test]
fn unwired_image_bridges_stay_resident_and_keep_their_declared_defaults() {
    let mut graph = Graph::new("Defaults");
    graph.size = [4; 2];
    let color = graph.add_node("input_color", [0.0; 2]);
    let gray = graph.add_node("input_grayscale", [0.0; 2]);
    let dot = graph.add_node("dot", [0.0; 2]);
    let output = graph.add_node("output", [0.0; 2]);
    for (node, id) in [(color, "paint"), (gray, "height")] {
        let params = &mut graph.node_mut(node).unwrap().params;
        params.insert("identifier".into(), Value::Text(id.into()));
        params.insert("default".into(), Value::Color([0.3, 0.6, 0.9, 0.75]));
    }
    let mut package = Package::new("Defaults");
    package.graphs.push(graph);
    let mut options = Options::new(&|_| None);
    let oracle = cook(&package, 0, &options, &Mutex::new(Cache::default()));
    let executor = TestExecutor::default();
    options.blur_executor = Some(&executor);
    options.keep_device_outputs = true;
    let device = cook(&package, 0, &options, &Mutex::new(Cache::default()));
    for id in [color, gray, dot, output] {
        let NodeOutput::Device(plane) = &device.nodes[&id].outputs[0] else { panic!("host allocation for {id:?}") };
        assert!(plane.ready_host().is_none());
        assert_eq!(device.image(id, 0), oracle.image(id, 0));
    }
}

#[test]
fn preview_work_distinguishes_a_nested_host_filter_from_device_aliases() {
    let (parent, _) = super::instancing("Material", "Nested");
    let mut child = Graph::new("Nested");
    child.size = parent.size;
    let field = child.add_node("uniform", [0.0; 2]);
    let dot = child.add_node("dot", [0.0; 2]);
    let levels = child.add_node("levels", [0.0; 2]);
    let output = child.add_node("output", [0.0; 2]);
    child.connect(field, "output", dot, "input").unwrap();
    child.connect(dot, "output", levels, "input").unwrap();
    child.connect(levels, "output", output, "input").unwrap();
    let mut package = Package::new("Material");
    package.graphs.extend([parent, child]);

    // The test device accepts Uniform and passes the reroute through, but rejects Levels
    let executor = TestExecutor::default();
    let mut options = Options::new(&|_| None);
    options.blur_executor = Some(&executor);
    options.keep_device_outputs = true;
    let result = cook(&package, 0, &options, &Mutex::new(Cache::default()));
    assert_eq!(result.gpu_work.operations.get("uniform"), Some(&1));
    assert_eq!(result.gpu_work.host_images.get("levels"), Some(&1));
    assert!(!result.gpu_work.host_images.contains_key("dot"));
    assert!(!result.gpu_work.host_images.contains_key("graph_instance"));
}

#[test]
fn desktop_material_output_keeps_the_device_plane_when_headless_uses_the_same_cache() {
    let mut graph = Graph::new("Material");
    graph.size = [4; 2];
    let source = graph.add_node("uniform", [0.0; 2]);
    let output = graph.add_node("output", [0.0; 2]);
    graph.connect(source, "output", output, "input").unwrap();
    let mut package = Package::new("Material");
    package.graphs.push(graph);
    let mut options = Options::new(&|_| None);
    let executor = TestExecutor::default();
    options.blur_executor = Some(&executor);
    let cache = Mutex::new(Cache::default());

    options.keep_device_outputs = true;
    let preview = cook(&package, 0, &options, &cache);
    let NodeOutput::Device(plane) = &preview.nodes[&output].outputs[0] else { panic!("viewport output was read back") };
    assert!(plane.ready_host().is_none());
    assert_eq!(preview.gpu_work.readback_bytes, 0);

    options.keep_device_outputs = false;
    let headless = cook(&package, 0, &options, &cache);
    assert!(headless.nodes[&source].cached);
    assert!(matches!(headless.nodes[&output].outputs[0], NodeOutput::Image(_)));
    assert_eq!(headless.image(output, 0), plane.ready_host());

    options.keep_device_outputs = true;
    let preview = cook(&package, 0, &options, &cache);
    assert!(matches!(&preview.nodes[&output].outputs[0], NodeOutput::Device(reused) if Arc::ptr_eq(plane, reused)));
}

#[test]
fn undo_reuses_a_downloaded_source_after_the_device_plane_is_released() {
    let mut graph = Graph::new("Preview");
    graph.size = [6; 2];
    let source = graph.add_node("uniform", [0.0; 2]);
    let output = graph.add_node("output", [0.0; 2]);
    graph.connect(source, "output", output, "input").unwrap();
    let mut package = Package::new("Preview");
    package.graphs.push(graph);
    let executor = TestExecutor::default();
    let mut options = Options::new(&|_| None);
    options.blur_executor = Some(&executor);
    let cache = Mutex::new(Cache::default());

    let first = cook(&package, 0, &options, &cache);
    let NodeOutput::Device(source_image) = &first.nodes[&source].outputs[0] else { panic!("expected a device producer") };
    let plane = Arc::downgrade(&source_image.plane);
    let expected = first.image(output, 0).unwrap().clone();
    let warm = cook(&package, 0, &options, &cache);

    assert!(matches!(&warm.nodes[&source].outputs[0], NodeOutput::Device(image) if Arc::ptr_eq(image, source_image)));

    drop((warm, first));

    assert!(plane.upgrade().is_none());

    let restored = cook(&package, 0, &options, &cache);

    assert!(restored.nodes[&source].cached);
    assert_eq!(restored.image(source, 0), Some(&expected));

    cache.lock().unwrap().set_limit(0);

    assert!(!cook(&package, 0, &options, &cache).nodes[&source].cached);
}

#[test]
fn compact_instance_replays_with_and_without_editor_sampling() {
    let mut parent = Graph::new("Material");
    parent.size = [7; 2];
    let instance = parent.add_node("graph_instance", [0.0; 2]);
    parent.node_mut(instance).unwrap().params.insert("graph".into(), Value::Text("Nested".into()));
    let mut child = Graph::new("Nested");
    child.size = parent.size;
    let uniform = child.add_node("uniform", [0.0; 2]);
    let output = child.add_node("output", [0.0; 2]);
    child.connect(uniform, "output", output, "input").unwrap();
    let mut package = Package::new("Material");
    package.graphs.extend([parent, child]);

    let executor = Arc::new(TestExecutor { pressure: AtomicBool::new(true), ..Default::default() });
    let cache = Arc::new(Mutex::new(Cache::default()));
    let sampling = crate::PreviewSampling::default();
    let mut previous = None;
    for history in [None, Some(&sampling), None] {
        let mut options = Options::new(&|_| None);
        options.blur_executor = Some(executor.as_ref());
        options.keep_device_outputs = true;
        options.previous_sampling = history;
        let reference = cook(&package, 0, &options, &Mutex::new(Cache::new(0)));
        let expected = reference.image(instance, 0).unwrap();

        // PreviewCook::run sets the effective mode on a clone after editor setup
        options.previous_sampling = None;
        options.enable_editor_preview(&package, 0, Arc::new(|_| None), Some(executor.clone()), &cache, previous, Default::default());
        let mut effective = options.clone();
        effective.previous_sampling = history;
        let cooked = cook(&package, 0, &effective, &cache);
        assert!(cooked.nodes[&instance].outputs[0].is_thumbnail());
        assert_eq!(cooked.nodes[&instance].key, reference.nodes[&instance].key);
        assert_eq!(cooked.image(instance, 0).unwrap(), expected);
        previous = Some(cooked);
    }
}

#[test]
fn graph_instances_preserve_a_matching_device_input_and_its_cache_key() {
    let (mut parent, instance) = super::instancing("Material", "Nested");
    let source = parent.add_node("uniform", [0.0; 2]);
    parent.node_mut(source).unwrap().params.insert("color_mode".into(), Value::Bool(false));
    parent.connect(source, "output", instance, "field").unwrap();
    let mut child = Graph::new("Nested");
    child.size = parent.size;
    let input = child.add_node("input_grayscale", [0.0; 2]);
    child.node_mut(input).unwrap().params.insert("identifier".into(), Value::Text("field".into()));
    let output = child.add_node("output", [0.0; 2]);

    // The instance also runs the scalar Switch probe before its image traversal
    let switch = child.add_node("blend", [0.0; 2]);
    child.node_mut(switch).unwrap().params.insert("mode".into(), Value::Enum(materialcraft_nodes::ops::SWITCH_BLEND_MODE as u32));
    child.connect(input, "output", output, "input").unwrap();
    let mut package = Package::new("Material");
    package.graphs.extend([parent, child]);

    let mut options = Options::new(&|_| None);
    let executor = TestExecutor::default();
    options.blur_executor = Some(&executor);
    options.keep_device_outputs = true;
    let cache = Mutex::new(Cache::default());
    let mut previous = None;

    for value in [0.23, 0.75] {
        package.graphs[0].node_mut(source).unwrap().params.insert("color".into(), Value::Color([value; 4]));
        let result = cook(&package, 0, &options, &cache);
        assert!(result.nodes[&instance].error.is_none(), "{:?}", result.nodes[&instance].error);
        let NodeOutput::Device(producer) = &result.nodes[&source].outputs[0] else { panic!("source was not on the device") };
        let NodeOutput::Device(consumer) = &result.nodes[&instance].outputs[0] else { panic!("instance materialized a compatible device image") };
        assert!(Arc::ptr_eq(producer, consumer));
        assert!(producer.ready_host().is_none());
        assert_eq!(result.gpu_work.readback_bytes, 0);
        if let Some(previous) = previous {
            assert_ne!(previous, result.nodes[&instance].key);
        }
        previous = Some(result.nodes[&instance].key);
    }
}

#[test]
fn value_processor_reads_only_texels_reached_by_its_function() {
    let mut graph = Graph::new("Material");
    graph.size = [7; 2];
    let source = graph.add_node("uniform", [0.0; 2]);
    let processor = graph.add_node("value_processor", [0.0; 2]);
    graph.connect(source, "output", processor, "input0").unwrap();
    let mut package = Package::new("Material");
    package.graphs.push(graph);
    let mut options = Options::new(&|_| None);
    let executor = TestExecutor::default();
    options.blur_executor = Some(&executor);
    let cache = Mutex::new(Cache::default());

    let position = Value::Float2([-0.25, 0.6]);
    let mut sample = FunctionGraph::constant(position);
    sample.output = Some(sample.add("samplecol", &[sample.output.unwrap()], Some(Value::Int2([0, 1]))));

    for (function, bytes) in [(FunctionGraph::constant(Value::Float(0.5)), 0), (sample, 64)] {
        package.graphs[0].node_mut(processor).unwrap().params.insert("function".into(), Value::Function(Box::new(function)));
        let result = cook(&package, 0, &options, &cache);
        let reference = cook(&package, 0, &Options::new(&|_| None), &Mutex::new(Cache::default()));
        let NodeOutput::Device(plane) = &result.nodes[&source].outputs[0] else { panic!("source was not on the device") };
        assert!(reference.value(processor, 0).is_some());
        assert_eq!(result.value(processor, 0), reference.value(processor, 0));
        assert!(plane.ready_host().is_none());
        assert_eq!(result.gpu_work.readback_bytes, bytes);
    }
}

#[test]
fn value_processor_reads_one_texel_group_per_distinct_plane() {
    for shared in [false, true] {
        let mut graph = Graph::new("Sampled values");
        graph.size = [7; 2];
        let a = graph.add_node("uniform", [0.0; 2]);
        let b = if shared { a } else { graph.add_node("uniform", [0.0; 2]) };
        graph.node_mut(b).unwrap().params.insert("color".into(), Value::Color([0.25; 4]));
        let processor = graph.add_node("value_processor", [0.0; 2]);
        graph.connect(a, "output", processor, "input0").unwrap();
        graph.connect(b, "output", processor, "input1").unwrap();
        let mut function = FunctionGraph::constant(Value::Float2([-0.25, 0.6]));
        let uv = function.output.unwrap();
        let left = function.add("samplelum", &[uv], Some(Value::Int2([0, 1])));
        let right = function.add("samplelum", &[uv], Some(Value::Int2([1, 2])));
        function.output = Some(function.add("sub", &[left, right], None));
        graph.node_mut(processor).unwrap().params.insert("function".into(), Value::Function(Box::new(function)));
        let mut package = Package::new("Sampling");
        package.graphs.push(graph);
        let executor = TestExecutor::default();
        let mut options = Options::new(&|_| None);
        options.blur_executor = Some(&executor);

        let result = cook(&package, 0, &options, &Mutex::new(Cache::default()));
        let reference = cook(&package, 0, &Options::new(&|_| None), &Mutex::new(Cache::default()));

        assert!(reference.value(processor, 0).is_some());
        assert_eq!(result.value(processor, 0), reference.value(processor, 0));
        for source in [a, b] {
            let NodeOutput::Device(image) = &result.nodes[&source].outputs[0] else { panic!("expected device input") };
            assert_eq!(image.ready_host().is_some(), shared);
            if !shared {
                assert!(result.gpu_work.readback_bytes < image.plane.bytes());
            }
        }
    }
}

#[test]
fn value_processor_passes_a_device_value_to_a_pixel_processor_without_mapping_it() {
    let mut graph = Graph::new("Material");
    graph.size = [7; 2];
    let source = graph.add_node("uniform", [0.0; 2]);
    let value = graph.add_node("value_processor", [0.0; 2]);
    let pixel = graph.add_node("pixel_processor", [0.0; 2]);
    graph.connect(source, "output", value, "input0").unwrap();
    graph.node_mut(pixel).unwrap().input_values.insert("level".into(), materialcraft_core::ValueType::Float);
    graph.connect(value, "output", pixel, "level").unwrap();
    let mut function = FunctionGraph::constant(Value::Float2([0.23, -0.7]));
    let a = function.add("samplelum", &[function.output.unwrap()], Some(Value::Int2([0, 1])));
    let uv = function.add_constant(Value::Float2([0.63, 0.28]));
    let b = function.add("samplelum", &[uv], Some(Value::Int2([0, 3])));
    function.output = Some(function.add("add", &[a, b], None));
    graph.node_mut(value).unwrap().params.insert("function".into(), Value::Function(Box::new(function)));
    let pixel_function = FunctionGraph::input("level", materialcraft_core::ValueType::Float);
    graph.node_mut(pixel).unwrap().params.insert("function".into(), Value::Function(Box::new(pixel_function)));
    let mut package = Package::new("Material");
    package.graphs.push(graph);
    let mut options = Options::new(&|_| None);
    let executor = TestExecutor { functions: true, ..Default::default() };
    options.blur_executor = Some(&executor);
    let result = cook(&package, 0, &options, &Mutex::new(Cache::default()));

    let NodeOutput::DeviceValue(device_value) = &result.nodes[&value].outputs[0] else { panic!("value was not on the device") };
    let NodeOutput::Device(source_image) = &result.nodes[&source].outputs[0] else { panic!("source was not on the device") };
    assert!(matches!(result.nodes[&pixel].outputs[0], NodeOutput::Device(_)));
    assert!(source_image.ready_host().is_none());
    assert!(device_value.ready_host().is_none());
    let sampled = Arc::downgrade(&source_image.plane);
    let held = device_value.clone();
    assert_eq!(result.gpu_work.readback_bytes, 0);
    drop(result);
    assert!(sampled.upgrade().is_none(), "a resident scalar must not pin its sampled texture");
    assert!(held.ready_host().is_none());
}

#[test]
fn resized_instance_cache_hit_does_not_read_an_equivalent_device_argument() {
    use materialcraft_nodes::atomic::MaterialImage;
    let mut graph = Graph::new("Nested");
    graph.size = [4, 4];
    let input = graph.add_node("input_grayscale", [0.0; 2]);
    graph.node_mut(input).unwrap().params.insert("identifier".into(), Value::Text("field".into()));
    let mut package = Package::new("Material");
    package.graphs.push(graph);
    let mut options = Options::new(&|_| None);
    options.depth = 1;
    options.input_formats.insert("field".into(), OutputFormat::U16);
    let cache = Mutex::new(Cache::default());
    for (key, value, hit) in [(11, 0.25, false), (11, 0.25, true), (12, 0.75, false)] {
        let plane = Arc::new(TestPlane(Image::filled(8, 8, Kind::Gray, [value; 4]).with_integer_sampling(true), false));
        let image = Arc::new(MaterialImage::new([8, 8], Kind::Gray, OutputFormat::U16, plane, || None));
        options.device_inputs.insert("field".into(), (NodeOutput::Device(image.clone()), key));
        let result = cook(&package, 0, &options, &cache);
        assert_eq!(result.nodes[&input].cached, hit);
        assert_eq!(image.ready_host().is_none(), hit);
        assert!((result.image(input, 0).unwrap().get_gray(0, 0, false) - value).abs() < 0.005);
    }
}

#[test]
fn nested_pattern_samples_original_argument_when_the_bridge_resizes_on_device() {
    use materialcraft_nodes::atomic::MaterialImage;
    let (graph, input, stamp) = super::bitmap_impulse_graph();
    let mut package = Package::new("Wired pattern");
    package.graphs.push(graph);
    let source = Image::gray(32, 16, |x, y| f32::from(x == 10 && y == 8)).with_integer_sampling(true);
    let mut options = Options::new(&|_| None);
    options.depth = 1;
    options.input_formats.insert("input".into(), OutputFormat::U8);
    options.inputs.insert("input".into(), source.clone());
    let reference = cook(&package, 0, &options, &Mutex::new(Cache::default()));
    options.inputs.clear();
    let executor = TestExecutor::default();
    options.blur_executor = Some(&executor);
    let device = MaterialImage::new([32, 16], Kind::Gray, OutputFormat::U8, Arc::new(TestPlane(source, false)), || None);
    options.device_inputs.insert("input".into(), (NodeOutput::Device(Arc::new(device)), 13));
    let actual = cook(&package, 0, &options, &Mutex::new(Cache::default()));
    let NodeOutput::Device(bridge) = &actual.nodes[&input].outputs[0] else { panic!("bridge downloaded the device input") };
    assert_ne!(bridge.size, [32, 16]);
    assert!(bridge.ready_host().is_none());
    assert_eq!(actual.image(stamp, 0).unwrap().data(), reference.image(stamp, 0).unwrap().data());
}

#[test]
fn nested_device_source_survives_both_consumers_and_retires_from_the_result() {
    let mut graph = Graph::new("Nested");
    graph.size = [4; 2];
    let source = graph.add_node("uniform", [0.0; 2]);
    let outputs = [graph.add_node("output", [0.0; 2]), graph.add_node("output", [0.0; 2])];
    for output in outputs {
        graph.connect(source, "output", output, "input").unwrap();
    }
    let mut package = Package::new("Material");
    package.graphs.push(graph);
    let mut options = Options::new(&|_| None);
    options.depth = 1;
    options.only = Some(outputs.to_vec());
    let executor = TestExecutor::default();
    options.blur_executor = Some(&executor);
    options.keep_device_outputs = true;
    let cache = Mutex::new(Cache::default());
    let nested = cook(&package, 0, &options, &cache);
    for id in outputs {
        let result = &nested.nodes[&id];
        assert!(result.error.is_none());
        assert!(matches!(result.outputs.first(), Some(NodeOutput::Device(_))));
    }
    assert!(!nested.nodes.contains_key(&source));
    options.depth = 0;
    let editor = cook(&package, 0, &options, &cache);
    assert!(matches!(editor.nodes[&source].outputs.first(), Some(NodeOutput::Device(_))));
}

#[test]
fn a_declined_bitmap_pass_reuses_the_decode_and_preserves_missing_resource_errors() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut graph = Graph::new("Bitmap");
    graph.size = [5, 5];
    graph.format = OutputFormat::U16;
    let bitmap = graph.add_node("bitmap", [0.0; 2]);
    graph.node_mut(bitmap).unwrap().params.insert("resource".into(), Value::Text("field".into()));
    let mut package = Package::new("Bitmap");
    package.graphs.push(graph);
    let executor = TestExecutor::default();
    let requests = AtomicUsize::new(0);
    let decode = |_: &str| {
        requests.fetch_add(1, Ordering::Relaxed);
        Some(Image::gray(8, 8, |_, _| 1.0).with_integer_sampling(true))
    };
    let mut options = Options::new(&decode);
    options.blur_executor = Some(&executor);
    let result = cook(&package, 0, &options, &Mutex::new(Cache::default()));

    assert_eq!(requests.load(Ordering::Relaxed), 1);
    let image = result.image(bitmap, 0).unwrap();
    assert_eq!(image.kind(), Kind::Color);
    assert_eq!(image.get(0, 0, false), [1.0; 4]);

    let mut missing = Options::new(&|_| None);
    missing.blur_executor = Some(&executor);
    let failed = cook(&package, 0, &missing, &Mutex::new(Cache::default()));
    assert!(failed.nodes[&bitmap].error.as_ref().is_some_and(|error| error.contains("field")));
}

#[test]
fn automatic_preview_recomputes_signed_zero_divisors_in_pixel_functions() {
    let mut graph = Graph::new("Preview");
    graph.size = [3; 2];
    graph.format = OutputFormat::U16;
    let pixel = graph.add_node("pixel_processor", [0.0; 2]);
    let executor = Arc::new(TestExecutor { retry_failed_downloads: true, ..Default::default() });
    let cache = Arc::new(Mutex::new(Cache::default()));
    let preview = |literal, argument, previous| {
        let mut function = FunctionGraph::input("divisor", materialcraft_core::ValueType::Float);
        let one = function.add_constant(Value::Float(1.0));
        let denominator = function.add_constant(Value::Float(literal));
        let red = function.add("div", &[one, denominator], None);
        let green = function.add("div", &[one, function.output.unwrap()], None);
        function.output = Some(function.add("vector2", &[red, green], None));
        let mut package = Package::new("Preview");
        package.graphs.push(graph.clone());
        package.graphs[0].node_mut(pixel).unwrap().params.insert("function".into(), Value::Function(Box::new(function)));
        let mut options = Options::new(&|_| None);
        options.blur_executor = Some(executor.as_ref());
        options.keep_device_outputs = true;
        options.overrides.insert("divisor".into(), Value::Float(argument));
        options.enable_editor_preview(&package, 0, Arc::new(|_| None), Some(executor.clone()), &cache, previous, [pixel].into());
        let result = cook(&package, 0, &options, &cache);
        let color = result.image(pixel, 0).unwrap().get(0, 0, false);
        (color, result)
    };

    let (positive, first) = preview(0.0, 0.0, None);
    let (edited, second) = preview(-0.0, 0.0, Some(first));
    let (overridden, _) = preview(-0.0, -0.0, Some(second));

    assert!(edited[0] < positive[0]);
    assert_eq!(edited[1], positive[1]);
    assert!(overridden[1] < edited[1]);
}

#[test]
fn first_edit_of_a_single_output_reuses_a_multi_pass_input_until_pressure() {
    let mut graph = Graph::new("Single output");
    graph.size = [8; 2];
    let source = graph.add_node("uniform", [0.0; 2]);
    let small = graph.add_node("transformation", [0.0; 2]);
    let base = &mut graph.node_mut(small).unwrap().base;
    base.size_mode = materialcraft_core::SizeMode::Absolute;
    base.size = [5; 2];
    let filter = graph.add_node("transformation", [0.0; 2]);
    let output = graph.add_node("output", [0.0; 2]);
    for (from, to) in [(source, small), (small, filter), (filter, output)] {
        graph.connect(from, "output", to, "input").unwrap();
    }
    let mut package = Package::new("Preview");
    package.graphs.push(graph);
    let executor = Arc::new(TestExecutor::default());
    let cache = Arc::new(Mutex::new(Cache::default()));
    let preview = |package: &Package, previous| {
        let mut options = Options::new(&|_| None);
        options.blur_executor = Some(executor.as_ref());
        options.keep_device_outputs = true;
        options.enable_editor_preview(package, 0, Arc::new(|_| None), Some(executor.clone()), &cache, previous, Default::default());
        cook(package, 0, &options, &cache)
    };
    let first = preview(&package, None);

    assert!(first.nodes[&small].gpu.as_ref().unwrap().dispatches > 1);
    assert!(!first.nodes[&small].outputs[0].is_thumbnail());

    package.graphs[0].node_mut(filter).unwrap().params.insert("filtering".into(), Value::Enum(1));
    let mut edited = preview(&package, Some(first));

    assert!(edited.nodes[&small].cached && !edited.nodes[&filter].cached);
    assert!(edited.preview_cache.bytes() <= edited.preview_cache.budget());

    executor.pressure.store(true, std::sync::atomic::Ordering::Relaxed);
    edited.trim_preview_cache();

    assert!(edited.nodes[&small].outputs[0].is_thumbnail());
    assert!(!edited.nodes[&output].outputs[0].is_thumbnail());
}

#[test]
fn an_evicted_host_filter_replays_and_recovers_when_selected() {
    let mut graph = Graph::new("Host preview");
    graph.size = [8, 7];
    let source = graph.add_node("uniform", [0.0; 2]);
    graph.node_mut(source).unwrap().params.insert("color".into(), Value::Color([0.5, 0.25, 0.75, 0.5]));
    let levels = graph.add_node("levels", [0.0; 2]);
    graph.node_mut(levels).unwrap().params.insert("out_high".into(), Value::Float4([0.75, 0.5, 0.25, 1.0]));
    let blur = graph.add_node("blur", [0.0; 2]);
    let output = graph.add_node("output", [0.0; 2]);
    graph.connect(source, "output", levels, "input").unwrap();
    graph.connect(levels, "output", blur, "input").unwrap();
    graph.connect(blur, "output", output, "input").unwrap();
    let mut package = Package::new("Host preview");
    package.graphs.push(graph);
    let cache = Arc::new(Mutex::new(Cache::new(1)));
    let executor = Arc::new(TestExecutor::default());
    let mut options = Options::new(&|_| None);
    options.blur_executor = Some(executor.as_ref());
    options.keep_device_outputs = true;
    let oracle = cook(&package, 0, &options, &Mutex::new(Cache::new(0)));
    let expected = oracle.image(levels, 0).unwrap();
    assert!(oracle.nodes[&levels].outputs[0].ready_image().is_some());

    options.enable_editor_preview(&package, 0, Arc::new(|_| None), Some(executor.clone()), &cache, None, Default::default());
    let first = cook(&package, 0, &options, &cache);

    let card = &first.nodes[&levels].outputs[0];
    assert!(card.is_thumbnail());
    assert!(card.ready_image().is_none());
    assert_eq!(card.image_info(), oracle.nodes[&levels].outputs[0].image_info());
    let NodeOutput::Device(picture) = card else { panic!("missing picture") };
    let bytes = picture.plane.thumbnail(crate::NODE_FACE_SIDE).unwrap();
    assert!(bytes.as_chunks::<4>().0.iter().all(|&p| p == expected.get(0, 0, false).map(|v| (v * 255.0).round() as u8)));
    assert!(card.ready_image().is_none());
    assert!(!first.nodes[&output].outputs[0].is_thumbnail());
    assert_eq!(first.image(output, 0), oracle.image(output, 0));
    first.prepare_preview_means();
    assert_eq!(card.preview_mean(), Some(expected.mean()));
    assert!(card.ready_image().is_none());
    assert_eq!(first.image(levels, 0).unwrap(), expected);

    options.enable_editor_preview(&package, 0, Arc::new(|_| None), Some(executor.clone()), &cache, Some(first), [levels].into());
    let selected = cook(&package, 0, &options, &cache);

    assert!(!selected.nodes[&levels].outputs[0].is_thumbnail());
    assert_eq!(selected.image(levels, 0).unwrap(), expected);
}

use super::*;
use crate::function::{EvaluationContext, EvaluationState, FunctionScope, compile, compile_gpu_function};
use materialcraft_core::{FunctionGraph, GraphInstance, GraphPort, ValueType};

fn call(graph: &mut FunctionGraph, arguments: [u32; 2], body: FunctionGraph) -> u32 {
    let result = graph.add("instance", &arguments, None);
    let node = graph.nodes.last_mut().unwrap();
    node.instance = Some(GraphInstance {
        graph: "Pair".into(),
        package: String::new(),
        label: String::new(),
        inputs: ["x", "y"].map(|name| GraphPort { identifier: name.into(), type_code: ValueType::Float as u32 }).into(),
        outputs: Vec::new(),
        defaults: BTreeMap::from([("x".into(), Value::Float(0.0)), ("y".into(), Value::Float(0.0))]),
    });
    node.source = Some(Ok(Arc::new(body)));
    result
}

#[test]
fn nested_calls_keep_argument_order_and_decline_unbound_reads_after_cache_hits() {
    let mut difference = FunctionGraph::input("x", ValueType::Float);
    let x = difference.output.unwrap();
    let y = difference.add("get_float1", &[], Some(Value::Text("y".into())));
    difference.output = Some(difference.add("sub", &[x, y], None));
    let mut reverse = FunctionGraph::input("y", ValueType::Float);
    let y = reverse.output.unwrap();
    let x = reverse.add("get_float1", &[], Some(Value::Text("x".into())));
    reverse.output = Some(call(&mut reverse, [y, x], difference));

    let mut graph = FunctionGraph::input("x", ValueType::Float);
    let first = graph.output.unwrap();
    let second = graph.add_constant(Value::Float(0.75));
    graph.output = Some(call(&mut graph, [first, second], reverse));
    let frame = EvaluationContext {
        scope: FunctionScope::ValueProcessor,
        position: [0.0; 2],
        size: [8.0; 2],
        images: &[],
        image_formats: &[],
        tile: true,
        variables: &BTreeMap::from([("x".into(), Value::Float(0.25))]),
    };
    let lower = |graph: &FunctionGraph| compile_gpu_function(graph, 0, &[], &frame, &[], &BTreeMap::new(), None);
    let original = compile(&graph, 0).unwrap();
    let flat = expand(&original).unwrap();
    let evaluate = |program: &Program| program.evaluate(&frame, &mut EvaluationState::default()).unwrap();

    assert_eq!(evaluate(&flat), evaluate(&original));
    assert!(lower(&graph).is_some());
    graph.nodes.last_mut().unwrap().source = Some(Ok(Arc::new(FunctionGraph::input("outside", ValueType::Float))));
    assert!(lower(&graph).is_none());
}

#[test]
fn sampled_pixel_calls_rebind_uniform_branches_and_refuse_unsafe_inputs() {
    use craft_texture::{Image, Kind};
    use materialcraft_core::OutputFormat;

    let mut lookup = FunctionGraph::input("x", ValueType::Float);
    let x = lookup.output.unwrap();
    let y = lookup.add("get_float1", &[], Some(Value::Text("y".into())));
    let uv = lookup.add("vector2", &[x, y], None);
    let sample = lookup.add("samplelum", &[uv], Some(Value::Int2([0, 1])));
    let product = lookup.add("mul", &[sample, x], None);
    lookup.output = Some(lookup.add("add", &[product, y], None));

    let mut reverse = FunctionGraph::input("x", ValueType::Float);
    let x = reverse.output.unwrap();
    let y = reverse.add("get_float1", &[], Some(Value::Text("y".into())));
    reverse.output = Some(call(&mut reverse, [y, x], lookup));

    let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
    let pos = graph.output.unwrap();
    let x = graph.add("swizzle1", &[pos], Some(Value::Int(0)));
    let y = graph.add("swizzle1", &[pos], Some(Value::Int(1)));
    let period = graph.add("get_float1", &[], Some(Value::Text("period".into())));
    let wrapped = graph.add("mod", &[x, period], None);
    let tiled = graph.add("get_bool", &[], Some(Value::Text("tile".into())));
    let u = graph.add("ifelse", &[tiled, wrapped, x], None);
    graph.output = Some(call(&mut graph, [u, y], reverse));

    let image = Image::generate_uv(8, 8, Kind::Gray, |u, v| [u * v; 4]);
    let program = compile(&graph, 0).unwrap();
    let check = |tile, period, format| {
        let frame = EvaluationContext {
            scope: FunctionScope::PixelProcessor,
            position: [0.875, 0.375],
            size: [8.0; 2],
            images: &[Some(image.clone())],
            image_formats: &[format],
            tile: true,
            variables: &BTreeMap::from([("tile".into(), Value::Bool(tile)), ("period".into(), Value::Float(period))]),
        };
        let shader = compile_gpu_function(&graph, 0, &[], &frame, &[Some(([8, 8], Kind::Gray))], &BTreeMap::new(), Some(false))?;
        assert!(shader.reads_graph_parameter);
        let flat = expand_pixel(&program, &frame).unwrap();
        let evaluate = |p: &Program| p.evaluate_pixel(&frame, &mut EvaluationState::default()).unwrap();
        assert_eq!(evaluate(&flat), evaluate(&program));
        Some(evaluate(&flat))
    };
    let tiled = check(true, 0.5, OutputFormat::U16).unwrap();
    assert_ne!(tiled, check(false, 0.5, OutputFormat::U16).unwrap());
    assert!(check(true, 0.3, OutputFormat::U16).is_none());
    assert!(check(true, 0.5, OutputFormat::F32).is_none());
}

#[test]
fn unused_pixel_arguments_still_report_failed_casts() {
    let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
    let x = graph.add("swizzle1", &[graph.output.unwrap()], Some(Value::Int(0)));
    let gain = graph.add_constant(Value::Float(1e12));
    let large = graph.add("mul", &[x, gain], None);
    let integer = graph.add("toint1", &[large], None);
    let unused = graph.add("tofloat", &[integer], None);
    graph.output = Some(call(&mut graph, [x, unused], FunctionGraph::input("x", ValueType::Float)));
    let frame = EvaluationContext {
        scope: FunctionScope::PixelProcessor,
        position: [0.75; 2],
        size: [8.0; 2],
        images: &[],
        image_formats: &[],
        tile: true,
        variables: &BTreeMap::new(),
    };
    let check = |graph: &FunctionGraph| {
        let error = compile(graph, 0).unwrap().evaluate_pixel(&frame, &mut EvaluationState::default()).unwrap_err();

        assert!(error.contains("integer range"), "{error}");
        assert!(compile_gpu_function(graph, 0, &[], &frame, &[], &BTreeMap::new(), Some(false)).is_none());
    };

    check(&graph);

    let fixed = call(&mut graph, [x, unused], FunctionGraph::constant(Value::Float(0.5)));
    let bias = graph.add_constant(Value::Float(0.25));
    let sum = graph.add("add", &[fixed, bias], None);
    graph.output = Some(sum);

    check(&graph);

    let condition = graph.add("gt", &[sum, bias], None);
    graph.output = Some(graph.add("ifelse", &[condition, x, bias], None));

    check(&graph);
}

use super::*;
use materialcraft_core::{FunctionGraph, Value, ValueType};
use materialcraft_nodes::function::{EvaluationContext, EvaluationState, FunctionScope, compile_with_literal_inputs, gpu_parameter};

fn next_odd_cell(graph: &mut FunctionGraph, cell: u32) -> u32 {
    use materialcraft_core::{GraphInstance, GraphPort};

    let mut body = FunctionGraph::input("cell", ValueType::Float);
    let input = body.output.unwrap();
    let double = body.add("add", &[input, input], None);
    let one = body.add_constant(Value::Float(1.0));
    let sum = body.add("add", &[double, one], None);
    let quarter = body.add_constant(Value::Float(0.25));
    let value = body.add("mul", &[sum, quarter], None);
    let whole = body.add("floor", &[value], None);
    let fraction = body.add("sub", &[value, whole], None);
    let half = body.add_constant(Value::Float(0.5));
    body.output = Some(body.add("gt", &[half, fraction], None));
    let even = graph.add("instance", &[cell], None);
    let node = graph.nodes.last_mut().unwrap();
    node.instance = Some(GraphInstance {
        graph: "even".into(),
        package: String::new(),
        label: String::new(),
        inputs: vec![GraphPort { identifier: "cell".into(), type_code: ValueType::Float as u32 }],
        outputs: Vec::new(),
        defaults: BTreeMap::from([("cell".into(), Value::Float(0.0))]),
    });
    node.source = Some(Ok(Arc::new(body)));
    let one = graph.add_constant(Value::Float(1.0));
    let next = graph.add("add", &[cell, one], None);
    graph.add("ifelse", &[even, next, cell], None)
}

fn random_offset(shared: bool, odd: bool) -> FunctionGraph {
    let mut graph = FunctionGraph::input("$size", ValueType::Float2);
    let size = graph.output.unwrap();
    let one = graph.add_constant(Value::Float(1.0));
    let spacing = graph.add_constant(Value::Float(4.0));
    let width = graph.add("mul", &[spacing, one], None);
    let first = graph.add("rand", &[one], None);
    let offsets = [0, 1].map(|axis| {
        let random = if axis == 0 || shared { first } else { graph.add("rand", &[one], None) };
        let extent = graph.add("swizzle1", &[size], Some(Value::Int(axis)));
        let step = graph.add("div", &[if odd || shared { one } else { width }, extent], None);
        let ratio = graph.add("div", &[random, step], None);
        let cell = graph.add("floor", &[ratio], None);
        let cell = if odd { next_odd_cell(&mut graph, cell) } else { cell };
        graph.add("mul", &[cell, step], None)
    });

    // Reversing the authored register order must keep the first draw with the first output lane
    let components = if odd { [offsets[1], offsets[0]] } else { offsets };
    graph.output = Some(graph.add("vector2", &components, None));
    graph
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn gpu_offset_matches_shared_and_independent_random_draws_and_tile_parity() {
    let executor = NativeFilters::new(true, None);
    let mut stagger = FunctionGraph::input("tiles", ValueType::Integer);
    let tiles = stagger.add("tofloat", &[stagger.output.unwrap()], None);
    let one = stagger.add_constant(Value::Float(1.0));
    let two = stagger.add_constant(Value::Float(2.0));
    let sum = stagger.add("add", &[one, tiles], None);
    let remainder = stagger.add("mod", &[sum, two], None);
    let shift = stagger.add("div", &[remainder, two], None);
    stagger.output = Some(stagger.add("vector2", &[shift, shift], None));

    for graph in [random_offset(true, false), random_offset(false, false), random_offset(false, true), stagger] {
        let program = compile_with_literal_inputs(&graph, 71, &[]).unwrap();
        for (size, count, seed) in [([512.0, 64.0], 4, None), ([128.0, 1024.0], 7, Some(-23))] {
            let mut variables = BTreeMap::from([("tiles".into(), Value::Int(count))]);
            if let Some(seed) = seed {
                variables.insert("$randomseed".into(), Value::Int(seed));
            }
            let frame =
                EvaluationContext { scope: FunctionScope::Node, position: [0.5; 2], size, images: &[], image_formats: &[], tile: true, variables: &variables };
            let expected = program.evaluate(&frame, &mut EvaluationState::default()).unwrap().as_vec4().unwrap();
            let shader = gpu_parameter(&program, &frame).unwrap();
            let (plane, stats) = executor.gpu_function(&shader, &[], GpuFunctionOutput::Value, None).unwrap();
            assert_eq!(stats.readback_bytes, 0);
            assert_eq!(plane.read_value().unwrap().map(f32::to_bits), expected.map(f32::to_bits));
        }
    }
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn transform_offset_preserves_pivot_mips_and_border_without_readback() {
    let executor = NativeFilters::new(true, None);
    let definition = find("transformation").unwrap();
    let source = Image::gray(32, 16, |x, y| ((13 * x + 23 * y) % 256) as f32 / 255.0).with_integer_sampling(true);
    let inputs = [Some(source)];
    let sources = inputs.each_ref().map(|image| image.as_ref().map(MaterialInput::Host));
    let mut function = FunctionGraph::input("shift", ValueType::Float2);
    let scale = function.add_constant(Value::Float(0.5));
    function.output = Some(function.add("mulscalar", &[function.output.unwrap(), scale], None));
    let program = compile_with_literal_inputs(&function, 0, &[]).unwrap();
    let identity = [1.0, 0.0, 0.0, 1.0];
    for (matrix, [w, h], shift, nearest, tile) in [
        (identity, [32, 16], [0.0, 0.0], false, false),
        (identity, [32, 16], [0.125, -0.3125], false, false),
        (identity, [64, 32], [-0.125, 0.3125], false, true),
        ([1.5, 0.5, -0.25, 1.0], [16, 8], [-0.38, 0.21], false, false),
        ([0.0, -1.0, 1.0, 0.0], [16, 32], [-0.625, 0.375], true, true),
    ] {
        let variables = BTreeMap::from([("shift".into(), Value::Float2(shift))]);
        let frame = EvaluationContext {
            scope: FunctionScope::Node,
            position: [0.5; 2],
            size: [w as f32, h as f32],
            images: &[],
            image_formats: &[],
            tile,
            variables: &variables,
        };
        let mut params = resolve_params(
            definition,
            &BTreeMap::from([
                ("matrix".into(), Value::Float4(matrix)),
                ("filtering".into(), Value::Enum(u32::from(nearest))),
                ("matte".into(), Value::Color([0.25; 4])),
            ]),
        );
        params.insert("offset".into(), program.evaluate(&frame, &mut EvaluationState::default()).unwrap());
        let context = CookContext {
            w,
            h,
            seed: 0,
            tile,
            inputs: &inputs,
            input_formats: &[OutputFormat::U16],
            format: OutputFormat::U8,
            params: &params,
            vars: &variables,
            resource: &|_| None,
        };
        let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), context.format);
        let mut deferred = params.clone();
        deferred.remove("offset");
        let context = CookContext { params: &deferred, ..context };
        let functions = BTreeMap::from([("offset".into(), gpu_parameter(&program, &frame).unwrap())]);
        let (_, plane, stats) = MaterialPass::with_functions("transformation", &context, &sources, functions, &executor, None).unwrap();

        assert!(stats.dispatches > 1);
        assert_eq!(stats.readback_bytes, 0);
        assert_eq!(plane.download().unwrap(), expected, "matrix {matrix:?}, shift {shift:?}");
    }
}

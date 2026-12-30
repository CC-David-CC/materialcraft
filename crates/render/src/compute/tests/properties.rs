use super::*;
use materialcraft_core::{FunctionGraph, Value, ValueType};
use materialcraft_nodes::function::{EvaluationContext, FunctionScope, compile_with_literal_inputs, gpu_parameter};

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_filter_properties_match_host_without_readback() {
    let executor = NativeFilters::new(true, None);
    let gray = Image::gray(32, 16, |x, y| ((x * 173 + y * 79) % 256) as f32 / 255.0).with_integer_sampling(true);
    let color = Image::filled(32, 16, Kind::Color, [0.2, 0.6, 0.8, 0.4]).with_integer_sampling(true);
    let rgba = Value::Float4([0.75, 0.25, 0.5, 0.125]);
    for (node, images, controls) in [
        ("uniform", vec![], vec![("color", rgba.clone())]),
        ("uniform", vec![], vec![("color", Value::Float(0.625))]),
        ("levels", vec![Some(gray.clone())], vec![("out_low", Value::Float(0.33333)), ("out_high", Value::Float(0.823))]),
        ("levels", vec![Some(gray.clone())], vec![("out_high", Value::Float4([0.75, 0.25, 1.0, 0.125]))]),
        ("levels", vec![Some(color.clone())], vec![("out_low", rgba.clone()), ("out_high", Value::Float(0.375))]),
        ("hsl", vec![Some(color.clone())], vec![("hue", Value::Float(0.25)), ("saturation", Value::Float(0.375)), ("lightness", Value::Float(0.625))]),
        ("grayscale_conversion", vec![Some(color.clone())], vec![("weights", rgba), ("matte", Value::Float(0.25))]),
        ("grayscale_conversion", vec![Some(color.clone())], vec![("red", Value::Float(0.125)), ("alpha", Value::Float(0.75))]),
        ("normal", vec![Some(gray.clone())], vec![("intensity", Value::Float(2.5))]),
        ("sharpen", vec![Some(gray.clone())], vec![("intensity", Value::Float(0.125))]),
        ("gradient_dynamic", vec![Some(gray.clone()), Some(gray)], vec![("position", Value::Float(0.625))]),
    ] {
        let definition = find(node).unwrap();
        let mut params = resolve_params(definition, &BTreeMap::new());
        if node == "grayscale_conversion" {
            params.insert("flatten_alpha".into(), Value::Bool(true));
        }
        let stored = params.clone();
        let variables = controls.iter().map(|(name, value)| ((*name).into(), value.clone())).collect::<BTreeMap<String, Value>>();
        params.extend(variables.clone());
        let frame = EvaluationContext {
            scope: FunctionScope::Node,
            position: [0.5; 2],
            size: [32.0, 16.0],
            images: &[],
            image_formats: &[],
            tile: true,
            variables: &variables,
        };
        let mut functions = BTreeMap::new();
        for (name, value) in &variables {
            let mut graph = FunctionGraph::input(name, ValueType::of(value).unwrap());
            graph.output = Some(graph.add("abs", &[graph.output.unwrap()], None));
            let program = compile_with_literal_inputs(&graph, 0, &[]).unwrap();
            functions.insert(name.clone(), gpu_parameter(&program, &frame).unwrap());
        }
        let sources = images.iter().map(|image| image.as_ref().map(MaterialInput::Host)).collect::<Vec<_>>();
        let context = CookContext {
            w: 32,
            h: 16,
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
        let deferred = CookContext { params: &stored, ..context };

        let (_, plane, stats) = MaterialPass::with_functions(node, &deferred, &sources, functions, &executor, None).unwrap();

        assert!(stats.dispatches > controls.len() as u32, "{node}");
        assert_eq!(stats.readback_bytes, 0, "{node}");
        assert_eq!(plane.download().unwrap(), expected, "{node}");
    }
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_filter_random_range_uses_current_seed_and_preserves_shared_draws() {
    use materialcraft_nodes::function::{EvaluationState, GpuFunctionOutput};

    let executor = NativeFilters::new(true, None);
    let mut graph = FunctionGraph::input("range", ValueType::Float);
    let draw = graph.add("rand", &[graph.output.unwrap()], None);
    graph.output = Some(graph.add("vector2", &[draw, draw], None));
    let program = compile_with_literal_inputs(&graph, 0, &[]).unwrap();

    for seed in [17, -1, i32::MIN] {
        let variables = BTreeMap::from([("range".into(), Value::Float(-1.25)), ("$randomseed".into(), Value::Int(seed))]);
        let frame = EvaluationContext {
            scope: FunctionScope::Node,
            position: [0.5; 2],
            size: [32.0, 16.0],
            images: &[],
            image_formats: &[],
            tile: true,
            variables: &variables,
        };
        let expected = program.evaluate(&frame, &mut EvaluationState::default()).unwrap().as_vec4().unwrap();
        let shader = gpu_parameter(&program, &frame).unwrap();

        let (plane, _) = executor.gpu_function(&shader, &[], GpuFunctionOutput::Value, None).unwrap();

        assert_eq!(plane.read_value().unwrap(), expected);
    }
}

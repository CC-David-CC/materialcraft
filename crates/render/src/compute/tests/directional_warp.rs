use super::*;
use materialcraft_core::{FunctionGraph, Value, ValueType};
use materialcraft_nodes::function::{EvaluationContext, FunctionScope, compile_with_literal_inputs, gpu_parameter};

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn directional_warp_functions_preserve_signed_steps_and_texel_boundaries_without_readback() {
    let executor = NativeFilters::new(true, None);
    let definition = find("directional_warp").unwrap();
    let source = Image::gray(128, 64, |x, y| ((x * 173 + y * 79) % 256) as f32 / 255.0).with_integer_sampling(true);
    let map = Image::gray(128, 64, |x, y| ((x + y * 23) % 256) as f32 / 255.0).with_integer_sampling(true);
    let images = [Some(source), Some(map)];
    let sources = images.each_ref().map(|image| image.as_ref().map(MaterialInput::Host));
    let programs = ["intensity", "angle"].map(|name| {
        let mut function = FunctionGraph::input(name, ValueType::Float);
        let scale = function.add_constant(Value::Float(0.5));
        function.output = Some(function.add("mul", &[function.output.unwrap(), scale], None));
        (name, compile_with_literal_inputs(&function, 0, &[]).unwrap())
    });

    for (angle, intensity, tile) in [(0.0, -8.0, true), (0.25, 16.0, false), (-0.2, 11.13, true), (0.375, -42.5, false), (31.7, 24.0, true)] {
        let variables = BTreeMap::from([("angle".into(), Value::Float(angle * 2.0)), ("intensity".into(), Value::Float(intensity * 2.0))]);
        let frame = EvaluationContext {
            scope: FunctionScope::Node,
            position: [0.5; 2],
            size: [128.0, 64.0],
            images: &[],
            image_formats: &[],
            tile,
            variables: &variables,
        };
        let params = resolve_params(definition, &BTreeMap::from([("angle".into(), Value::Float(angle)), ("intensity".into(), Value::Float(intensity))]));
        let context = CookContext {
            w: 128,
            h: 64,
            seed: 0,
            tile,
            inputs: &images,
            input_formats: &[OutputFormat::U16; 2],
            format: OutputFormat::U16,
            params: &params,
            vars: &variables,
            resource: &|_| None,
        };
        let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), context.format);
        for dynamic in [&programs[..1], &programs[1..], &programs[..]] {
            let mut stored = params.clone();
            let mut functions = BTreeMap::new();
            for (name, program) in dynamic {
                stored.remove(*name);
                functions.insert((*name).to_owned(), gpu_parameter(program, &frame).unwrap());
            }
            let deferred = CookContext { params: &stored, ..context };
            let (_, plane, stats) = MaterialPass::with_functions("directional_warp", &deferred, &sources, functions, &executor, None).unwrap();

            assert!(stats.dispatches > dynamic.len() as u32);
            assert_eq!(stats.readback_bytes, 0);
            let actual = plane.download().unwrap();
            assert_eq!(actual, expected, "angle {angle}, intensity {intensity}, deferred {:?}", dynamic.iter().map(|(name, _)| name).collect::<Vec<_>>());
        }
    }
}

use super::*;
use materialcraft_core::{FunctionGraph, Value};
use materialcraft_nodes::function::{EvaluationContext, EvaluationState, FunctionScope, GpuFunctionBinding, GpuFunctionOutput, compile, compile_gpu_function};

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn value_processor_subtracts_distinct_resident_images_without_readback() {
    let executor = NativeFilters::new(true, None);
    let formats = [OutputFormat::U8, OutputFormat::U16];
    let images = [
        Some(Image::gray(8, 16, |x, y| (x + 3 * y) as f32 / 255.0).with_integer_sampling(true)),
        Some(Image::gray(16, 8, |x, y| (32000 + 41 * x + y) as f32 / 65535.0).with_integer_sampling(true)),
    ];
    let metadata = images.each_ref().map(|image| image.as_ref().map(|image| ([image.width(), image.height()], image.kind())));
    let planes = [0, 1].map(|index| {
        let input = [images[index].as_ref().map(MaterialInput::Host)];
        let (size, kind) = metadata[index].unwrap();
        let (plane, work) = executor.material_pass(&MaterialPass::Copy, &input, size, kind, formats[index], None).unwrap();
        assert_eq!(work.readback_bytes, 0);
        plane
    });

    // Sample the second port first so the binding order can differ from the image order
    let mut graph = FunctionGraph::constant(Value::Float2([-0.25, 0.6]));
    let uv = graph.output.unwrap();
    let right = graph.add("samplelum", &[uv], Some(Value::Int2([1, 2])));
    let left = graph.add("samplelum", &[uv], Some(Value::Int2([0, 1])));
    graph.output = Some(graph.add("sub", &[left, right], None));
    let frame = EvaluationContext {
        scope: FunctionScope::ValueProcessor,
        position: [0.0; 2],
        size: [16.0; 2],
        images: &[],
        image_formats: &formats,
        tile: true,
        variables: &BTreeMap::new(),
    };
    let shader = compile_gpu_function(&graph, 0, &[], &frame, &metadata, &BTreeMap::new(), None).unwrap();
    let inputs = shader
        .bindings
        .iter()
        .map(|binding| match binding {
            GpuFunctionBinding::Image(index) => planes[*index].as_ref(),
            GpuFunctionBinding::Value(_) => panic!("expected an image binding"),
        })
        .collect::<Vec<_>>();
    let (value, work) = executor.gpu_function(&shader, &inputs, GpuFunctionOutput::Value, None).unwrap();

    assert_eq!(work.readback_bytes, 0);
    assert_eq!(work.input_upload_bytes, 0);
    assert_eq!(work.reused_input_bytes, planes[0].bytes() + planes[1].bytes());
    let host = EvaluationContext { images: &images, ..frame };
    let expected = compile(&graph, 0).unwrap().evaluate(&host, &mut EvaluationState::default()).unwrap().as_f32().unwrap();
    assert!(expected < 0.0);
    assert_eq!(value.read_value().unwrap()[0].to_bits(), expected.to_bits());
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn value_processor_preserves_sampled_arithmetic_rounding() {
    let executor = NativeFilters::new(true, None);
    let format = OutputFormat::U16;
    let image = Image::gray(8, 8, |x, y| (x + 8 * y) as f32 * 997.0 / 65535.0).with_integer_sampling(true);
    let (plane, _) = executor.material_pass(&MaterialPass::Copy, &[Some(MaterialInput::Host(&image))], [8, 8], Kind::Gray, format, None).unwrap();
    let images = [Some(image)];
    let mut graph = FunctionGraph::input("uv", materialcraft_core::ValueType::Float2);
    let sample = graph.add("samplelum", &[graph.output.unwrap()], None);
    let dimensions = graph.add_constant(Value::Float2([1024.0, 2048.0]));
    let width = graph.add("swizzle1", &[dimensions], None);
    let height = graph.add("swizzle1", &[dimensions], Some(Value::Int(1)));
    let area = graph.add("mul", &[width, height], None);
    let count = graph.add("mul", &[area, sample], None);
    let root = graph.add("sqrt", &[count], None);
    let rounded = graph.add("ceil", &[root], None);
    let log = graph.add("log2", &[rounded], None);
    let pair = graph.add("vector2", &[root, log], None);
    let scale = graph.add_constant(Value::Float2([7.0, 3.0]));
    let ratio = graph.add("div", &[pair, scale], None);
    let dot = graph.add("dot", &[ratio, ratio], None);
    let blend = graph.add("lerp", &[dot, root, sample], None);
    let tail = graph.add("vector2", &[dot, blend], None);
    graph.output = Some(graph.add("vector4", &[pair, tail], None));
    let program = compile(&graph, 0).unwrap();

    for uv in [[0.0, 0.0], [0.2, 0.65], [0.75, 0.5], [0.99, 0.99]] {
        let frame = EvaluationContext {
            scope: FunctionScope::ValueProcessor,
            position: [0.0; 2],
            size: [8.0; 2],
            images: &[],
            image_formats: &[format],
            tile: true,
            variables: &BTreeMap::from([("uv".into(), Value::Float2(uv))]),
        };
        let shader = compile_gpu_function(&graph, 0, &[], &frame, &[Some(([8, 8], Kind::Gray))], &BTreeMap::new(), None).unwrap();
        let (output, work) = executor.gpu_function(&shader, &[plane.as_ref()], GpuFunctionOutput::Value, None).unwrap();
        let host = EvaluationContext { images: &images, ..frame };
        let expected = program.evaluate(&host, &mut EvaluationState::default()).unwrap().as_vec4().unwrap();

        assert_eq!(work.readback_bytes, 0);
        assert_eq!(output.read_value().unwrap().map(f32::to_bits), expected.map(f32::to_bits), "uv {uv:?}");
    }
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn packed_arguments_keep_the_correct_divisor_when_rebound() {
    use materialcraft_core::ValueType;

    let executor = NativeFilters::new(true, None);
    let mut graph = FunctionGraph::input("amount", ValueType::Float);
    let divisor = graph.add("get_float1", &[], Some(Value::Text("scale".into())));
    graph.output = Some(graph.add("div", &[graph.output.unwrap(), divisor], None));
    let program = compile(&graph, 0).unwrap();
    for (amount, scale) in [(0.0, 0.125), (0.125, 0.25), (0.5, 0.0)] {
        let frame = EvaluationContext {
            scope: FunctionScope::ValueProcessor,
            position: [0.0; 2],
            size: [16.0; 2],
            images: &[],
            image_formats: &[],
            tile: true,
            variables: &BTreeMap::from([("amount".into(), Value::Float(amount)), ("scale".into(), Value::Float(scale))]),
        };
        let shader = compile_gpu_function(&graph, 0, &[], &frame, &[], &BTreeMap::new(), None);
        if scale == 0.0 {
            assert!(shader.is_none());
            continue;
        }

        let shader = shader.unwrap();
        let (output, _) = executor.gpu_function(&shader, &[], GpuFunctionOutput::Value, None).unwrap();
        let expected = program.evaluate(&frame, &mut EvaluationState::default()).unwrap().as_f32().unwrap();

        assert!(shader.uniforms.len() < frame.variables.len());
        assert_eq!(output.read_value().unwrap()[0].to_bits(), expected.to_bits());
    }
}

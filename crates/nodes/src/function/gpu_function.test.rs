use super::*;

#[test]
fn fused_pixel_products_flush_subnormal_interpolation_operands() {
    let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
    let weight = graph.add("swizzle1", &[graph.output.unwrap()], Some(Value::Int(0)));
    let start = graph.add_constant(Value::Float(f32::MIN_POSITIVE));
    let end = graph.add_constant(Value::Float(-f32::MIN_POSITIVE));
    let factor = graph.add("lerp", &[start, end, weight], None);
    let gain = graph.add_constant(Value::Float(f32::MIN_POSITIVE.recip()));
    let product = graph.add("mul", &[factor, gain], None);
    let zero = graph.add_constant(Value::Float(0.0));
    graph.output = Some(graph.add("add", &[product, zero], None));
    let frame = EvaluationContext {
        scope: FunctionScope::PixelProcessor,
        position: [0.25; 2],
        size: [2.0; 2],
        images: &[],
        image_formats: &[],
        tile: true,
        variables: &BTreeMap::new(),
    };

    let expected = crate::function::compile(&graph, 0).unwrap().evaluate_pixel(&frame, &mut Default::default()).unwrap();
    let shader = compile_gpu_function(&graph, 0, &[], &frame, &[], &BTreeMap::new(), Some(false)).unwrap();

    assert_eq!(expected, Value::Float(0.0));
    assert_ne!((f32::MIN_POSITIVE * 0.5) * f32::MIN_POSITIVE.recip(), 0.0);
    let fused = shader.source.lines().find(|line| line.contains("value_flush1(pixel_fma1(")).unwrap();
    assert_eq!(fused.matches("value_flush1(").count(), 4, "{fused}");
}

#[test]
fn fused_pixel_calls_reuse_code_and_recheck_linked_bodies_and_bindings() {
    use materialcraft_core::{GraphInstance, GraphPort};

    let graph = |bias, numerator, argument: &str| {
        let mut unit = FunctionGraph::input(argument, ValueType::Float3);
        let vector = unit.output.unwrap();
        let squared = unit.add("dot", &[vector, vector], None);
        let length = unit.add("sqrt", &[squared], None);
        let gain = unit.add_constant(Value::Float(numerator));
        let ratio = unit.add("div", &[gain, length], None);
        unit.output = Some(unit.add("mulscalar", &[vector, ratio], None));

        let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
        let scale = graph.add_constant(Value::Float(0.5));
        let position = graph.add("mulscalar", &[graph.output.unwrap(), scale], None);
        let offset = graph.add_constant(Value::Float2([bias; 2]));
        let uv = graph.add("add", &[position, offset], None);
        let sample = graph.add("samplecol", &[uv], Some(Value::Int2([0, 1])));
        let rgb = graph.add("swizzle3", &[sample], None);
        graph.output = Some(graph.add("instance", &[rgb], None));
        let node = graph.nodes.last_mut().unwrap();
        node.instance = Some(GraphInstance {
            graph: "Direction".into(),
            package: String::new(),
            label: String::new(),
            inputs: vec![GraphPort { identifier: argument.into(), type_code: ValueType::Float3 as u32 }],
            outputs: Vec::new(),
            defaults: BTreeMap::from([(argument.into(), Value::Float3([0.0; 3]))]),
        });
        node.source = Some(Ok(Arc::new(unit)));
        graph
    };
    let lower = |graph: &FunctionGraph, size, format| {
        let frame = EvaluationContext {
            scope: FunctionScope::PixelProcessor,
            position: [0.0; 2],
            size: [8.0; 2],
            images: &[],
            image_formats: &[format],
            tile: true,
            variables: &BTreeMap::new(),
        };
        compile_gpu_function(graph, 0, &[], &frame, &[Some((size, Kind::Color))], &BTreeMap::new(), Some(true))
    };

    let first = lower(&graph(0.25, 1.0, "v"), [16, 8], OutputFormat::U16).unwrap();
    let edited = lower(&graph(0.75, 1.0, "v"), [16, 8], OutputFormat::U16).unwrap();
    let before = COMPILES.with(std::cell::Cell::get);
    let restored = lower(&graph(0.25, 1.0, "v"), [32, 16], OutputFormat::U8).unwrap();

    assert_eq!(before, COMPILES.with(std::cell::Cell::get));
    assert_eq!(restored.source, first.source);
    assert!(edited.uniforms.iter().any(|v| v[..2] == [0.75; 2]));
    assert!(restored.uniforms.iter().any(|v| v[..2] == [0.25; 2]));
    assert!(restored.uniforms.iter().any(|v| v[..2] == [32.0, 16.0]));
    assert!(lower(&graph(0.25, 1.0, "v"), [32, 16], OutputFormat::F32).is_none());
    assert!(lower(&graph(0.25, 2.0, "v"), [32, 16], OutputFormat::U8).is_none());

    // The linked getter now reads the graph's physical size independently of the sampled RGB
    assert!(lower(&graph(0.25, 1.0, "$physicalsize"), [32, 16], OutputFormat::U8).is_none());
}

#[test]
fn pixel_cell_offsets_recheck_the_spacing_and_axes_before_bounding_interpolation() {
    let frame = EvaluationContext {
        scope: FunctionScope::PixelProcessor,
        position: [0.0625, 0.9375],
        size: [8.0; 2],
        images: &[],
        image_formats: &[],
        tile: true,
        variables: &BTreeMap::new(),
    };
    let bound = |step, axes: [i32; 2]| {
        let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
        let position = graph.output.unwrap();
        let scale = graph.add_constant(Value::Float(8.0));
        let scaled = graph.add("mulscalar", &[position, scale], None);
        let unit = graph.add_constant(Value::Float(step));
        let corner = axes.map(|axis| {
            let lane = graph.add("swizzle1", &[scaled], Some(Value::Int(axis)));
            let floor = graph.add("floor", &[lane], None);
            let lower = graph.add("mul", &[floor, unit], None);
            graph.add("add", &[lower, unit], None)
        });
        let packed = graph.add("vector2", &corner, None);
        graph.output = Some(graph.add("sub", &[position, packed], None));

        let program = crate::function::compile(&graph, 0).unwrap();
        let shader = compile_gpu_function(&graph, 0, &[], &frame, &[], &BTreeMap::new(), Some(true)).unwrap();
        let expected = program.evaluate_pixel(&frame, &mut Default::default()).unwrap();

        assert!(value_type::floats(&expected).unwrap().iter().all(|v| v.abs() <= shader.magnitude));
        shader.magnitude
    };

    let cell = bound(0.125, [0, 1]);

    assert!(cell < bound(0.125, [1, 0]));
    assert!(cell < bound(0.25, [0, 1]));
}

#[test]
fn gpu_lowering_declines_lossy_comparisons_even_after_caching() {
    let mut graph = FunctionGraph::input("amount", ValueType::Float);
    let amount = graph.output.unwrap();
    let half = graph.add_constant(Value::Float(0.5));
    let scaled = graph.add("mul", &[amount, half], None);
    let zero = graph.add_constant(Value::Float(0.0));
    let positive = graph.add("gt", &[scaled, zero], None);
    graph.output = Some(graph.add("ifelse", &[positive, half, zero], None));
    let lower = |scope, value, fixed: &[String]| {
        let frame = EvaluationContext {
            scope,
            position: [0.5; 2],
            size: [8.0; 2],
            images: &[],
            image_formats: &[],
            tile: true,
            variables: &BTreeMap::from([("amount".into(), Value::Float(value))]),
        };
        let color = (scope == FunctionScope::PixelProcessor).then_some(false);
        compile_gpu_function(&graph, 0, fixed, &frame, &[], &BTreeMap::new(), color)
    };

    for scope in [FunctionScope::Node, FunctionScope::ValueProcessor, FunctionScope::PixelProcessor] {
        assert!(lower(scope, 1.0, &[]).is_some());
        assert!(lower(scope, f32::NAN, &[]).is_none());
        assert!(lower(scope, f32::from_bits(1), &[]).is_none());

        // At runtime the product flushes to zero. A folded product stays positive
        assert!(lower(scope, f32::MIN_POSITIVE, &[]).is_some());
        assert!(lower(scope, f32::MIN_POSITIVE, &["amount".into()]).is_none(), "{scope:?}");
    }
}

#[test]
fn sampled_rounding_expands_magnitude_and_rejects_folded_underflow() {
    for (op, factor) in [("floor", -0.5), ("ceil", 0.5)] {
        let mut graph = FunctionGraph::constant(Value::Float2([0.5; 2]));
        let sample = graph.add("samplelum", &[graph.output.unwrap()], Some(Value::Int2([0, 1])));
        let scale = graph.add_constant(Value::Float(factor));
        let scaled = graph.add("mul", &[sample, scale], None);
        graph.output = Some(graph.add(op, &[scaled], None));
        let frame = EvaluationContext {
            scope: FunctionScope::ValueProcessor,
            position: [0.0; 2],
            size: [8.0; 2],
            images: &[],
            image_formats: &[OutputFormat::U16],
            tile: true,
            variables: &BTreeMap::new(),
        };
        let lower = |graph: &FunctionGraph| compile_gpu_function(graph, 0, &[], &frame, &[Some(([8, 8], Kind::Gray))], &BTreeMap::new(), None);

        let rounded = lower(&graph).unwrap();
        let expected = if op == "floor" { factor.floor() } else { factor.ceil() };
        assert!(rounded.magnitude >= expected.abs());

        let small = graph.add_constant(Value::Float(f32::MIN_POSITIVE));
        let product = graph.add("mul", &[small, scale], None);
        graph.output = Some(graph.add(op, &[product], None));
        assert!(lower(&graph).is_none());
    }
}

#[test]
fn a_later_argument_fills_unused_lanes_without_overwriting_sampler_settings() {
    let mut graph = FunctionGraph::constant(Value::Float2([0.25, 0.5]));
    let sample = graph.add("samplelum", &[graph.output.unwrap()], None);
    graph.output = Some(sample);
    let lower = |graph: &FunctionGraph, divisor| {
        let frame = EvaluationContext {
            scope: FunctionScope::ValueProcessor,
            position: [0.0; 2],
            size: [8.0; 2],
            images: &[],
            image_formats: &[OutputFormat::U16],
            tile: true,
            variables: &BTreeMap::from([("scale".into(), Value::Float(divisor))]),
        };
        compile_gpu_function(graph, 0, &[], &frame, &[Some(([8, 8], Kind::Gray))], &BTreeMap::new(), None)
    };

    let original = lower(&graph, 1.0).unwrap();
    let divisor = graph.add("get_float1", &[], Some(Value::Text("scale".into())));
    graph.output = Some(graph.add("div", &[sample, divisor], None));
    let scaled = lower(&graph, 0.5).unwrap();

    assert_eq!(scaled.uniforms.len(), original.uniforms.len());
    assert_eq!(scaled.uniforms[1..], original.uniforms[1..]);
    assert!(scaled.magnitude > original.magnitude);
    assert!(lower(&graph, 0.0).is_none());
}

#[test]
fn cached_sampled_division_rechecks_every_denominator_component() {
    let mut graph = FunctionGraph::input("scale", ValueType::Float2);
    let scale = graph.output.unwrap();
    let uv = graph.add_constant(Value::Float2([0.5; 2]));
    let a = graph.add("samplelum", &[uv], Some(Value::Int2([0, 0])));
    let b = graph.add("samplelum", &[uv], Some(Value::Int2([1, 0])));
    let pair = graph.add("vector2", &[a, b], None);
    graph.output = Some(graph.add("div", &[pair, scale], None));
    let lower = |scale| {
        let frame = EvaluationContext {
            scope: FunctionScope::ValueProcessor,
            position: [0.0; 2],
            size: [8.0; 2],
            images: &[],
            image_formats: &[OutputFormat::U16; 2],
            tile: true,
            variables: &BTreeMap::from([("scale".into(), Value::Float2(scale))]),
        };
        compile_gpu_function(&graph, 0, &[], &frame, &[Some(([8, 8], Kind::Gray)); 2], &BTreeMap::new(), None)
    };

    let first = lower([7.0; 2]).unwrap();
    let smaller = lower([7.0, -0.5]).unwrap();

    assert_eq!(first.source, smaller.source);
    assert!(smaller.magnitude > first.magnitude);
    assert!(lower([7.0, 0.0]).is_none());
    assert!(lower([0.0, 7.0]).is_none());
}

#[test]
fn alternating_functions_reuse_source_with_current_image_and_value_bindings() {
    let mut graph = FunctionGraph::input("position", ValueType::Float2);
    let sample = graph.add("samplelum", &[graph.output.unwrap()], Some(Value::Int2([0, 1])));
    let gain = graph.add("get_float1", &[], Some(Value::Text("gain".into())));
    graph.output = Some(graph.add("mul", &[sample, gain], None));
    let cook = |size, kind, format, uv, gain| {
        let frame = EvaluationContext {
            scope: FunctionScope::ValueProcessor,
            position: [0.0; 2],
            size: [1.0; 2],
            images: &[],
            image_formats: &[format],
            tile: true,
            variables: &BTreeMap::from([("position".into(), Value::Float2(uv))]),
        };
        let resident = BTreeMap::from([("gain", (ValueType::Float, gain))]);
        compile_gpu_function(&graph, 0, &[], &frame, &[Some((size, kind))], &resident, None)
    };

    let first = cook([8, 4], Kind::Gray, OutputFormat::U8, [0.25; 2], 0.25).unwrap();
    let alternate = cook([8, 4], Kind::Color, OutputFormat::U8, [0.25; 2], 0.25).unwrap();
    assert_ne!(first.source, alternate.source);
    let before = COMPILES.with(std::cell::Cell::get);
    let next = cook([16, 8], Kind::Gray, OutputFormat::U16, [0.5; 2], 0.5).unwrap();

    assert_eq!(before, COMPILES.with(std::cell::Cell::get));
    assert_eq!(next.source, first.source);
    assert!(next.bindings == first.bindings);
    assert!(next.magnitude > first.magnitude);
    assert!(next.uniforms.iter().any(|v| v[..2] == [16.0, 8.0]));
    assert!(next.uniforms.iter().any(|v| v[..2] == [0.5; 2]));
    assert!(next.uniforms.iter().any(|v| v[0] == 65535.0));
    assert!(cook([17, 8], Kind::Gray, OutputFormat::U8, [0.5; 2], 0.5).is_none());
    assert!(cook([16, 8], Kind::Gray, OutputFormat::U8, [f32::MAX; 2], 0.5).is_none());
    assert!(cook([16, 8], Kind::Gray, OutputFormat::U8, [0.5; 2], f32::MAX).is_none());
}

#[test]
fn renamed_parameters_share_code_but_rebind_values_in_each_scope() {
    for scope in [FunctionScope::Node, FunctionScope::ValueProcessor, FunctionScope::PixelProcessor] {
        let lower = |name: &str, value| {
            let mut graph = FunctionGraph::input(name, ValueType::Float);
            let bias = graph.add_constant(Value::Float(0.125));
            graph.output = Some(graph.add("add", &[graph.output.unwrap(), bias], None));
            let frame = EvaluationContext {
                scope,
                position: [0.0; 2],
                size: [16.0; 2],
                images: &[],
                image_formats: &[],
                tile: true,
                variables: &BTreeMap::from([(name.into(), Value::Float(value))]),
            };
            if scope == FunctionScope::Node {
                gpu_parameter(&super::super::compile(&graph, 0).unwrap(), &frame)
            } else {
                let color = (scope == FunctionScope::PixelProcessor).then_some(false);
                compile_gpu_function(&graph, 0, &[], &frame, &[], &BTreeMap::new(), color)
            }
        };
        let first = lower("left", 0.25).unwrap();
        let second = lower("right", 0.75).unwrap();

        assert!(Arc::ptr_eq(&first.source, &second.source), "{scope:?}");
        assert_ne!(first.uniforms, second.uniforms);
        assert!(second.magnitude > first.magnitude);
        assert!(lower("third", f32::INFINITY).is_none());
    }
}

#[test]
fn resident_values_rebind_by_first_use_and_preserve_distinct_ports() {
    let lower = |left: &str, right: &str| {
        let mut graph = FunctionGraph::input(left, ValueType::Float);
        let other = graph.add("get_float1", &[], Some(Value::Text(right.into())));
        graph.output = Some(graph.add("sub", &[graph.output.unwrap(), other], None));
        let frame = EvaluationContext {
            scope: FunctionScope::ValueProcessor,
            position: [0.0; 2],
            size: [16.0; 2],
            images: &[],
            image_formats: &[],
            tile: true,
            variables: &BTreeMap::new(),
        };
        let resident = BTreeMap::from([(left, (ValueType::Float, 1.0)), (right, (ValueType::Float, 0.75))]);
        compile_gpu_function(&graph, 0, &[], &frame, &[], &resident, None).unwrap()
    };

    let first = lower("a", "b");
    let reverse = lower("y", "x");
    let shared = lower("a", "a");

    assert!(Arc::ptr_eq(&first.source, &reverse.source));
    assert!(reverse.bindings == ["y", "x"].map(|name| GpuFunctionBinding::Value(name.into())));
    assert!(shared.bindings.len() < reverse.bindings.len());
    assert_ne!(shared.source, reverse.source);
}

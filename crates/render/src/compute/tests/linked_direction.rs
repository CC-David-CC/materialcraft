use super::*;
use materialcraft_core::{FunctionGraph, GraphInstance, GraphPort, Value, ValueType};
use materialcraft_nodes::function::{EvaluationContext, EvaluationState, FunctionScope, GpuFunctionOutput, compile_with_literal_inputs, gpu_parameter};

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn linked_direction_preserves_uniform_math_and_rejects_missing_divisor_lanes() {
    let mut body = FunctionGraph::input("phase", ValueType::Float);
    let phase = body.output.unwrap();
    let x = body.add("cos", &[phase], None);
    let y = body.add("sin", &[phase], None);
    body.output = Some(body.add("vector2", &[x, y], None));
    let mut graph = FunctionGraph::input("turn", ValueType::Float);
    let turn = graph.output.unwrap();
    let vector = graph.add("instance", &[turn], None);
    let node = graph.nodes.last_mut().unwrap();
    node.instance = Some(GraphInstance {
        graph: "Direction".into(),
        package: String::new(),
        label: String::new(),
        inputs: vec![GraphPort { identifier: "phase".into(), type_code: ValueType::Float as u32 }],
        outputs: Vec::new(),
        defaults: BTreeMap::from([("phase".into(), Value::Float(0.0))]),
    });
    node.source = Some(Ok(Arc::new(body)));
    let angle = graph.add("atan2", &[vector], None);
    let divisor = graph.add_constant(Value::Float(std::f32::consts::TAU));
    graph.output = Some(graph.add("div", &[angle, divisor], None));
    let program = compile_with_literal_inputs(&graph, 0, &[]).unwrap();

    let absent = graph.add("swizzle1", &[divisor], Some(Value::Int(1)));
    graph.output = Some(graph.add("div", &[angle, absent], None));
    let invalid = compile_with_literal_inputs(&graph, 0, &[]).unwrap();
    let executor = NativeFilters::new(true, None);
    for angle in [-4.3, -0.5, 0.0, 0.125, 1.0, 9.5] {
        let variables = BTreeMap::from([("turn".into(), Value::Float(angle))]);
        let frame = EvaluationContext {
            scope: FunctionScope::Node,
            position: [0.5; 2],
            size: [256.0; 2],
            images: &[],
            image_formats: &[],
            tile: true,
            variables: &variables,
        };
        assert!(gpu_parameter(&invalid, &frame).is_none());
        let Value::Float(expected) = program.evaluate(&frame, &mut EvaluationState::default()).unwrap() else { panic!("expected scalar") };
        let shader = gpu_parameter(&program, &frame).unwrap();
        let (plane, stats) = executor.gpu_function(&shader, &[], GpuFunctionOutput::Value, None).unwrap();
        assert_eq!(stats.readback_bytes, 0);
        assert_eq!(plane.read_value().unwrap()[0].to_bits(), expected.to_bits(), "phase {angle}");
    }
}

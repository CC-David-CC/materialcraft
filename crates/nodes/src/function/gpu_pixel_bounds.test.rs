use super::super::{EvaluationContext, FunctionGraph, FunctionScope, Value, ValueType, compile_gpu_function, gpu_value_calls};
use crate::function::compile;
use materialcraft_core::{GraphInstance, GraphPort};
use std::{collections::BTreeMap, sync::Arc};

fn frame(variables: &BTreeMap<String, Value>) -> EvaluationContext<'_> {
    EvaluationContext { scope: FunctionScope::PixelProcessor, position: [0.5, 0.25], size: [8.0; 2], images: &[], image_formats: &[], tile: true, variables }
}

#[test]
fn a_returned_scalar_product_keeps_its_unrounded_factors_across_a_call() {
    let mut product = FunctionGraph::input("x", ValueType::Float);
    let gain = product.add_constant(Value::Float(2.0 - 2.0 * f32::EPSILON));
    product.output = Some(product.add("mul", &[product.output.unwrap(), gain], None));
    let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
    let x = graph.add("swizzle1", &[graph.output.unwrap()], Some(Value::Int(0)));
    let scaled = graph.add("instance", &[x], None);
    let node = graph.nodes.last_mut().unwrap();
    node.instance = Some(GraphInstance {
        graph: "Scale".into(),
        package: String::new(),
        label: String::new(),
        inputs: vec![GraphPort { identifier: "x".into(), type_code: ValueType::Float as u32 }],
        outputs: Vec::new(),
        defaults: BTreeMap::from([("x".into(), Value::Float(0.0))]),
    });
    node.source = Some(Ok(Arc::new(product)));
    let one = graph.add_constant(Value::Float(1.0));
    graph.output = Some(graph.add("sub", &[one, scaled], None));

    let variables = BTreeMap::new();
    let mut context = frame(&variables);
    context.position[0] = 0.5 + 0.5 * f32::EPSILON;
    let program = compile(&graph, 0).unwrap();
    let expected = program.evaluate_pixel(&context, &mut Default::default()).unwrap();
    let flat = gpu_value_calls::expand_pixel(&program, &context).unwrap();

    // A separately rounded multiply would cancel the entire residual
    assert_ne!(expected, Value::Float(0.0));
    assert_eq!(flat.evaluate_pixel(&context, &mut Default::default()).unwrap(), expected);
    assert!(compile_gpu_function(&graph, 0, &[], &context, &[], &BTreeMap::new(), Some(false)).is_some());
}

#[test]
fn lattice_normalization_rechecks_whether_the_denominator_can_reach_zero() {
    let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
    let pos = graph.output.unwrap();
    let u = graph.add("swizzle1", &[pos], Some(Value::Int(0)));
    let v = graph.add("swizzle1", &[pos], Some(Value::Int(1)));
    let shift = graph.add("floor", &[v], None);
    let scale = graph.add_constant(Value::Float(49.0 * 16.0));
    let scaled = graph.add("mul", &[u, scale], None);
    let period = graph.add_constant(Value::Float(49.0));
    let reciprocal = graph.add_constant(Value::Float(1.0 / 49.0));
    let quotient = graph.add("mul", &[scaled, reciprocal], None);
    let cycles = graph.add("floor", &[quotient], None);
    let wrapped = graph.add("mul", &[cycles, period], None);
    let remainder = graph.add("sub", &[scaled, wrapped], None);
    let cell = graph.add("floor", &[remainder], None);
    let step = graph.add_constant(Value::Float(2.0 / 7.0));
    let offset = graph.add_constant(Value::Float(13.0 / 14.0));
    let lattice = graph.add("mul", &[cell, step], None);
    let value = graph.add("sub", &[lattice, offset], None);
    let x = graph.add("add", &[shift, value], None);
    let xx = graph.add("mul", &[x, x], None);
    let yy = graph.add("mul", &[shift, shift], None);
    let zz = graph.add("mul", &[cell, cell], None);
    let xy = graph.add("add", &[xx, yy], None);
    let sum = graph.add("add", &[xy, zz], None);
    let length = graph.add("sqrt", &[sum], None);
    let one = graph.add_constant(Value::Float(1.0));
    let inverse = graph.add("div", &[one, length], None);
    graph.output = Some(graph.add("mul", &[inverse, x], None));

    let lower = |graph: &FunctionGraph| compile_gpu_function(graph, 0, &[], &frame(&BTreeMap::new()), &[], &BTreeMap::new(), Some(false));
    assert!(lower(&graph).is_some());

    // A different reciprocal no longer bounds the cells by one period
    let mut unbounded = graph.clone();
    unbounded.nodes.iter_mut().find(|node| node.id == reciprocal).unwrap().value = Some(Value::Float(0.5));
    assert!(lower(&unbounded).is_none());

    graph.nodes.iter_mut().find(|node| node.id == offset).unwrap().value = Some(Value::Float(0.0));
    assert!(lower(&graph).is_none());
}

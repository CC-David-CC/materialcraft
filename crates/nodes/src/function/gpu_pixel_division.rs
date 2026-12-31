//! Specialize uniform pixel divisors using the CPU's reciprocal rounding.

use super::{ValueType, gpu_pixel::constant, lanes, value_type};
use crate::function::{definition, instruction::Instruction, reciprocal};

pub(super) fn specialize(op: &mut Instruction, output: &mut Vec<Instruction>) -> Option<()> {
    let [numerator, index] = op.inputs.as_mut_slice() else { return None };
    let divisor = output.get(*index)?;
    let Some(value) = constant(divisor) else { return Some(()) };
    if op.literal || divisor.type_code != op.type_code || output.get(*numerator)?.type_code != op.type_code {
        return None;
    }

    // A cook can resolve a runtime input without making it a literal in the CPU program
    let width = lanes(ValueType::from_code(op.type_code)?)?;
    let mut values = value_type::floats(value).ok()?;
    let factors = values.get_mut(..width)?;
    for lane in factors.iter_mut() {
        if !lane.is_normal() {
            return None;
        }

        *lane = reciprocal::divide_by(1.0, *lane, op.literal_divisor);
        if !lane.is_normal() {
            return None;
        }
    }

    let value = value_type::float_value(factors).ok()?;
    let factor = Instruction::new(divisor.id, divisor.definition, Vec::new(), Some(value), divisor.type_code);
    *index = output.len();
    op.definition = definition("mul")?;
    op.literal_divisor = false;
    output.push(factor);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::super::{EvaluationContext, FunctionGraph, FunctionScope, Program, Value, ValueType, compile_gpu_function, gpu_value_calls::expand_pixel};
    use crate::function::compile_with_literal_inputs;
    use materialcraft_core::{GraphInstance, GraphPort};
    use std::{collections::BTreeMap, sync::Arc};

    fn lower(graph: &FunctionGraph, position: [f32; 2], fixed: &[String], variables: &BTreeMap<String, Value>) -> Option<Value> {
        let frame =
            EvaluationContext { scope: FunctionScope::PixelProcessor, position, size: [8.0; 2], images: &[], image_formats: &[], tile: true, variables };

        compile_gpu_function(graph, 0, fixed, &frame, &[], &BTreeMap::new(), Some(true))?;
        let program = compile_with_literal_inputs(graph, 0, fixed).unwrap();
        let flat = expand_pixel(&program, &frame).unwrap();
        let evaluate = |p: &Program| p.evaluate_pixel(&frame, &mut Default::default()).unwrap();
        let result = evaluate(&flat);

        assert_eq!(result, evaluate(&program));
        Some(result)
    }

    #[test]
    fn uniform_vector_divisors_keep_literal_and_runtime_rounding_distinct() {
        let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
        let period = graph.add_constant(Value::Float2([1.0; 2]));
        let position = graph.add("mod", &[graph.output.unwrap(), period], None);
        let divisor = graph.add("get_float2", &[], Some(Value::Text("extent".into())));
        graph.output = Some(graph.add("div", &[position, divisor], None));

        let check = |fixed: &[String], extent| lower(&graph, [0.5, 0.375], fixed, &BTreeMap::from([("extent".into(), Value::Float2(extent))]));
        let extent = [255.0, -8.0];
        let fixed = ["extent".into()];

        assert_ne!(check(&[], extent).unwrap(), check(&fixed, extent).unwrap());
        assert!(check(&[], [1.0, 0.0]).is_none());
        assert!(check(&fixed, [f32::MAX, 1.0]).is_none());
    }

    #[test]
    fn subtraction_keeps_each_quotient_fused_across_a_vector_call() {
        let [u, v] = [0.75, 0.375];
        let rounded = [u * 13.0_f32.recip(), v * 7.0_f32.recip(), u * 5.0_f32.recip()];
        let mut body = FunctionGraph::input("position", ValueType::Float2);
        let uv = body.output.unwrap();
        let [x, y] = [0, 1].map(|axis| body.add("swizzle1", &[uv], Some(Value::Int(axis))));
        let [a, b, c] = [(x, 13.0), (y, 7.0), (x, 5.0)].map(|(numerator, divisor)| {
            let size = body.add_constant(Value::Float(divisor));
            body.add("div", &[numerator, size], None)
        });
        let pair = body.add("vector2", &[a, b], None);

        let check = |last| {
            let mut body = body.clone();
            body.output = Some(body.add("vector3", &[pair, last], None));
            let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
            let call = graph.add("instance", &[graph.output.unwrap()], None);
            let node = graph.nodes.last_mut().unwrap();
            node.instance = Some(GraphInstance {
                graph: "Coordinates".into(),
                label: String::new(),
                package: String::new(),
                inputs: vec![GraphPort { identifier: "position".into(), type_code: ValueType::Float2 as u32 }],
                outputs: Vec::new(),
                defaults: BTreeMap::from([("position".into(), Value::Float2([0.0; 2]))]),
            });
            node.source = Some(Ok(Arc::new(body)));
            let addend = graph.add_constant(Value::Float3(rounded));
            graph.output = Some(graph.add("sub", &[addend, call], None));
            lower(&graph, [u, v], &[], &BTreeMap::new())
        };

        // Rounding the products before subtraction would cancel all three components
        assert_ne!(check(c).unwrap(), Value::Float3([0.0; 3]));
        assert!(check(x).is_none());
    }
}

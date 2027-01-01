//! Specialize pure pixel programs with the resolved inputs of this cook.
use super::{EvaluationContext, Value, ValueType, gpu_pixel::constant, value_type};
use crate::function::{EvaluationState, compile, instruction::Instruction, operation};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct GpuPixelExpansion {
    pub(super) eager: BTreeMap<usize, Vec<usize>>,
    pub(super) unsupported: BTreeSet<usize>,
}

impl GpuPixelExpansion {
    // A uniform result can still depend on a call whose arguments must run
    fn retain_arguments(&mut self, result: usize, inputs: &[usize]) {
        for &input in inputs {
            if self.eager.contains_key(&input) {
                self.eager.entry(result).or_default().push(input);
            }
        }
    }

    pub(super) fn append(&mut self, mut op: Instruction, output: &mut Vec<Instruction>, frame: &EvaluationContext<'_>) -> Option<usize> {
        let id = op.definition.id;
        if id == "ifelse" {
            let &[condition, yes, no] = op.inputs.as_slice() else { return None };
            if let Some(Value::Bool(test)) = constant(output.get(condition)?) {
                let selected = if *test { yes } else { no };
                self.retain_arguments(selected, &[condition]);
                return Some(selected);
            }
        } else if !matches!(id, "samplelum" | "samplecol") && !matches!(&op.value, Some(Value::Text(name)) if name == "$pos") {
            let inputs = op.pixel_product_sum.as_ref().map_or(&op.inputs, |product| &product.inputs);
            if let Some(args) = inputs.iter().map(|&i| constant(output.get(i)?).cloned()).collect::<Option<Vec<_>>>() {
                let value = if let Some(product) = &op.pixel_product_sum {
                    product.evaluate(&args, id == "sub", &EvaluationState::default()).ok()?
                } else {
                    operation::evaluate(&op, &args, &mut BTreeMap::new(), &mut Default::default(), frame, None, None).ok()?
                };
                let kind = ValueType::of(&value)?;
                if kind as u32 != op.type_code || kind == ValueType::String {
                    return None;
                }

                self.retain_arguments(output.len(), &op.inputs);
                let definition = compile::constant_definition(kind).ok()?;
                op = Instruction::new(op.id, definition, Vec::new(), Some(value), op.type_code);
            } else if id == "div" {
                let divisor = *op.inputs.get(1)?;
                super::gpu_pixel_division::specialize(&mut op, output)?;
                self.retain_arguments(output.len(), &[divisor]);
            }
        }
        output.push(op);
        Some(output.len() - 1)
    }

    // Remove uniform work and skipped branches, and bind repeated vector constants just once
    pub(super) fn compact(&self, instructions: &mut Vec<Instruction>, output: usize) -> Option<usize> {
        let mut live = vec![false; instructions.len()];
        let mut pending = vec![output];
        while let Some(index) = pending.pop() {
            let seen = live.get_mut(index)?;
            if *seen {
                continue;
            }

            if self.unsupported.contains(&index) {
                return None;
            }

            *seen = true;
            let op = instructions.get(index)?;
            pending.extend(&op.inputs);
            if let Some(product) = &op.pixel_product_sum {
                pending.extend(&product.inputs);
            }
            if let Some(arguments) = self.eager.get(&index) {
                pending.extend(arguments);
            }
        }

        let mut registers = Vec::with_capacity(instructions.len());
        let mut uniforms = BTreeMap::new();
        for (index, mut op) in std::mem::take(instructions).into_iter().enumerate() {
            if !live[index] {
                registers.push(usize::MAX);
                continue;
            }

            if let Some(value) = constant(&op)
                && let Ok(vector) = value_type::floats(value)
            {
                let key = (op.type_code, vector.map(f32::to_bits));
                if let Some(&existing) = uniforms.get(&key) {
                    registers.push(existing);
                    continue;
                }

                uniforms.insert(key, instructions.len());
            }
            for input in &mut op.inputs {
                *input = *registers.get(*input)?;
            }
            if let Some(product) = &op.pixel_product_sum {
                op.pixel_product_sum = Some(product.remap(&registers)?);
            }
            registers.push(instructions.len());
            instructions.push(op);
        }
        registers.get(output).copied()
    }
}

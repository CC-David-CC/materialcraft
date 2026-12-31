//! Lower pure processor calls before computing the shader cache key. A changed
//! body changes the instruction stream even when the caller's ports stay fixed.
use super::gpu_pixel_expansion::GpuPixelExpansion;
use crate::function::{EvaluationContext, Program, ProgramCode, SystemVariable, instruction::Instruction};
use materialcraft_core::Value;
use std::{collections::BTreeMap, sync::Arc};

pub(super) fn expand(program: &Program) -> Option<Program> {
    // Keep the same expansion budget as the linked node property shader
    const MAX_OPS: usize = 256;
    flatten(program, MAX_OPS, None)
}

pub(super) fn expand_pixel(program: &Program, frame: &EvaluationContext<'_>) -> Option<Program> {
    // Multiple octaves of a sampled noise expand to thousands of operations before folding
    const MAX_PIXEL_OPS: usize = 16 * 1024;
    if !program.instructions.iter().any(|op| op.call.is_some() || op.definition.id == "mod") {
        return None;
    }

    flatten(program, MAX_PIXEL_OPS, Some(frame))
}

fn flatten(program: &Program, mut remaining: usize, pixel: Option<&EvaluationContext<'_>>) -> Option<Program> {
    let mut instructions = Vec::new();
    let mut expansion = GpuPixelExpansion::default();
    let output = append(program, &BTreeMap::new(), &mut instructions, &mut remaining, 0, pixel, &mut expansion)?;
    let output = if pixel.is_some() { expansion.compact(&mut instructions, output)? } else { output };
    let code = ProgramCode {
        instructions,
        output,
        straight_line_steps: program.straight_line_steps,
        processor_branches: BTreeMap::new(),
        pattern_branches: BTreeMap::new(),
        pattern_components: BTreeMap::new(),
        sequence_prefixes: Vec::new(),
        loop_sums: BTreeMap::new(),
    };
    Some(Program { code: Arc::new(code), seed: program.seed, source_ids: None })
}

fn append(
    code: &ProgramCode,
    arguments: &BTreeMap<&str, usize>,
    output: &mut Vec<Instruction>,
    remaining: &mut usize,
    depth: usize,
    pixel: Option<&EvaluationContext<'_>>,
    expansion: &mut GpuPixelExpansion,
) -> Option<usize> {
    const MAX_DEPTH: usize = 8;
    if depth > MAX_DEPTH {
        return None;
    }

    // Pattern planning may append channel projections beyond the value output
    let body = code.instructions.get(..=code.output)?;
    *remaining = remaining.checked_sub(body.len())?;
    let mut registers = Vec::with_capacity(body.len());
    for op in body {
        let id = op.definition.id;
        if !op.control_registers.is_empty()
            || pixel.is_some() && (op.reciprocal_factor.is_some() || op.pixel_interval.is_some() || op.call.is_some() && op.pixel_product_sum.is_some())
            || matches!(id, "set" | "rand" | "while" | "sequence" | "isdefined")
            || matches!(op.value, Some(Value::Function(_) | Value::PatternGraph(_) | Value::Gradient(_) | Value::Curve(_)))
        {
            return None;
        }

        let inputs = op.inputs.iter().map(|&i| registers.get(i).copied()).collect::<Option<Vec<usize>>>()?;
        let register = if let Some(call) = &op.call {
            if call.exports || call.inputs.len() != inputs.len() {
                return None;
            }

            let locals = call.inputs.iter().map(String::as_str).zip(inputs.iter().copied()).collect();
            let result = append(&call.program, &locals, output, remaining, depth + 1, pixel, expansion)?;
            if pixel.is_some() {
                // Even an unused argument can fail a cast at particular pixels
                expansion.eager.entry(result).or_default().extend(inputs);
            }
            result
        } else if depth > 0 && id.starts_with("get_") {
            // A free name or an unwired default needs the evaluator's call frame
            let Some(Value::Text(name)) = &op.value else { return None };
            if SystemVariable::named(name).is_some() {
                return None;
            }

            *arguments.get(name.as_str())?
        } else {
            let mut instruction = Instruction::new(op.id, op.definition, inputs, op.value.clone(), op.type_code);
            instruction.literal = op.literal;
            instruction.literal_divisor = op.literal_divisor;
            if let Some(frame) = pixel {
                let before = output.len();
                if let Some(product) = &op.pixel_product_sum {
                    instruction.pixel_product_sum = product.remap_pixel(&registers, output, op.type_code);
                    if instruction.pixel_product_sum.is_none() {
                        // A uniform switch can discard a branch that needs retained call state
                        expansion.unsupported.insert(output.len());
                    }
                }
                let result = if expansion.unsupported.contains(&output.len()) {
                    output.push(instruction);
                    output.len() - 1
                } else {
                    expansion.append(instruction, output, frame)?
                };

                // Count any extra instructions for specialized divisors or packed factors
                *remaining = remaining.checked_sub(output.len().saturating_sub(before + 1))?;
                result
            } else {
                output.push(instruction);
                output.len() - 1
            }
        };
        if output.get(register)?.type_code != op.type_code {
            return None;
        }

        registers.push(register);
    }
    registers.get(code.output).copied()
}

#[cfg(test)]
#[path = "gpu_value_calls.test.rs"]
mod tests;

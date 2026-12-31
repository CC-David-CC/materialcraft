//! Runtime powers expressed as a guarded logarithm and exponential.
use super::{Program, Value, gpu_pixel::constant};
use crate::function::instruction::Instruction;

// A non-positive input can produce a non-finite logarithm. Require the entire
// chain to be private to the positive branch, including after inlining
pub(super) fn check(program: &Program) -> Option<()> {
    let ops = &program.instructions;
    let mut users = vec![None; ops.len()];
    for (index, op) in ops.iter().enumerate() {
        let factors = op.pixel_product_sum.iter().flat_map(|sum| &sum.inputs);
        for &input in op.inputs.iter().chain(factors) {
            let user = users.get_mut(input)?;
            *user = Some(if user.is_some() { usize::MAX } else { index });
        }
    }
    *users.get_mut(program.output)? = None;
    let next = |index: usize, id| {
        let user = (*users.get(index)?)?;
        let op = ops.get(user)?;
        (op.definition.id == id && op.inputs.first() == Some(&index)).then_some(user)
    };
    for (index, op) in ops.iter().enumerate().filter(|(_, op)| op.definition.id == "log") {
        let &[input] = op.inputs.as_slice() else { return None };
        let scale = next(index, "mul")?;
        let exponent = next(scale, "mul")?;
        let power = next(exponent, "pow2")?;
        let select = ops.get((*users.get(power)?)?).filter(|op| op.definition.id == "ifelse")?;
        let &[test, zero, result] = select.inputs.as_slice() else { return None };
        let condition = ops.get(test)?;
        if result != power || constant(ops.get(zero)?) != Some(&Value::Float(0.0)) || condition.definition.id != "lreq" || condition.inputs != [input, zero] {
            return None;
        }
    }
    Some(())
}

// For positive multipliers the upper bound comes from the largest input,
// even when an arbitrarily small positive input has a very negative logarithm
pub(super) fn bound(ops: &[Instruction], op: &Instruction, bounds: &[f32]) -> Option<f32> {
    let multiplier = |index: usize| {
        let op = ops.get(index).filter(|op| op.definition.id == "mul")?;
        let &[input, factor] = op.inputs.as_slice() else { return None };
        let &Value::Float(value) = constant(ops.get(factor)?)? else { return None };
        (value.is_normal() && value > 0.0).then_some((input, value))
    };
    let (scaled, exponent) = multiplier(*op.inputs.first()?)?;
    let (logarithm, scale) = multiplier(scaled)?;
    let log = ops.get(logarithm).filter(|op| op.definition.id == "log")?;
    let maximum = bounds.get(*log.inputs.first()?)?.max(1.0);
    // Round the logarithm and exponent up to whole units and allow one
    // additional binary exponent for the fixed-point approximations
    let upper = (maximum.ln().ceil() + 1.0) * scale * exponent;
    (upper < 126.0).then(|| (upper.ceil() + 1.0).exp2())
}

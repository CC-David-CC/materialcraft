//! Bounds for scalar lattice arithmetic after inlining and uniform folding.
use super::{Value, ValueType};
use crate::function::instruction::Instruction;

fn operands<const N: usize>(ops: &[Instruction], index: usize, id: &str) -> Option<[usize; N]> {
    let op = ops.get(index)?;
    if op.definition.id != id || op.type_code != ValueType::Float as u32 {
        return None;
    }

    op.inputs.as_slice().try_into().ok()
}

fn scalar(ops: &[Instruction], index: usize) -> Option<f32> {
    let op = ops.get(index)?;
    let Some(Value::Float(value)) = op.value else { return None };
    (op.definition.id == "const_float1" && value.is_finite()).then_some(value)
}

// Bound x - floor(x * reciprocal(period)) * period without changing its rounding
pub(super) fn arithmetic(ops: &[Instruction], op: &Instruction, bounds: &[f32]) -> Option<f32> {
    if op.definition.id != "sub" || op.type_code != ValueType::Float as u32 {
        return None;
    }

    let &[x, product] = op.inputs.as_slice() else { return None };
    let [cell, period] = operands(ops, product, "mul")?;
    let [scaled] = operands(ops, cell, "floor")?;
    let [source, reciprocal] = operands(ops, scaled, "mul")?;
    let period = scalar(ops, period)?;
    let magnitude = *bounds.get(x)?;
    const EXACT_INTEGERS: f32 = (1 << f32::MANTISSA_DIGITS) as f32;
    if source != x || !(1.0..=EXACT_INTEGERS).contains(&period) || magnitude > EXACT_INTEGERS || scalar(ops, reciprocal)? != period.recip() {
        return None;
    }

    // Floor costs at most one period. Allow two epsilons per rounded reciprocal,
    // quotient, product and subtraction, including a product fused into the sum
    Some((period + 8.0 * f32::EPSILON * (magnitude + period)).next_up())
}

pub(super) fn integer(ops: &[Instruction], index: usize, depth: usize) -> bool {
    let Some(op) = ops.get(index) else { return false };
    if depth == 0 {
        return false;
    }

    let whole = |&input| integer(ops, input, depth - 1);
    match (op.definition.id, op.inputs.as_slice()) {
        ("const_float1", []) => scalar(ops, index).is_some_and(|v| v.fract() == 0.0),
        ("floor", [_]) => true,
        ("mod", [a, b]) => whole(a) && scalar(ops, *b).is_some_and(|v| v != 0.0 && v.fract() == 0.0),
        ("ifelse", [_, a, b]) | ("mul" | "add", [a, b]) => whole(a) && whole(b),
        _ => false,
    }
}

// A lattice component is formed as floor(v) * step - bias, then shifted by an integer
// Its distance to the nearest integer bounds its distance to zero after any such shift
fn minimum_component(ops: &[Instruction], index: usize, bounds: &[f32]) -> Option<f32> {
    let [shift, component] = operands(ops, index, "add")?;
    // A selected integer times an affine function of a floor needs four levels
    if !integer(ops, shift, 4) {
        return None;
    }

    let [product, bias] = operands(ops, component, "sub")?;
    let [cell, step] = operands(ops, product, "mul")?;
    let [_] = operands(ops, cell, "floor")?;
    let step = scalar(ops, step)?;
    let bias = scalar(ops, bias)?;
    let extent = bounds.get(cell)?.ceil();

    // Only enumerate small lattices during binding
    const MAX_CELL: f32 = 64.0;
    if !(0.0..=MAX_CELL).contains(&extent) {
        return None;
    }

    let extent = extent as i32;
    let mut distance = f32::INFINITY;
    for cell in -extent..=extent {
        // A product may round separately or contract with the subtraction
        let cell = cell as f32;
        for value in [cell.mul_add(step, -bias), cell * step - bias] {
            if !value.is_finite() {
                return None;
            }

            distance = distance.min((value - value.round()).abs());
        }
    }
    Some(distance)
}

/// A sum of squares cannot cancel the first square. Reject possible zeros and
/// underflow before bounding the reciprocal of the vector length.
pub(super) fn division(ops: &[Instruction], op: &Instruction, bounds: &[f32]) -> Option<f32> {
    let &[numerator, length] = op.inputs.as_slice() else { return None };
    let [sum] = operands(ops, length, "sqrt")?;
    let [xy, zz] = operands(ops, sum, "add")?;
    let [xx, yy] = operands(ops, xy, "add")?;
    let square = |index| {
        let [a, b] = operands(ops, index, "mul")?;
        (a == b).then_some(a)
    };
    let x = square(xx)?;
    square(yy)?;
    square(zz)?;

    // Leave a factor of two for rounding the component, squares, root and reciprocal
    let minimum = 0.5 * minimum_component(ops, x, bounds)?;
    if minimum * minimum < f32::MIN_POSITIVE {
        return None;
    }

    Some((*bounds.get(numerator)? / minimum).next_up())
}

#[cfg(test)]
#[path = "gpu_pixel_bounds.test.rs"]
mod tests;

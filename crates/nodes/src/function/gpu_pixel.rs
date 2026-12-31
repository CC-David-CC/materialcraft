//! Pixel arithmetic and conservative bounds for the shader compiler.
use super::{GpuBindingStep, Value, ValueType, lanes, value_type};
use crate::function::instruction::Instruction;

pub(super) fn constant(op: &Instruction) -> Option<&Value> {
    op.value.as_ref().filter(|_| op.definition.id.starts_with("const_"))
}

pub(super) fn expression(op: &Instruction, kind: ValueType, inputs: &[ValueType], read: impl Fn(usize) -> Option<String>) -> Option<(String, GpuBindingStep)> {
    if !op.literal && kind == ValueType::Float && inputs == [kind] {
        let x = read(0)?;
        return Some(match op.definition.id {
            "sqrt" => (format!("function_sqrt(max({x}, 0.0))"), GpuBindingStep::PixelSquareRoot),
            "log" => (format!("function_ln({x})"), GpuBindingStep::PixelLogarithm),
            "pow2" => (format!("function_exp2({x})"), GpuBindingStep::PixelExponential),
            _ => return None,
        });
    }

    if op.literal || !matches!(op.definition.id, "mod" | "dot" | "lerp") {
        return None;
    }

    let x = read(0)?;
    let y = read(1)?;
    let width = lanes(kind)?;
    match (op.definition.id, inputs) {
        ("mod", [a, b]) if *a == kind && *b == kind => {
            let zero = if width == 1 { "0.0".to_owned() } else { format!("vec{width}f(0.0)") };
            let wrapped = format!("({x} - {y} * floor({x} / {y}))");
            Some((format!("select({wrapped}, {zero}, {wrapped} == {y})"), GpuBindingStep::Remainder))
        }
        ("dot", [a, b]) if a == b && kind == ValueType::Float && lanes(*a)? >= 2 => {
            let count = lanes(*a)?;
            Some((dot(&x, &y, count), GpuBindingStep::Dot(count)))
        }
        ("lerp", [a, b, t]) if *a == kind && *b == kind && *t == kind => Some((format!("fma({y} - {x}, {}, {x})", read(2)?), GpuBindingStep::Interpolation)),
        _ => None,
    }
}

// Round the second product first, then fuse the other lanes in order
pub(super) fn dot(x: &str, y: &str, width: usize) -> String {
    let mut sum = format!("value_flush1(value_flush1({x}.y) * value_flush1({y}.y))");
    for lane in ["x", "z", "w"].iter().take(width - 1) {
        sum = format!("value_flush1(fma(value_flush1({x}.{lane}), value_flush1({y}.{lane}), {sum}))");
    }
    sum
}

// Keep the division and the product exact for binary periods
pub(super) fn remainder_bound(ops: &[Instruction], op: &Instruction, magnitude: f32) -> Option<f32> {
    let &[input, period] = op.inputs.as_slice() else { return None };
    let value = constant(ops.get(period)?)?;
    let mut maximum = 0.0_f32;
    for &lane in &value_type::floats(value).ok()?[..value_type::dimensions(value)] {
        // For periods above one, division could flush a tiny negative fraction before floor
        let exponent = super::gpu_offset::exponent(lane)?;
        if exponent > 0 && !super::gpu_pixel_bounds::integer(ops, input, 8) {
            return None;
        }
        if magnitude >= f32::MAX * lane || !lane.recip().is_normal() {
            return None;
        }
        maximum = maximum.max(lane);
    }
    Some(maximum)
}

// A cell offset x - floor(x * scale) / scale is at most one cell wide
// Independent bounds on x and the corner lose this cancellation before interpolation
pub(super) fn cell_width(ops: &[Instruction], difference: &Instruction) -> Option<f32> {
    let &[position, corner] = difference.inputs.as_slice() else { return None };
    let width = lanes(ValueType::from_code(difference.type_code)?)?;
    let mut spacing = 0.0_f32;
    for axis in 0..width {
        let mut index = corner;
        let mut channel = axis;
        while let Some(pack) = ops.get(index).filter(|op| matches!(op.definition.id, "vector2" | "vector3" | "vector4")) {
            let &[left, right] = pack.inputs.as_slice() else { return None };
            let split = lanes(ValueType::from_code(ops.get(left)?.type_code)?)?;
            index = if channel < split {
                left
            } else {
                channel -= split;
                right
            };
        }

        let corner = ops.get(index)?;
        let (component, offset) = if corner.definition.id == "add" {
            let &[base, step] = corner.inputs.as_slice() else { return None };
            (ops.get(base)?, Some(step))
        } else {
            (corner, None)
        };
        let &[floor, unit] = component.inputs.as_slice() else { return None };
        let rounded = ops.get(floor)?;
        let &[swizzle] = rounded.inputs.as_slice() else { return None };
        let lane = ops.get(swizzle)?;
        let &[scaled] = lane.inputs.as_slice() else { return None };
        let product = ops.get(scaled)?;
        let &[source, scale] = product.inputs.as_slice() else { return None };
        if offset.is_some_and(|step| step != unit) {
            return None;
        }

        let Value::Float(unit) = *constant(ops.get(unit)?)? else { return None };
        let Value::Float(scale) = *constant(ops.get(scale)?)? else { return None };
        if component.definition.id != "mul"
            || rounded.definition.id != "floor"
            || lane.definition.id != "swizzle1"
            || lane.value != Some(Value::Int(axis as i32))
            || product.definition.id != "mulscalar"
            || source != position
            || super::gpu_offset::exponent(scale)? < 0
            || unit != scale.recip()
            || !unit.is_normal()
        {
            return None;
        }

        // At large coordinates adding a cell can round to the next two-cell step
        spacing = spacing.max(if offset.is_some() { unit * 2.0 } else { unit });
    }
    Some(spacing)
}

// A filtered pixel sample always returns a normalized 16-bit channel. If the
// two points differ, at least one component is a full code apart before rounding
fn sampled_axis(ops: &[Instruction], length: usize) -> Option<usize> {
    let root = ops.get(length).filter(|op| op.definition.id == "sqrt")?;
    let &[square] = root.inputs.as_slice() else { return None };
    let dot = ops.get(square).filter(|op| op.definition.id == "dot")?;
    let &[a, b] = dot.inputs.as_slice() else { return None };
    let axis = ops.get(a).filter(|op| a == b && op.definition.id == "sub" && op.pixel_product_sum.is_none())?;
    let &[start, end] = axis.inputs.as_slice() else { return None };
    for point in [start, end] {
        let rgb = ops.get(point).filter(|op| op.definition.id == "swizzle3")?;
        let &[sample] = rgb.inputs.as_slice() else { return None };
        let color = ops.get(sample).filter(|op| op.definition.id == "samplecol")?;
        if !matches!(color.value, Some(Value::Int2([_, 1 | 3]))) {
            return None;
        }
    }
    Some(a)
}

// Bound v * (1 / length(v)) as a unit vector, as for a linked normalization
// Coincident points keep the evaluator's invalid direction and pixel conversion
pub(super) fn direction(ops: &[Instruction], op: &Instruction) -> Option<usize> {
    let &[v, inverse] = op.inputs.as_slice() else { return None };
    let div = ops.get(inverse).filter(|op| op.definition.id == "div" && !op.literal_divisor)?;
    let &[one, length] = div.inputs.as_slice() else { return None };
    if op.definition.id != "mulscalar" || constant(ops.get(one)?) != Some(&Value::Float(1.0)) || sampled_axis(ops, length)? != v {
        return None;
    }
    Some(v)
}

pub(super) fn projection(ops: &[Instruction], op: &Instruction, magnitude: f32) -> Option<f32> {
    let &[distance, length] = op.inputs.as_slice() else { return None };
    let dot = ops.get(distance).filter(|op| op.definition.id == "dot")?;
    let &[_, unit] = dot.inputs.as_slice() else { return None };
    if direction(ops, ops.get(unit)?)? != sampled_axis(ops, length)? {
        return None;
    }
    // Allow a factor of two for rounding the channels, length and reciprocal
    Some((magnitude * (2.0 * f32::from(u16::MAX))).next_up())
}

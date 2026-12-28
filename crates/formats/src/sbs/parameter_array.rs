use materialcraft_core::{Curve, CurvePoint, Gradient, GradientKey, Node, Value};
use roxmltree::Node as XmlNode;
use std::collections::BTreeMap;
use std::fmt::Write;

use super::node_parameter::param_xml;
use super::sbs_value::{sbs_constant, to_natural_value};
use super::sbs_writer::SbsWriter;
use super::xml::{child_element, child_value, children_named};

const CURVE_ARRAYS: [(&str, &str); 5] =
    [("curve", "curveluminance"), ("curve_red", "curvered"), ("curve_green", "curvegreen"), ("curve_blue", "curveblue"), ("curve_alpha", "curvealpha")];

pub(super) fn read(node: &mut Node, implementation: XmlNode<'_, '_>) {
    // Bound the work per imported curve or gradient
    const MAX_ARRAY_CELLS: usize = 4096;

    for array in child_element(implementation, "paramsArrays").into_iter().flat_map(|arrays| children_named(arrays, "paramsArray")) {
        let array_name = child_value(array, "name");
        let key = CURVE_ARRAYS.iter().find(|(_, name)| Some(*name) == array_name).map(|(key, _)| *key);
        let mut curve = Curve { points: Vec::new() };
        let mut gradient = Gradient { keys: Vec::new() };

        for cell in child_element(array, "paramsArrayCells").into_iter().flat_map(|cells| children_named(cells, "paramsArrayCell")).take(MAX_ARRAY_CELLS) {
            let parameters: BTreeMap<_, _> = child_element(cell, "parameters")
                .into_iter()
                .flat_map(|parameters| children_named(parameters, "parameter"))
                .filter_map(|parameter| Some((child_value(parameter, "name")?, to_natural_value(&sbs_constant(child_element(parameter, "paramValue")?)?))))
                .collect();
            let vector = |name| parameters.get(name).and_then(Value::as_vec4).map(|value| [value[0], value[1]]);
            match array_name {
                _ if key.is_some() => {
                    let position = vector("position").unwrap_or([0.0; 2]);
                    let flag = |name| parameters.get(name).and_then(Value::as_bool).unwrap_or(false);
                    curve.points.push(CurvePoint {
                        x: position[0],
                        y: position[1],
                        left: vector("left"),
                        right: vector("right"),
                        left_broken: flag("isLeftBroken"),
                        right_broken: flag("isRightBroken"),
                        locked: flag("isLocked"),
                    });
                }
                Some("gradientrgba" | "gradientluminance") => {
                    let position = parameters.get("position").and_then(Value::as_f32).unwrap_or(0.0);
                    let color = match parameters.get("value") {
                        Some(Value::Float(gray)) => [*gray, *gray, *gray, 1.0],
                        Some(value) => value.as_vec4().unwrap_or([0.0; 4]),
                        None => [0.0; 4],
                    };

                    // Map the signed SBS bias to the centered document control
                    let bias = parameters.get("midpoint").and_then(Value::as_f32).unwrap_or(0.0);
                    let midpoint = 0.5 + 0.5 * bias.clamp(-1.0, 1.0);
                    gradient.keys.push(GradientKey { pos: position, color, midpoint });
                }
                _ => {}
            }
        }

        if let Some(key) = key
            && !curve.points.is_empty()
        {
            curve.sort();
            node.params.insert(key.into(), Value::Curve(curve));
        }
        if !gradient.keys.is_empty() {
            gradient.sort();
            node.params.insert("gradient".into(), Value::Gradient(gradient));
        }
    }
}

pub(super) fn write<'a>(node: &Node, stored: impl Fn(&str) -> Option<&'a Value>, writer: &mut SbsWriter) -> String {
    let mut output = String::new();
    for (key, name) in CURVE_ARRAYS.into_iter().chain([("gradient", "gradientrgba")]) {
        let value = if matches!(key, "curve" | "gradient") { stored(key) } else { node.params.get(key) };
        if let Some(value @ (Value::Curve(_) | Value::Gradient(_))) = value {
            if output.is_empty() {
                output.push_str("<paramsArrays>");
            }
            write_array(&mut output, name, value, writer);
        }
    }
    if !output.is_empty() {
        output.push_str("</paramsArrays>");
    }
    output
}

fn write_array(output: &mut String, name: &str, value: &Value, writer: &mut SbsWriter) {
    let _ = write!(output, "<paramsArray><name v=\"{name}\"/><uid v=\"{}\"/><paramsArrayCells>", writer.next_uid());
    let mut cell = |parameters: Vec<(&str, Value)>| {
        let _ = write!(output, "<paramsArrayCell><uid v=\"{}\"/><parameters>", writer.next_uid());
        for (name, value) in parameters {
            output.push_str(&param_xml(name, &value).unwrap_or_default());
        }
        output.push_str("</parameters></paramsArrayCell>");
    };

    match value {
        Value::Curve(curve) => {
            for (index, point) in curve.points.iter().enumerate() {
                let position = [point.x, point.y];
                let left = point.left.or_else(|| index.checked_sub(1).and_then(|index| curve.segment(index)).map(|s| s[2])).unwrap_or(position);
                let right = point.right.or_else(|| curve.segment(index).map(|s| s[1])).unwrap_or(position);
                cell(vec![
                    ("position", Value::Float2(position)),
                    ("left", Value::Float2(left)),
                    ("right", Value::Float2(right)),
                    ("isLeftBroken", Value::Bool(point.left_broken)),
                    ("isRightBroken", Value::Bool(point.right_broken)),
                    ("isLocked", Value::Bool(point.locked)),
                ]);
            }
        }
        Value::Gradient(gradient) => {
            for key in &gradient.keys {
                cell(vec![("position", Value::Float(key.pos)), ("midpoint", Value::Float(2.0 * key.midpoint - 1.0)), ("value", Value::Float4(key.color))]);
            }
        }
        _ => {}
    }
    output.push_str("</paramsArrayCells></paramsArray>");
}

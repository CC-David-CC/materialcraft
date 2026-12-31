use crate::{DeviceValue, NodeOutput, Options, ResolvedBaseParameters, node_execution::BoundVariables, value_execution::evaluate_value};
use craft_texture::{Kind, StoredSamples};
use materialcraft_core::{OutputFormat, Value};
use materialcraft_nodes::{
    CookContext, GraphVariables,
    atomic::{BlurExecution, MaterialImage, MaterialInput, MaterialPass},
    function::{EvaluationContext, FunctionScope, GpuFunctionBinding, GpuFunctionOutput, compile_gpu_function},
};
use std::{collections::BTreeMap, sync::Arc};

// Cooked integer pixel outputs can still have float storage. Copy only exact U16 codes
fn can_copy_to_u16(samples: StoredSamples<'_>, pixel_format: Option<OutputFormat>) -> bool {
    match samples {
        StoredSamples::U8(_) | StoredSamples::U16(_) => true,
        StoredSamples::Float(samples) if matches!(pixel_format, Some(OutputFormat::Inherit | OutputFormat::U8 | OutputFormat::U16)) => {
            let maximum = f32::from(u16::MAX);
            samples.iter().all(|&value| {
                let code = (value * maximum).round() as u16;
                (f32::from(code) / maximum).to_bits() == value.to_bits()
            })
        }
        _ => false,
    }
}

pub(crate) fn cook_gpu_function(
    value_processor: bool,
    parameters: &BTreeMap<String, Value>,
    variables: &dyn GraphVariables,
    resident: &BTreeMap<&str, &Arc<DeviceValue>>,
    inputs: &[Option<MaterialInput<'_>>],
    formats: &[OutputFormat],
    size: [u32; 2],
    base: ResolvedBaseParameters,
    options: &Options<'_>,
) -> Option<(NodeOutput, BlurExecution, bool)> {
    let executor = options.blur_executor?;
    let Value::Function(graph) = parameters.get("function")? else { return None };
    let tile = base.tiling == [true; 2];
    let frame = EvaluationContext {
        scope: if value_processor { FunctionScope::ValueProcessor } else { FunctionScope::PixelProcessor },
        position: [0.0; 2],
        size: size.map(|side| side as f32),
        images: &[],
        image_formats: formats,
        tile,
        variables: variables.graph_values(),
    };
    let color = parameters.get("color_mode").and_then(Value::as_bool).unwrap_or(false);
    let kind = if color { Kind::Color } else { Kind::Gray };
    let image_metadata = inputs
        .iter()
        .map(|input| match input {
            Some(MaterialInput::Device(image)) => Some((image.size, image.kind)),
            Some(MaterialInput::Host(image)) if image.integer_sampling() => Some(([image.width(), image.height()], image.kind())),
            _ => None,
        })
        .collect::<Vec<_>>();
    let resident_metadata = resident.iter().map(|(&name, value)| (name, (value.kind, value.magnitude))).collect();
    let shader =
        compile_gpu_function(graph, base.seed, variables.literal_inputs(), &frame, &image_metadata, &resident_metadata, (!value_processor).then_some(color))?;

    // Upload only referenced host ports and bind resident siblings directly
    let mut uploads = Vec::new();
    let bindings = shader
        .bindings
        .iter()
        .map(|input| match input {
            GpuFunctionBinding::Image(index) => match inputs.get(*index)? {
                Some(MaterialInput::Device(image)) => Some(Arc::clone(&image.plane)),
                Some(source @ MaterialInput::Host(image)) => {
                    let (size, kind) = image_metadata[*index]?;
                    let pixel_format = if value_processor { None } else { formats.get(*index).copied() };
                    if !can_copy_to_u16(image.stored_samples(), pixel_format) {
                        return None;
                    }

                    let (plane, stats) = executor.material_pass(&MaterialPass::Copy, &[Some(*source)], size, kind, OutputFormat::U16, options.cancel)?;
                    uploads.push(stats);
                    Some(plane)
                }
                None => None,
            },
            GpuFunctionBinding::Value(name) => Some(Arc::clone(&resident.get(name.as_str())?.plane)),
        })
        .collect::<Option<Vec<_>>>()?;
    let output = if value_processor { GpuFunctionOutput::Value } else { GpuFunctionOutput::Image { size, kind, format: base.format } };
    let planes = bindings.iter().map(AsRef::as_ref).collect::<Vec<_>>();
    let (plane, mut execution) = executor.gpu_function(&shader, &planes, output, options.cancel)?;
    for upload in uploads {
        execution.include(upload);
    }

    // Explicit device mode reports readback failure without evaluating the CPU program
    if !executor.retain_host_fallback() {
        if value_processor {
            let value = DeviceValue::new(shader.kind, shader.magnitude, plane, None);
            return Some((NodeOutput::DeviceValue(Arc::new(value)), execution, false));
        }

        let image = MaterialImage::from_compute(options.blur_executor, size, kind, base.format, plane, || None);
        return Some((NodeOutput::Device(Arc::new(image)), execution, shader.reads_graph_parameter));
    }

    let sources = inputs
        .iter()
        .enumerate()
        .map(|(index, output)| {
            if !shader.bindings.contains(&GpuFunctionBinding::Image(index)) {
                return None;
            }

            match output {
                Some(MaterialInput::Device(image)) => Some(NodeOutput::Device(image.retry_input())),
                Some(MaterialInput::Host(image)) => Some(NodeOutput::Image((*image).clone())),
                None => None,
            }
        })
        .collect::<Vec<_>>();
    let parameters = parameters.clone();
    let mut host_variables = variables.graph_values().clone();
    let fixed = variables.literal_inputs().to_vec();
    let host_resident = shader
        .bindings
        .iter()
        .filter_map(|input| match input {
            GpuFunctionBinding::Value(name) => Some((name.clone(), Arc::clone(resident.get(name.as_str())?))),
            _ => None,
        })
        .collect::<Vec<_>>();
    let formats = formats.to_vec();
    let resolve_variables = move || {
        for (name, value) in host_resident {
            host_variables.insert(name, value.host()?.clone());
        }
        Some(host_variables)
    };
    if value_processor {
        let value = DeviceValue::new(
            shader.kind,
            shader.magnitude,
            plane,
            Some(Box::new(move || {
                let variables = resolve_variables()?;
                let variables = BoundVariables { values: &variables, fixed: &fixed, assigned_integers: &[] };
                evaluate_value(
                    &parameters,
                    &variables,
                    base.seed,
                    size,
                    |_, index, uv, bilinear, repeat| {
                        let Some(source) = sources.get(index).and_then(Option::as_ref) else { return Ok(None) };
                        let image = source.as_image().ok_or("material input could not be read")?;
                        let pixel = materialcraft_nodes::sample_uniform(image, uv, formats[index], bilinear, repeat);
                        Ok(Some((pixel, image.kind())))
                    },
                    tile,
                )
                .ok()
            })),
        );
        Some((NodeOutput::DeviceValue(Arc::new(value)), execution, false))
    } else {
        let image = MaterialImage::from_compute(options.blur_executor, size, kind, base.format, plane, move || {
            let variables = resolve_variables()?;
            let variables = BoundVariables { values: &variables, fixed: &fixed, assigned_integers: &[] };
            let inputs = sources
                .iter()
                .map(|source| match source {
                    Some(image) => Some(Some(image.as_image()?.clone())),
                    None => Some(None),
                })
                .collect::<Option<Vec<_>>>()?;
            let context = CookContext {
                input_formats: &formats,
                format: base.format,
                w: size[0],
                h: size[1],
                seed: base.seed,
                tile,
                inputs: &inputs,
                params: &parameters,
                resource: &|_| None,
                vars: &variables,
            };
            materialcraft_nodes::function::pixel_processor_with_dependencies(&context)
                .ok()
                .map(|(image, _)| materialcraft_nodes::output_precision::apply(image, base.format))
        });
        Some((NodeOutput::Device(Arc::new(image)), execution, shader.reads_graph_parameter))
    }
}

#[test]
fn pixel_upload_preserves_cooked_codes_and_declines_fractional_intermediates() {
    let source = craft_texture::Image::filled(1, 1, Kind::Color, [0.2, 0.5, 0.75, 1.0]).with_integer_sampling(true);
    let cooked = materialcraft_nodes::output_precision::apply(source.clone(), OutputFormat::U16);

    assert!(can_copy_to_u16(cooked.stored_samples(), Some(OutputFormat::U16)));
    assert!(!can_copy_to_u16(cooked.stored_samples(), Some(OutputFormat::F32)));
    assert!(!can_copy_to_u16(source.stored_samples(), Some(OutputFormat::U16)));
    assert!(!can_copy_to_u16(StoredSamples::Float(&[1.0, 2.0]), Some(OutputFormat::U16)));
}

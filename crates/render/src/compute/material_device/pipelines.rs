use std::borrow::Cow;

use super::metal_partitions::MetalPartitions;

pub(super) const SOURCE: &str = concat!(
    include_str!("../material.wgsl"),
    include_str!("../text.wgsl"),
    include_str!("../material_adjust.wgsl"),
    include_str!("../pixel_math.wgsl"),
    include_str!("../distance.wgsl"),
    include_str!("../normalized_address.wgsl"),
    include_str!("../normalized.wgsl"),
);

const LABEL: &str = "Material blend, gradient and normal";
pub(super) const BLEND: u32 = 0;
const UNIFORM: u32 = 4;
pub(super) const OPERATION_COUNT: usize = 22;
const DISPATCH: &str = "    var pixel: vec4<f32>;\n    switch settings.operation.x {\n";
const PACK: &str = "    let maximum = settings.size.z;\n    if settings.size.w == 1u {\n";

const WARP: u32 = 9;

// Warp's resampled-gradient branch as written in material_adjust.wgsl (three bilinear lookups)
const WARP_RESAMPLED: &str = "        let center = sample_gradient(uv, gradient_size, repeat);
        amount = vec2f(center);
        if settings.operation.z == 0u {
            let step = vec2f(1.0) / vec2f(gradient_size);
            amount -= vec2f(sample_gradient(uv - vec2f(step.x, 0.0), gradient_size, repeat),
                            sample_gradient(uv - vec2f(0.0, step.y), gradient_size, repeat));
        }";

// The tested M5 compiler fails with three inlined lookups
// A loop preserves lookup order and values
const WARP_RESAMPLED_LOOP: &str = "        // One bilinear lookup site for all taps
        var taps: array<f32, 3>;
        let step = vec2f(1.0) / vec2f(gradient_size);
        let count = select(1u, 3u, settings.operation.z == 0u);
        for (var k = 0u; k < count; k++) {
            let offset = select(select(vec2f(0.0), vec2f(step.x, 0.0), k == 1u), vec2f(0.0, step.y), k == 2u);
            taps[k] = sample_gradient(uv - offset, gradient_size, repeat);
        }
        amount = vec2f(taps[0]);
        if settings.operation.z == 0u {
            amount -= vec2f(taps[1], taps[2]);
        }";

pub(super) enum Pipelines {
    Fused(wgpu::ComputePipeline),
    Metal(Box<MetalPartitions>),
}

pub(super) fn module(device: &wgpu::Device, source: Cow<'_, str>) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(LABEL), source: wgpu::ShaderSource::Wgsl(source) })
}

pub(super) fn pipeline(device: &wgpu::Device, module: &wgpu::ShaderModule, layout: Option<&wgpu::PipelineLayout>) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(LABEL),
        layout,
        module,
        entry_point: Some("material"),
        compilation_options: Default::default(),
        cache: None,
    })
}

impl Pipelines {
    pub(super) fn fused(device: &wgpu::Device, module: &wgpu::ShaderModule) -> Self {
        Self::Fused(pipeline(device, module, None))
    }

    pub(super) fn metal() -> Self {
        Self::Metal(Box::default())
    }

    pub(super) fn for_operation(&mut self, device: &wgpu::Device, operation: u32) -> Option<&wgpu::ComputePipeline> {
        match self {
            Self::Fused(fused) => Some(fused),
            Self::Metal(partitions) => partitions.for_operation(device, operation),
        }
    }
}

pub(super) fn metal_source(operation: u32) -> Option<String> {
    // Metal can fail to compile the combined entry point
    // Keep only the selected operation body and the original packing
    let (beginning, dispatch) = SOURCE.split_once(DISPATCH)?;
    let (cases, packing) = dispatch.split_once(PACK)?;
    let cases = cases.strip_suffix("    }\n")?;
    let case_prefix = if operation == UNIFORM { "        default: ".to_owned() } else { format!("        case {operation}u: ") };
    let mut arms = cases.split_inclusive('\n');
    let first_line = arms.find_map(|line| line.strip_prefix(&case_prefix))?;

    let mut source = String::with_capacity(SOURCE.len());
    source.push_str(beginning);
    if operation == BLEND {
        // Preserve the Blend entry point that dispatched successfully on Metal
        source.push_str("    let pixel = ");
        source.push_str(first_line.strip_prefix("{ pixel = ")?.strip_suffix(" }\n")?);
        source.push('\n');
    } else {
        source.push_str("    var pixel: vec4<f32>;\n        ");
        source.push_str(first_line);
        for line in arms.take_while(|line| !line.starts_with("        case ") && !line.starts_with("        default: ")) {
            source.push_str(line);
        }
    }

    source.push_str(PACK);
    source.push_str(packing);
    if operation == WARP {
        if source.matches(WARP_RESAMPLED).count() != 1 {
            return None;
        }

        source = source.replacen(WARP_RESAMPLED, WARP_RESAMPLED_LOOP, 1);
    }

    Some(source)
}

#[cfg(test)]
#[test]
fn metal_warp_uses_one_lookup_site_and_other_backends_keep_the_original() {
    let source = metal_source(WARP).unwrap();

    assert!(!source.contains(WARP_RESAMPLED) && source.contains(WARP_RESAMPLED_LOOP));
    assert!(SOURCE.contains(WARP_RESAMPLED) && !SOURCE.contains(WARP_RESAMPLED_LOOP));
}

#[cfg(test)]
#[test]
fn metal_material_partitions_are_valid_and_keep_blend_packing() {
    use wgpu::naga::{
        front::wgsl,
        valid::{Capabilities, ValidationFlags, Validator},
    };

    let (beginning, tail) = SOURCE.split_once(DISPATCH).unwrap();
    let (_, packing) = tail.split_once(PACK).unwrap();

    assert_eq!(metal_source(BLEND).unwrap(), format!("{beginning}    let pixel = blend_pixel(i);\n{PACK}{packing}"));

    for operation in 0..OPERATION_COUNT as u32 {
        let source = metal_source(operation).unwrap_or_else(|| panic!("missing material operation {operation}"));

        assert!(!source.contains("switch settings.operation.x"), "operation {operation} kept the fused dispatch");
        let module = wgsl::parse_str(&source).unwrap_or_else(|e| panic!("operation {operation}: {}", e.emit_to_string(&source)));
        Validator::new(ValidationFlags::all(), Capabilities::all()).validate(&module).unwrap_or_else(|e| panic!("operation {operation}: {e}"));
    }

    assert!(metal_source(OPERATION_COUNT as u32).is_none());
}

#[cfg(test)]
#[path = "pipelines.test.rs"]
mod tests;

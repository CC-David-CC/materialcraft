use super::super::function_device::scoped;
use super::pipelines::{BLEND, OPERATION_COUNT, metal_source, module, pipeline};

#[derive(Default)]
pub(super) struct MetalPartitions {
    // One entry per built-in operation, independent of graph or image identity
    operations: [Option<wgpu::ComputePipeline>; OPERATION_COUNT],
    layout: Option<wgpu::PipelineLayout>,
}

impl MetalPartitions {
    pub(super) fn for_operation(&mut self, device: &wgpu::Device, operation: u32) -> Option<&wgpu::ComputePipeline> {
        let slot = self.operations.get_mut(operation as usize)?;
        if slot.is_none() {
            // Blend keeps the inferred layout tested on Metal
            // An explicit layout keeps unused host bindings available for other operations
            if operation != BLEND && self.layout.is_none() {
                self.layout = Some(scoped(device, || Some(material_layout(device)))?);
            }

            let layout = self.layout.as_ref().filter(|_| operation != BLEND);

            // A failed creation leaves the operation uncached for retry and CPU fallback
            *slot = Some(scoped(device, || Some(pipeline(device, &module(device, metal_source(operation)?.into()), layout)))?);
        }

        slot.as_ref()
    }
}

fn material_layout(device: &wgpu::Device) -> wgpu::PipelineLayout {
    let bind_group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Material input bindings"),
        entries: &std::array::from_fn::<_, 7, _>(|slot| wgpu::BindGroupLayoutEntry {
            binding: slot as u32,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: match slot {
                    0 | 6 => wgpu::BufferBindingType::Uniform,
                    4 => wgpu::BufferBindingType::Storage { read_only: false },
                    _ => wgpu::BufferBindingType::Storage { read_only: true },
                },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }),
    });
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Metal material pipeline layout"),
        bind_group_layouts: &[Some(&bind_group)],
        immediate_size: 0,
    })
}

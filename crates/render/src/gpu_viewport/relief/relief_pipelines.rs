/// The compute pipelines of relief.wgsl, all on one bind group layout, compiled once per device
/// and kept with the device's planes
pub(crate) struct ReliefPipelines {
    pub(super) layout: wgpu::BindGroupLayout,
    pub(super) spot_offsets: wgpu::ComputePipeline,
    pub(super) raise_vertices: wgpu::ComputePipeline,
    pub(super) face_normals: wgpu::ComputePipeline,
    pub(super) spot_normals: wgpu::ComputePipeline,
    pub(super) vertex_normals: wgpu::ComputePipeline,
    pub(super) fit_leaves: wgpu::ComputePipeline,
    pub(super) fit_inner: wgpu::ComputePipeline,
}

impl ReliefPipelines {
    pub(super) fn new(device: &wgpu::Device) -> ReliefPipelines {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("3D view relief"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../relief.wgsl").into()),
        });

        // The parameters, the level range, four read-only tables and four written buffers
        let entries: Vec<wgpu::BindGroupLayoutEntry> = (0..10)
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: match binding {
                        0 | 1 => wgpu::BufferBindingType::Uniform,
                        _ => wgpu::BufferBindingType::Storage { read_only: binding < 6 },
                    },
                    has_dynamic_offset: binding == 1,
                    min_binding_size: None,
                },
                count: None,
            })
            .collect();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("3D view relief"), entries: &entries });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("3D view relief"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry_point| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry_point),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                cache: None,
            })
        };

        ReliefPipelines {
            spot_offsets: pipeline("spot_offsets"),
            raise_vertices: pipeline("raise_vertices"),
            face_normals: pipeline("face_normals"),
            spot_normals: pipeline("spot_normals"),
            vertex_normals: pipeline("vertex_normals"),
            fit_leaves: pipeline("fit_leaves"),
            fit_inner: pipeline("fit_inner"),
            layout,
        }
    }
}

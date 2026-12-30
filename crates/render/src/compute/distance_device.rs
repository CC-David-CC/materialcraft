use super::blur_device::WORKGROUP_SIDE;
use wgpu::{Buffer, BufferUsages, CommandEncoder, Device, util::DeviceExt};

pub(super) struct DistanceDevice {
    pipeline: wgpu::ComputePipeline,
    pub(super) roots: Buffer,
}

impl DistanceDevice {
    pub(super) fn new(device: &Device, module: &wgpu::ShaderModule) -> Self {
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Nearest mask sites"),
            layout: None,
            module,
            entry_point: Some("distance_sites"),
            compilation_options: Default::default(),
            cache: None,
        });
        let coefficients = materialcraft_nodes::function::gpu_square_root_coefficients().map(|[a, b, c]| [a, b, c, 0]);
        let roots = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Distance square root coefficients"),
            contents: bytemuck::bytes_of(&coefficients),
            usage: BufferUsages::UNIFORM,
        });
        Self { pipeline, roots }
    }

    pub(super) fn propagate(
        &self,
        device: &Device,
        encoder: &mut CommandEncoder,
        input: &Buffer,
        normalized: &Buffer,
        mut settings: [[u32; 4]; 5],
        jumps: &[[i32; 4]],
        cancelled: &dyn Fn() -> bool,
    ) -> Option<Buffer> {
        let [w, h, _, _] = settings[0];
        let bytes = (u64::from(w) * u64::from(h) + 1) * size_of::<u32>() as u64;
        let limits = device.limits();
        if bytes > limits.max_buffer_size.min(limits.max_storage_buffer_binding_size) {
            return None;
        }

        let sites = || {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Distance field sites"),
                size: bytes,
                usage: BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        };
        let (mut current, mut next) = (sites(), sites());
        let layout = self.pipeline.get_bind_group_layout(0);

        // Initialize sites from the mask, then alternate the two planes after every jump
        for jump in std::iter::once(None).chain(jumps.iter().copied().map(Some)) {
            if cancelled() {
                return None;
            }

            settings[1][3] = u32::from(jump.is_none());
            settings[4] = jump.unwrap_or_default().map(|offset| offset as u32);
            let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Distance propagation settings"),
                contents: bytemuck::cast_slice(&settings),
                usage: BufferUsages::UNIFORM,
            });
            let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Distance site planes"),
                layout: &layout,
                entries: &[(0, &uniform), (1, input), (3, &current), (5, normalized), (7, &next)]
                    .map(|(binding, plane)| wgpu::BindGroupEntry { binding, resource: plane.as_entire_binding() }),
            });
            {
                let mut compute = encoder.begin_compute_pass(&Default::default());
                compute.set_pipeline(&self.pipeline);
                compute.set_bind_group(0, &bindings, &[]);
                compute.dispatch_workgroups(w.div_ceil(WORKGROUP_SIDE), h.div_ceil(WORKGROUP_SIDE), 1);
            }
            std::mem::swap(&mut current, &mut next);
        }
        Some(current)
    }
}

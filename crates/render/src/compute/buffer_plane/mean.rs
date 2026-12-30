mod region;

use super::{BufferPlane, Kind, MaterialPlane, Usage, buffer};
use region::Region;
use wgpu::util::DeviceExt;

// Match the workgroup layout and pair of four-channel sums in material_mean.wgsl
const PIXELS_PER_GROUP: u32 = 2048;
const WORKGROUP_SIZE: u32 = 128;
type PartialSum = [u32; 8];

impl BufferPlane {
    pub(super) fn reduce_means(&self, planes: &[&dyn MaterialPlane]) {
        let limits = self.device.limits();
        if self.health.fault().is_some()
            || limits.max_compute_workgroup_size_x.min(limits.max_compute_invocations_per_workgroup) < WORKGROUP_SIZE
            || limits.max_compute_workgroup_storage_size < WORKGROUP_SIZE * size_of::<PartialSum>() as u32
        {
            return;
        }

        // Bound staging memory and the number of planes held until the submission retires
        const MAX_READBACK_BYTES: u64 = 4 << 20;
        const MAX_BATCH_PLANES: usize = 128;

        let capacity = limits.max_storage_buffer_binding_size.min(limits.max_buffer_size).min(MAX_READBACK_BYTES) as u32 / size_of::<PartialSum>() as u32;
        let mut seen = std::collections::HashSet::new();
        let mut batch = Vec::new();
        let mut total = 0;
        for image in planes {
            let Some(plane) = image.as_any().downcast_ref::<Self>() else { continue };
            if plane.mean.get().is_some() || plane.device != self.device || plane.normalized.is_none() || !seen.insert(std::ptr::from_ref(plane)) {
                continue;
            }

            let Some(count) = plane.size[0].checked_mul(plane.size[1]) else { continue };
            let groups = count.div_ceil(PIXELS_PER_GROUP);
            if count < PIXELS_PER_GROUP || groups > capacity.min(limits.max_compute_workgroups_per_dimension) {
                continue;
            }

            if total + groups > capacity || batch.len() == MAX_BATCH_PLANES {
                self.submit_means(&batch, total);
                total = 0;
                batch.clear();
            }
            batch.push(Region { plane, count, groups, start: total });
            total += groups;
        }
        if !batch.is_empty() {
            self.submit_means(&batch, total);
        }
    }

    fn submit_means(&self, batch: &[Region<'_>], total: u32) -> Option<()> {
        let device = &self.device;
        let pipeline = self.mean_pipeline.get_or_init(|| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Material channel sums"),
                source: wgpu::ShaderSource::Wgsl(include_str!("../material_mean.wgsl").into()),
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("Material channel sums"),
                layout: None,
                module: &module,
                entry_point: Some("reduce_mean"),
                compilation_options: Default::default(),
                cache: None,
            })
        });
        let output = buffer(device, "Channel sums", u64::from(total) * size_of::<PartialSum>() as u64, Usage::STORAGE | Usage::COPY_SRC);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            for &Region { plane, count, groups, start } in batch {
                let settings = [count, plane.kind.channels() as u32, start, 0];
                let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Channel sum settings"),
                    contents: bytemuck::bytes_of(&settings),
                    usage: Usage::UNIFORM,
                });
                let buffers = [&plane.buffer, plane.normalized.as_ref()?, &output, &params];
                let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("Channel sum buffers"),
                    layout: &pipeline.get_bind_group_layout(0),
                    entries: &std::array::from_fn::<_, 4, _>(|slot| wgpu::BindGroupEntry { binding: slot as u32, resource: buffers[slot].as_entire_binding() }),
                });
                pass.set_bind_group(0, &bindings, &[]);
                pass.dispatch_workgroups(groups, 1, 1);
            }
        }
        self.read(encoder, &output, |bytes| {
            let sums = bytemuck::try_cast_slice::<_, PartialSum>(bytes).ok()?;
            for &Region { plane, count, groups, start } in batch {
                let partials = sums.get(start as usize..(start + groups) as usize)?;
                let _ = plane.mean.set(decode(partials, count, plane.kind));
            }
            Some(())
        })
    }
}

fn decode(partials: &[PartialSum], count: u32, kind: Kind) -> Option<[f32; 4]> {
    // Normalized U16 samples need up to 16 exponent shifts plus 23 fractional bits
    const SCALE: u128 = 1 << 39;

    let mut sums = [0_u128; 4];
    for partial in partials {
        for (i, sum) in sums.iter_mut().enumerate() {
            let value = (u128::from(partial[i + 4]) << 32) | u128::from(partial[i]);
            if value > u128::from(PIXELS_PER_GROUP) * SCALE {
                return None;
            }

            *sum += value;
        }
    }
    let mut mean = sums.map(|v| (v as f64 / SCALE as f64 / f64::from(count)) as f32);
    if kind == Kind::Gray {
        mean[3] = 1.0;
    }
    Some(mean)
}

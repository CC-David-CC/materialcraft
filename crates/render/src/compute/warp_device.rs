use super::{
    blur_device::{BlurDevice, WORKGROUP_SIDE},
    blur_submission::BlurSubmission,
};
use craft_texture::{
    Image,
    filters::{FilterPlan, GrayFilter as SharedFilter, Precision},
};
use materialcraft_nodes::atomic::{BlurExecution, GrayFilter};
use std::{collections::HashMap, time::Instant};
use wgpu::BufferUsages as Usage;

fn shared_filter(filter: GrayFilter) -> Option<SharedFilter> {
    let precision = match super::maximum_level(filter.destination())? {
        255 => Precision::U8,
        _ => Precision::U16,
    };
    Some(match filter {
        GrayFilter::DirectionalWarp { source, map, sampling } => SharedFilter::Warp { source, map, uv_step: sampling.step, repeat: sampling.tiling, precision },
        GrayFilter::Switch { foreground, background, opacity, .. } => SharedFilter::Blend { foreground, background, opacity, precision },
    })
}

impl BlurDevice {
    pub(super) fn filters(&mut self, inputs: &[&Image], filters: &[GrayFilter], grid: &Image, cancelled: &dyn Fn() -> bool) -> Option<(Image, BlurExecution)> {
        let start = Instant::now();
        self.release_expired_inputs();
        let device = &self.opened.device;
        let limits = device.limits();
        let plane_bytes = super::plane_bytes(grid) as u64;
        let largest = inputs.iter().fold(plane_bytes, |largest, image| largest.max(super::plane_bytes(image) as u64));
        if filters.is_empty()
            || largest > limits.max_buffer_size.min(limits.max_storage_buffer_binding_size)
            || grid.width().max(grid.height()).div_ceil(WORKGROUP_SIDE) > limits.max_compute_workgroups_per_dimension
            || self.opened.health.fault().is_some()
        {
            return None;
        }

        let operations: Vec<_> = filters.iter().copied().map(shared_filter).collect::<Option<_>>()?;
        let plan = FilterPlan::new(inputs.len(), &operations, inputs.len().checked_add(operations.len())?.checked_sub(1)?)?;

        // The shared plan reuses a scratch plane only after its last read
        const SCRATCH_BYTES: u64 = 4 * super::MAX_PLANE_BYTES as u64;
        if plane_bytes.checked_mul(plan.working_planes() as u64)? > SCRATCH_BYTES {
            return None;
        }

        // Validate only the external planes that survive pruning
        let mut used = vec![false; inputs.len()];
        for slot in plan.passes().iter().flat_map(|pass| pass.sources) {
            if let Some(flag) = used.get_mut(slot) {
                *flag = true;
            }
        }
        let budget = 2 * super::MAX_PLANE_BYTES as u64;
        let mut distinct = HashMap::new();
        let mut bytes = 0;
        for (index, image) in inputs.iter().enumerate().filter(|(i, _)| used[*i]) {
            let backing = image.pixel_allocation().0;
            if let std::collections::hash_map::Entry::Vacant(entry) = distinct.entry(backing.as_ptr().cast::<()>()) {
                entry.insert(index);
                bytes += super::plane_bytes(image) as u64;
                if bytes > budget {
                    return None;
                }
            }
        }
        // Packed codes are normalized. Check every new float input before uploading any plane
        for &index in distinct.values() {
            let image = inputs[index];
            if cancelled() || (self.resident(image).is_none() && !image.is_portable_unorm()) {
                return None;
            }
        }

        let mut input_upload_bytes = 0;
        let mut reused_input_bytes = 0;
        let mut buffers: Vec<Option<wgpu::Buffer>> = Vec::with_capacity(inputs.len() + plan.working_planes());
        for (index, image) in inputs.iter().enumerate() {
            if !used[index] {
                buffers.push(None);
                continue;
            }

            let prior = *distinct.get(&image.pixel_allocation().0.as_ptr().cast::<()>())?;
            if prior != index {
                let alias: &Option<wgpu::Buffer> = buffers.get(prior)?;
                buffers.push(alias.clone());
                continue;
            }
            let input = if let Some(existing) = self.resident(image) {
                reused_input_bytes += existing.size();
                existing.clone()
            } else {
                if cancelled() {
                    return None;
                }

                input_upload_bytes += super::plane_bytes(image) as u64;
                super::upload_plane(device, "Grayscale filter input", image)?
            };
            buffers.push(Some(input));
        }

        let buffer = |label, size, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false });
        let timestamps_fit = plane_bytes + 2 * wgpu::QUERY_SIZE as u64 <= limits.max_buffer_size;
        let queries = (timestamps_fit && device.features().contains(wgpu::Features::TIMESTAMP_QUERY))
            .then(|| device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("Filter timestamps"), ty: wgpu::QueryType::Timestamp, count: 2 }));
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut scratch = std::mem::take(&mut self.scratch);
        for _ in 0..plan.working_planes() {
            if cancelled() {
                return None;
            }

            buffers.push(Some(scratch.take(device, "Grayscale filter plane", plane_bytes)));
        }
        for (index, pass) in plan.passes().iter().enumerate() {
            if cancelled() {
                return None;
            }

            let [a, b] = pass.sources;
            let source = inputs.get(pass.filter.inputs()[0]).copied().unwrap_or(grid);
            let (entry, pipeline, step, tile) = match pass.filter {
                SharedFilter::Warp { uv_step, repeat, .. } => ("warp", &mut self.warp_pipeline, uv_step, repeat),
                SharedFilter::Blend { opacity, .. } => ("blend_switch", &mut self.switch_pipeline, [opacity, 0.0], [false; 2]),
            };
            let pipeline = pipeline.get_or_insert_with(|| {
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("Grayscale filters"),
                    source: wgpu::ShaderSource::Wgsl(
                        concat!(include_str!("warp.wgsl"), include_str!("normalized_address.wgsl"), include_str!("normalized.wgsl")).into(),
                    ),
                });
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(entry),
                    layout: None,
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: None,
                })
            });
            let settings = [
                source.width(),
                source.height(),
                grid.width(),
                grid.height(),
                step[0].to_bits(),
                step[1].to_bits(),
                u32::from(tile[0]) | (u32::from(tile[1]) << 1),
                pass.filter.precision().maximum(),
            ];
            let uniform = super::initialized_buffer(device, "Grayscale filter settings", Usage::UNIFORM, bytemuck::cast_slice(&settings))?;
            let bound = [&uniform, buffers.get(a)?.as_ref()?, buffers.get(b)?.as_ref()?, buffers.get(pass.destination)?.as_ref()?, &self.normalized];
            let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(entry),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &std::array::from_fn::<_, 5, _>(|slot| wgpu::BindGroupEntry { binding: slot as u32, resource: bound[slot].as_entire_binding() }),
            });
            let first = (index == 0).then_some(0);
            let last = (index + 1 == plan.passes().len()).then_some(1);
            let timestamp_writes = queries.as_ref().filter(|_| first.is_some() || last.is_some()).map(|query_set| wgpu::ComputePassTimestampWrites {
                query_set,
                beginning_of_pass_write_index: first,
                end_of_pass_write_index: last,
            });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some(entry), timestamp_writes });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &bindings, &[]);
                pass.dispatch_workgroups(grid.width().div_ceil(WORKGROUP_SIDE), grid.height().div_ceil(WORKGROUP_SIDE), 1);
            }
        }
        let output = buffers.get_mut(plan.output())?.take()?;
        let timestamp_bytes = if queries.is_some() { 2 * wgpu::QUERY_SIZE as u64 } else { 0 };
        let readback = buffer("Grayscale filter readback", plane_bytes + timestamp_bytes, Usage::MAP_READ | Usage::COPY_DST);
        encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, plane_bytes);
        if let Some(queries) = queries {
            let resolved = buffer("Filter query resolve", timestamp_bytes, Usage::QUERY_RESOLVE | Usage::COPY_SRC);
            encoder.resolve_query_set(&queries, 0..2, &resolved, 0);
            encoder.copy_buffer_to_buffer(&resolved, 0, &readback, plane_bytes, timestamp_bytes);
        }
        if cancelled() || self.opened.health.fault().is_some() {
            return None;
        }

        let dispatches = u32::try_from(plan.passes().len()).ok()?;
        let submitted = Instant::now();
        let index = self.submit_plane(encoder, plane_bytes * plan.working_planes() as u64, cancelled)?;
        let job = BlurSubmission {
            plane_bytes,
            submitted,
            dispatches,
            input_upload_bytes,
            reused_input_bytes,
            device_copy_bytes: 0,
            window_uploads: 0,
            index,
            readback: Some(readback),
            output,
        };
        let result = self.finish(job, start, [grid.width(), grid.height()], grid.kind(), cancelled)?;
        for plane in buffers.drain(inputs.len()..).flatten() {
            self.scratch.recycle(plane);
        }

        if let [first, second] = inputs
            && let (Some(a), Some(b)) = (buffers[0].take(), buffers[1].take())
        {
            self.remember_warp_inputs((first, a), (second, b));
        }
        Some(result)
    }
}

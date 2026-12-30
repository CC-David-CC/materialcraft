use super::{
    blur_device::BlurDevice, buffer_plane::BufferPlane, function_device::scoped, fx_map_float_plane::FxMapFloatPlane, fx_map_pipelines::FxMapPipelines,
    initialized_buffer, upload_plane,
};
use craft_texture::Kind;
use materialcraft_core::OutputFormat;
use materialcraft_nodes::{
    MAX_IMAGE_INPUTS,
    atomic::{BlurExecution, MaterialInput},
    pattern::{BLOCK_STATUS_BYTES, GpuTraversal, TILE_SIDE, TRAVERSAL_WORDS},
};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};
use wgpu::BufferUsages as Usage;

type DrawRecord = [u32; TRAVERSAL_WORDS];

impl BlurDevice {
    pub(super) fn fx_map_traversal(&mut self, job: &GpuTraversal<'_>, cancel: Option<&AtomicBool>) -> Option<(Vec<DrawRecord>, BlurExecution)> {
        let cancelled = || cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));
        let start = Instant::now();
        let device = &self.opened.device.clone();
        let limits = device.limits();
        let limit = super::ordinary_limit(&limits);
        let output_bytes = u64::from(job.max_records) * size_of::<DrawRecord>() as u64;
        let storage_bytes = output_bytes.checked_add(job.state_bytes)?;
        let parameters = bytemuck::cast_slice(&job.constants);
        if cancelled()
            || job.max_records == 0
            || parameters.is_empty()
            || limits.max_storage_buffers_per_shader_stage < 4
            || storage_bytes.max(parameters.len() as u64) > limit
        {
            return None;
        }

        let mut descriptors = [[0_u32; 4]; MAX_IMAGE_INPUTS];
        let mut words = 0_u64;
        for &(slot, input, format) in &job.sampled_images {
            let [width, height] = input.size();
            let channels = input.kind().channels() as u32;

            // Match UniformSample::filter, including unquantized inherited formats
            let maximum = match format {
                OutputFormat::U8 => 255,
                OutputFormat::U16 => 65535,
                _ => 0,
            };
            let descriptor = descriptors.get_mut(slot)?;
            if descriptor[1] != 0 || width == 0 || height == 0 {
                return None;
            }

            *descriptor = [u32::try_from(words).ok()?, width, height, channels | (maximum << 3)];
            words = words.checked_add((u64::from(width) * u64::from(height)).checked_mul(u64::from(channels))?)?;
        }
        let atlas_bytes = words.max(1).checked_mul(4)?;
        if atlas_bytes > limit || words > u64::from(u32::MAX) {
            return None;
        }

        let pipeline = self.traversal.pipeline(device, &job.source, 4, "traverse", || job.source.to_string())?;
        let mut stats = BlurExecution {
            adapter: self.name.clone(),
            dispatches: 0,
            input_upload_bytes: (parameters.len() + size_of_val(&descriptors)) as u64,
            reused_input_bytes: 0,
            device_copy_bytes: 0,
            readback_bytes: 0,
            window_uploads: 0,
            setup_ms: 0.0,
            encode_ms: 0.0,
            submit_to_host_ms: 0.0,
            device_pass_ms: None,
        };

        // Dynamic iterations can reserve thousands of visits for only a few draws.
        // Keep the full device buffer, but transfer a prefix with room for modest growth.
        let previous = job.previous_records.load(Ordering::Relaxed);
        let prefix = previous.saturating_add(previous / 4).clamp(1, job.max_records);
        let staging = |size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("FX-Map draw readback"),
                size,
                usage: Usage::COPY_DST | Usage::MAP_READ,
                mapped_at_creation: false,
            })
        };
        let (mut encoder, mut readback, settings, output, atlas, images) = scoped(device, || {
            let mut encoder = device.create_command_encoder(&Default::default());
            let mut atlas = None;
            let make_atlas = || {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("FX-Map sampled inputs"),
                    size: atlas_bytes,
                    usage: Usage::STORAGE | Usage::COPY_DST,
                    mapped_at_creation: false,
                })
            };
            for &(slot, input, _) in &job.sampled_images {
                if cancelled() {
                    return None;
                }

                let [offset, width, height, _] = descriptors[slot];
                let (buffer, packed) = match input {
                    MaterialInput::Host(image) => {
                        let buffer = upload_plane(device, "FX-Map sampled input", image)?;
                        stats.input_upload_bytes += buffer.size();
                        (buffer, false)
                    }
                    MaterialInput::Device(image) => {
                        let float = image.plane.as_any().downcast_ref::<FxMapFloatPlane>();
                        let storage = float.map_or(&image.plane, |plane| &plane.stored);
                        let plane = storage.as_any().downcast_ref::<BufferPlane>()?;
                        if &plane.device != device || plane.health.fault().is_some() {
                            return None;
                        }

                        stats.reused_input_bytes += plane.buffer.size();
                        (plane.buffer.clone(), float.is_none() && image.kind == Kind::Color)
                    }
                };
                let bytes = u64::from(width) * u64::from(height) * input.kind().channels() as u64 * 4;
                if buffer.size() != if packed { bytes / 2 } else { bytes } {
                    return None;
                }

                // A single float image already has the sampler's layout
                if !packed && job.sampled_images.len() == 1 {
                    atlas = Some(buffer);
                    break;
                }

                let target = atlas.get_or_insert_with(make_atlas);
                if !packed {
                    encoder.copy_buffer_to_buffer(&buffer, 0, target, u64::from(offset) * 4, bytes);
                    stats.device_copy_bytes += bytes;
                    continue;
                }

                let groups = [width, height].map(|side| side.div_ceil(TILE_SIDE));
                if groups.into_iter().any(|count| count > limits.max_compute_workgroups_per_dimension) {
                    return None;
                }

                let upload = self.fx_map_pipeline.get_or_insert_with(|| FxMapPipelines::new(device)).upload(device);
                let params = [[width, height, offset, 0], [0; 4], [0; 4]];
                let settings = initialized_buffer(device, "FX-Map sampler unpack", Usage::UNIFORM, bytemuck::bytes_of(&params))?;
                stats.input_upload_bytes += settings.size();
                dispatch(device, &mut encoder, upload, [&settings, &buffer, target, &self.normalized], groups);
                stats.dispatches += 1;
            }

            let atlas = atlas.unwrap_or_else(make_atlas);
            let settings = initialized_buffer(device, "FX-Map traversal constants", Usage::STORAGE, parameters)?;
            let images = initialized_buffer(device, "FX-Map sampled slots", Usage::STORAGE, bytemuck::cast_slice(&descriptors))?;
            let output = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("FX-Map draw records"),
                size: storage_bytes,
                usage: Usage::STORAGE | Usage::COPY_SRC | Usage::COPY_DST,
                mapped_at_creation: false,
            });

            let readback = staging(u64::from(prefix) * size_of::<DrawRecord>() as u64);
            Some((encoder, readback, settings, output, atlas, images))
        })?;
        stats.encode_ms = start.elapsed().as_secs_f64() * 1000.0;

        let submitted = Instant::now();
        let mut records = vec![[0u32; TRAVERSAL_WORDS]];
        loop {
            if cancelled() {
                return None;
            }

            if job.quadrant_groups != 0 {
                // Reset the per-block status, retaining the device-side subtree counter
                encoder.clear_buffer(&output, 0, Some(BLOCK_STATUS_BYTES));
            }
            dispatch(device, &mut encoder, &pipeline, [&settings, &output, &atlas, &images], [job.quadrant_groups.max(1), 1]);
            encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, readback.size());
            stats.dispatches += 1;
            stats.readback_bytes += readback.size();
            let (finished, missing) = self.read_checked(encoder, &readback, &cancelled, |bytes| {
                let block: &[DrawRecord] = bytemuck::try_cast_slice(bytes).ok()?;
                let header = block.first()?;
                let n = header[0] as usize;
                if !matches!(header[1], 1 | 2)
                    || n == 0
                    || n >= job.max_records as usize
                    || (records.len() - 1).checked_add(n)? > job.visit_limit
                    || cancelled()
                {
                    return None;
                }

                records[0][2] |= header[2];
                let available = n.min(block.len() - 1);
                records.extend_from_slice(&block[1..1 + available]);
                Some((header[1] == 1, n - available))
            })?;
            if missing != 0 {
                // Fetch the tail before another dispatch can overwrite this block.
                let bytes = missing as u64 * size_of::<DrawRecord>() as u64;
                let tail = scoped(device, || Some(staging(bytes)))?;
                let mut copy = device.create_command_encoder(&Default::default());
                copy.copy_buffer_to_buffer(&output, readback.size(), &tail, 0, bytes);
                self.read_checked(copy, &tail, &cancelled, |bytes| {
                    records.extend_from_slice(bytemuck::try_cast_slice(bytes).ok()?);
                    Some(())
                })?;
                stats.readback_bytes += bytes;
            }
            if finished {
                break;
            }

            if readback.size() != output_bytes {
                readback = scoped(device, || Some(staging(output_bytes)))?;
            }
            encoder = device.create_command_encoder(&Default::default());
        }
        records[0][0] = u32::try_from(records.len() - 1).ok()?;
        records[0][1] = 1;
        job.previous_records.store(records[0][0].saturating_add(1), Ordering::Relaxed);
        stats.submit_to_host_ms = submitted.elapsed().as_secs_f64() * 1000.0;
        Some((records, stats))
    }
}

fn dispatch(device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::ComputePipeline, buffers: [&wgpu::Buffer; 4], groups: [u32; 2]) {
    let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("FX-Map traversal"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &std::array::from_fn::<_, 4, _>(|slot| wgpu::BindGroupEntry { binding: slot as u32, resource: buffers[slot].as_entire_binding() }),
    });
    let mut pass = encoder.begin_compute_pass(&Default::default());
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bindings, &[]);
    pass.dispatch_workgroups(groups[0], groups[1], 1);
}

use super::{blur_source::BlurSource, filter_gpu::FilterGpu};
use super::{blur_submission::BlurSubmission, blur_windows::BlurWindows};
use craft_gpu_device::{Opened, Preference, Request};
use craft_texture::{Image, ImageBacking, Kind};
use materialcraft_nodes::atomic::{BlurAxis, BlurExecution};
use std::time::Instant;

pub(super) const WORKGROUP_SIDE: u32 = 8;

// Level zero of a blur pass, read in place from the source plane or from a copy in the pyramid
const BOUND_BASE: &str =
    "@group(0) @binding(5) var<storage, read> base_plane: array<f32>;\nfn base_value(element: u32) -> f32 { return base_plane[element]; }\n";
const COPIED_BASE: &str = "fn base_value(element: u32) -> f32 { return pyramid[element]; }\n";

pub(super) fn filter_instance() -> Option<wgpu::Instance> {
    crate::native_gpu_instance().ok()
}

pub(super) struct BlurDevice {
    pub opened: FilterGpu,
    pub(super) preview_memory: Option<std::sync::Arc<std::sync::Mutex<super::preview_memory::PreviewMemory>>>,
    windows: BlurWindows,
    layout: wgpu::BindGroupLayout,
    pub(super) name: String,
    pipeline: wgpu::ComputePipeline,
    /// The pipeline reads level zero from a separate read-only binding instead of a pyramid copy.
    bound_base: bool,
    pub(super) normalized: wgpu::Buffer,
    shear_pipeline: Option<wgpu::ComputePipeline>,
    color_pipeline: Option<wgpu::ComputePipeline>,
    pub(super) warp_pipeline: Option<wgpu::ComputePipeline>,
    pub(super) switch_pipeline: Option<wgpu::ComputePipeline>,
    pub(super) fx_map_pipeline: Option<super::fx_map_pipelines::FxMapPipelines>,
    pub(super) quadrants: Option<super::fx_map_resident::QuadrantPipelines>,
    pub(super) traversal: super::function_device::FunctionDevice,
    pub(super) pixel_pipelines: super::function_device::FunctionDevice,
    pub(super) mipmaps: super::fx_map_bitmap::MipCache,
    pub(super) resizes: super::material_device::ResizeCache,
    pub(super) material_device: Option<super::material_device::MaterialDevice>,
    pub(super) material_thumbnail: std::sync::Arc<std::sync::OnceLock<wgpu::ComputePipeline>>,
    pub(super) material_mean: std::sync::Arc<std::sync::OnceLock<wgpu::ComputePipeline>>,
    pub(super) material_histogram: std::sync::Arc<std::sync::OnceLock<wgpu::ComputePipeline>>,
    pub(super) relief_pipelines: std::sync::Arc<std::sync::OnceLock<crate::gpu_viewport::relief::ReliefPipelines>>,
    last: Option<(ImageBacking, wgpu::Buffer)>,
    warp_inputs: Vec<(ImageBacking, wgpu::Buffer)>,
    pub(super) scratch: super::scratch_planes::ScratchPlanes,
    queued_bytes: u64,
    pending_drain: Option<wgpu::SubmissionIndex>,
}

impl BlurDevice {
    pub fn open(force: bool) -> Result<Self, super::filter_device_state::SetupFailure> {
        use super::filter_device_state::SetupFailure;
        let instance = filter_instance().ok_or(SetupFailure::Unavailable)?;
        let timestamps = std::env::var_os("MATERIALCRAFT_COMPUTE_TIMESTAMPS").is_some_and(|value| value == "1");
        let optional_features = if timestamps { wgpu::Features::TIMESTAMP_QUERY } else { wgpu::Features::empty() };
        let opened =
            craft_gpu_device::open(&instance, None, &Preference::Auto, &Request { label: Some("MaterialCraft blur"), optional_features, ..Default::default() })
                .map_err(|e| if matches!(e, craft_gpu_device::OpenError::NoDevice(_)) { SetupFailure::Retry } else { SetupFailure::Unavailable })?;
        Self::from_opened(opened, force)
    }

    pub(super) fn from_opened(opened: Opened, force: bool) -> Result<Self, super::filter_device_state::SetupFailure> {
        Self::from_gpu(FilterGpu { info: opened.adapter.get_info(), device: opened.device, queue: opened.queue, health: opened.health }, force)
    }

    pub(super) fn from_gpu(opened: FilterGpu, force: bool) -> Result<Self, super::filter_device_state::SetupFailure> {
        use super::filter_device_state::SetupFailure;
        let backend = opened.info.backend;
        if !(backend == wgpu::Backend::Vulkan
            || cfg!(windows) && backend == wgpu::Backend::Dx12
            || cfg!(target_os = "macos") && backend == wgpu::Backend::Metal)
            || (!force && opened.info.device_type == wgpu::DeviceType::Cpu)
        {
            return Err(SetupFailure::Unavailable);
        }

        let device = &opened.device;
        let limits = device.limits();
        if limits.max_storage_buffers_per_shader_stage < 4
            || limits.max_compute_invocations_per_workgroup < WORKGROUP_SIDE.pow(2)
            || limits.max_compute_workgroup_size_x.min(limits.max_compute_workgroup_size_y) < WORKGROUP_SIDE
            || limits.max_storage_buffer_binding_size < (1 << 16) * size_of::<f32>() as u64
        {
            return Err(SetupFailure::Unavailable);
        }

        // Every storage binding of the entry point counts against the stage limit
        // A device with four storage slots compiles the variant that copies level zero into the pyramid
        let bound_base = limits.max_storage_buffers_per_shader_stage >= 5;
        let base = if bound_base { BOUND_BASE } else { COPIED_BASE };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("MaterialCraft blur"),
            source: wgpu::ShaderSource::Wgsl(
                [include_str!("blur.wgsl"), base, include_str!("normalized_address.wgsl"), include_str!("normalized.wgsl")].concat().into(),
            ),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Blur passes"),
            entries: &(0..if bound_base { 6 } else { 5 })
                .map(|i| wgpu::BindGroupLayoutEntry {
                    binding: i,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: if i == 0 { wgpu::BufferBindingType::Uniform } else { wgpu::BufferBindingType::Storage { read_only: i >= 3 } },
                        has_dynamic_offset: i == 0,
                        min_binding_size: None,
                    },
                    count: None,
                })
                .collect::<Vec<_>>(),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Blur passes"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("MaterialCraft blur"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("blur"),
            compilation_options: Default::default(),
            cache: None,
        });
        if let Some(fault) = opened.health.fault() {
            return Err(if fault.is_lost() || fault.is_out_of_memory() { SetupFailure::Retry } else { SetupFailure::Unavailable });
        }

        // The float returned by division on the CPU is part of the stored-channel contract
        let levels: Vec<f32> = (0..=u16::MAX).map(|level| f32::from(level) / f32::from(u16::MAX)).collect();
        let normalized = super::initialized_buffer(device, "Normalized channel values", wgpu::BufferUsages::STORAGE, bytemuck::cast_slice(&levels))
            .ok_or(SetupFailure::Retry)?;
        let name = format!("{:?} / {}", opened.info.backend, opened.info.name);
        Ok(Self {
            opened,
            preview_memory: None,
            name,
            pipeline,
            bound_base,
            layout,
            windows: BlurWindows::default(),
            normalized,
            shear_pipeline: None,
            color_pipeline: None,
            warp_pipeline: None,
            switch_pipeline: None,
            fx_map_pipeline: None,
            quadrants: None,
            traversal: Default::default(),
            pixel_pipelines: Default::default(),
            mipmaps: Default::default(),
            resizes: Default::default(),
            material_device: None,
            material_thumbnail: Default::default(),
            material_mean: Default::default(),
            material_histogram: Default::default(),
            relief_pipelines: Default::default(),
            last: None,
            warp_inputs: Vec::new(),
            scratch: Default::default(),
            queued_bytes: 0,
            pending_drain: None,
        })
    }

    /// Large graphs can enqueue gigabytes of transient storage before the first readback.
    /// Drain periodically so completed scratch buffers can be reused by the next batch.
    pub(super) fn submit_plane(&mut self, encoder: wgpu::CommandEncoder, bytes: u64, cancelled: &dyn Fn() -> bool) -> Option<wgpu::SubmissionIndex> {
        // Bound work awaiting retirement to four full-size planes
        const QUEUE_BUDGET: u64 = 256 << 20;
        self.drain_pending(cancelled)?;
        if cancelled() {
            return None;
        }

        let index = self.opened.queue.submit([encoder.finish()]);
        self.queued_bytes = self.queued_bytes.saturating_add(bytes);
        if self.queued_bytes >= QUEUE_BUDGET {
            self.pending_drain = Some(index.clone());
            self.drain_pending(cancelled)?;
        }
        Some(index)
    }

    /// A checked submission is synchronous on success. If its wait is interrupted,
    /// keep the fence so that a later cook drains the queued work before submitting.
    pub(super) fn read_checked<T>(
        &mut self,
        encoder: wgpu::CommandEncoder,
        readback: &wgpu::Buffer,
        cancelled: &dyn Fn() -> bool,
        decode: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Option<T> {
        self.read_checked_with_budget(encoder, 0, readback, cancelled, decode)
    }

    /// Checked draws share the queue budget with other resident planes.
    pub(super) fn submit_checked_plane(
        &mut self,
        encoder: wgpu::CommandEncoder,
        bytes: u64,
        readback: &wgpu::Buffer,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<()> {
        self.read_checked_with_budget(encoder, bytes, readback, cancelled, |status| (status == [0; 4] && !cancelled()).then_some(()))
    }

    fn read_checked_with_budget<T>(
        &mut self,
        encoder: wgpu::CommandEncoder,
        bytes: u64,
        readback: &wgpu::Buffer,
        cancelled: &dyn Fn() -> bool,
        decode: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Option<T> {
        if self.opened.health.fault().is_some() {
            return None;
        }

        let index = self.submit_plane(encoder, bytes, cancelled)?;
        self.pending_drain = Some(index.clone());
        let result = super::material_device::read_submitted(&self.opened.device, &self.opened.health, index, readback, cancelled, decode);
        if result.is_some() {
            self.pending_drain = None;
            self.queued_bytes = 0;
        }
        result
    }

    // Cancellation leaves the fence in place so the next cook cannot add to the backlog
    pub(super) fn drain_pending(&mut self, cancelled: &dyn Fn() -> bool) -> Option<()> {
        if let Some(index) = &self.pending_drain {
            if !crate::gpu_wait::wait(&self.opened.health, &self.opened.device, index.clone(), crate::gpu_wait::COOK_WAIT, cancelled) {
                return None;
            }

            self.pending_drain = None;
            self.queued_bytes = 0;
        }
        Some(())
    }

    pub fn filter(&mut self, image: &Image, passes: &[BlurAxis], maximum: u32, cancelled: impl Fn() -> bool) -> Option<(Image, BlurExecution)> {
        let start = Instant::now();
        let job = self.submit(image, passes, maximum, &cancelled)?;
        self.finish(job, start, [image.width(), image.height()], image.kind(), cancelled)
    }

    pub(super) fn resident(&self, image: &Image) -> Option<&wgpu::Buffer> {
        self.last.iter().chain(&self.warp_inputs).find(|(owner, _)| owner.matches(image)).map(|(_, buffer)| buffer)
    }

    pub(super) fn remember_warp_inputs(&mut self, source: (&Image, wgpu::Buffer), map: (&Image, wgpu::Buffer)) {
        // The executor already bounds each input plane. Keep the last distinct pair for the next warp at any eligible size
        self.warp_inputs.clear();
        for (image, buffer) in [source, map] {
            if self.warp_inputs.iter().all(|(owner, _)| !owner.matches(image)) {
                self.warp_inputs.push((image.backing(), buffer));
            }
        }
    }

    pub(super) fn trim_storage(&mut self, mut available: u64) {
        self.release_expired_inputs();
        let mut keep = |buffer: &wgpu::Buffer| {
            let Some(left) = available.checked_sub(buffer.size()) else { return false };
            available = left;
            true
        };
        if self.last.as_ref().is_some_and(|(_, buffer)| !keep(buffer)) {
            self.last = None;
        }
        self.warp_inputs.retain(|(_, buffer)| keep(buffer));
        if let Some(material) = &mut self.material_device {
            available = material.trim_uploads(available);
        }
        available = self.mipmaps.trim(available);
        available = self.resizes.trim(available);
        self.scratch.trim(available);
    }

    pub(super) fn release_expired_inputs(&mut self) {
        self.warp_inputs.retain(|(owner, _)| owner.is_live());
        if self.last.as_ref().is_some_and(|(owner, _)| !owner.is_live()) {
            self.last = None;
        }
    }

    pub(super) fn finish(
        &mut self,
        job: BlurSubmission,
        start: Instant,
        [width, height]: [u32; 2],
        kind: Kind,
        cancelled: impl Fn() -> bool,
    ) -> Option<(Image, BlurExecution)> {
        let mut stats = BlurExecution {
            adapter: self.name.clone(),
            dispatches: job.dispatches,
            input_upload_bytes: job.input_upload_bytes,
            reused_input_bytes: job.reused_input_bytes,
            device_copy_bytes: job.device_copy_bytes,
            readback_bytes: job.plane_bytes,
            window_uploads: job.window_uploads,
            setup_ms: 0.0,
            encode_ms: (job.submitted - start).as_secs_f64() * 1000.0,
            submit_to_host_ms: 0.0,
            device_pass_ms: None,
        };
        let submitted = job.submitted;
        let (stored, buffer, device_pass_ms) = job.finish(&self.opened, width, height, kind, cancelled)?;
        self.last = Some((stored.backing(), buffer));
        stats.device_pass_ms = device_pass_ms;
        stats.submit_to_host_ms = submitted.elapsed().as_secs_f64() * 1000.0;
        Some((stored, stats))
    }

    pub(super) fn submit(&mut self, image: &Image, passes: &[BlurAxis], maximum: u32, cancelled: impl Fn() -> bool) -> Option<BlurSubmission> {
        self.release_expired_inputs();
        let resident = self.resident(image).cloned();

        // Caller-supplied planes can carry the integer sampler flag with non-normalized data
        if cancelled() || (resident.is_none() && !image.pixel_allocation().2 && !image.data().iter().all(|value| (0.0..=1.0).contains(value))) {
            return None;
        }

        let source = if let Some(buffer) = &resident { BlurSource::Device(buffer) } else { BlurSource::Host(image) };
        self.submit_source([image.width(), image.height()], image.kind(), source, passes, maximum, &cancelled)
    }

    // Each RGBA texel uses four floats in the pyramid but two packed words on output
    pub(super) fn convert_color(&mut self, size: [u32; 2], source: &wgpu::Buffer, pack: bool, cancelled: &dyn Fn() -> bool) -> Option<wgpu::Buffer> {
        let device = &self.opened.device;
        let pixels = u64::from(size[0]) * u64::from(size[1]);
        let float_stride = size_of::<[f32; 4]>() as u64;
        let packed_stride = size_of::<[u16; 4]>() as u64;
        let (source_stride, destination_stride) = if pack { (float_stride, packed_stride) } else { (packed_stride, float_stride) };
        let bytes = pixels * destination_stride;
        if source.size() != pixels * source_stride || cancelled() {
            return None;
        }

        let pipeline = self.color_pipeline.get_or_insert_with(|| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Blur color storage"),
                source: wgpu::ShaderSource::Wgsl(include_str!("blur_color.wgsl").into()),
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("Blur color storage"),
                layout: None,
                module: &module,
                entry_point: Some("blur_color"),
                compilation_options: Default::default(),
                cache: None,
            })
        });
        let settings = [size[0], size[1], u32::from(pack), 0];
        let uniform = super::initialized_buffer(device, "Blur color layout", wgpu::BufferUsages::UNIFORM, bytemuck::bytes_of(&settings))?;
        let output = self.scratch.take(device, "Blur color plane", bytes);
        let buffers = [&uniform, source, &output, &self.normalized];
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Blur color conversion"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &std::array::from_fn::<_, 4, _>(|index| wgpu::BindGroupEntry { binding: index as u32, resource: buffers[index].as_entire_binding() }),
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut compute = encoder.begin_compute_pass(&Default::default());
            compute.set_pipeline(pipeline);
            compute.set_bind_group(0, &bindings, &[]);
            compute.dispatch_workgroups(size[0].div_ceil(WORKGROUP_SIDE), size[1].div_ceil(WORKGROUP_SIDE), 1);
        }
        self.submit_plane(encoder, bytes, cancelled)?;
        Some(output)
    }

    pub(super) fn blur_sizes(&self, [width, height]: [u32; 2], kind: Kind, passes: &[BlurAxis], sheared: bool, resident_gray: bool) -> Option<(u64, u64)> {
        let bytes = u64::from(width) * u64::from(height) * kind.channels() as u64 * size_of::<f32>() as u64;
        let deepest = passes.iter().map(|axis| reduction_levels(*axis, [width, height], sheared)).max()?;
        let pyramid_bytes = bytes * 2 - (bytes >> deepest);
        let limits = self.opened.device.limits();

        // A bound base keeps every buffer and binding at one plane, since the reduced levels are smaller than level zero
        // The copying variant binds the whole pyramid
        let largest = if self.bound_base { bytes } else { pyramid_bytes };

        // A bound gray input already owns level zero. The axes need at most two writable planes
        let working = if self.bound_base && resident_gray {
            let planes = if sheared || passes.len() > 1 { 2 } else { 1 };
            bytes.saturating_mul(planes).saturating_add((pyramid_bytes - bytes).max(4))
        } else {
            // Include input conversion, scratch, result and color packing alongside the pyramid
            bytes.saturating_mul(4).saturating_add(pyramid_bytes)
        };
        (self.admits_planes(largest, working) && width.max(height).div_ceil(WORKGROUP_SIDE) <= limits.max_compute_workgroups_per_dimension)
            .then_some((bytes, pyramid_bytes))
    }

    pub(super) fn submit_source(
        &mut self,
        [width, height]: [u32; 2],
        kind: Kind,
        source: BlurSource<'_>,
        passes: &[BlurAxis],
        maximum: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<BlurSubmission> {
        if self.opened.health.fault().is_some() {
            return None;
        }

        let (uv_slope, private) = match source {
            BlurSource::Resident { buffer, private, uv_slope } => (uv_slope, private.then_some(buffer)),
            _ => (None, None),
        };
        let sheared = uv_slope.is_some();
        let (bytes, pyramid_bytes) =
            self.blur_sizes([width, height], kind, passes, sheared, kind == Kind::Gray && matches!(source, BlurSource::Resident { .. }))?;
        let limits = self.opened.device.limits();
        let device = &self.opened.device;
        let buffer = |label, size, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false });
        use wgpu::BufferUsages as Usage;

        // A bound base leaves level zero where it is and allocates only the reduced levels
        // Bindings start at offset zero, and the scratch binding is never empty
        let bound = self.bound_base;
        let level_zero = if bound { bytes } else { 0 };
        let mut scratch = std::mem::take(&mut self.scratch);
        let pyramid = scratch.take(device, "Blur pyramid", (pyramid_bytes - level_zero).max(4).next_multiple_of(4));
        let mut plane = |label| scratch.take(device, label, bytes);

        // A shear or level-zero copy consumes the private source before the first axis writes
        let mut output = match private {
            Some(buffer) if sheared || !bound => buffer.clone(),
            _ => plane("Blur output"),
        };
        let timestamps_fit = bytes + 2 * wgpu::QUERY_SIZE as u64 <= limits.max_buffer_size;
        let download = !matches!(source, BlurSource::Resident { .. });
        let queries = (download && timestamps_fit && device.features().contains(wgpu::Features::TIMESTAMP_QUERY))
            .then(|| device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("Blur pass timestamps"), ty: wgpu::QueryType::Timestamp, count: 2 }));
        let timestamp_bytes = if queries.is_some() { 2 * wgpu::QUERY_SIZE as u64 } else { 0 };
        let readback = download.then(|| buffer("Blur readback", bytes + timestamp_bytes, Usage::COPY_DST | Usage::MAP_READ));
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut input_upload_bytes = 0;
        let mut device_copy_bytes = 0;
        let mut window_uploads = 0;
        let mut dispatches = 0;

        // Published planes stay read-only since other consumers may share them
        // A level zero plane this job fills itself is free for the next axis to write
        let (mut base, mut base_owned) = match source {
            BlurSource::Device(previous) | BlurSource::Resident { buffer: previous, uv_slope: None, .. } => {
                if previous.size() < bytes {
                    return None;
                }

                if bound {
                    (previous.clone(), private.is_some())
                } else {
                    encoder.copy_buffer_to_buffer(previous, 0, &pyramid, 0, bytes);
                    device_copy_bytes += bytes;
                    (pyramid.clone(), false)
                }
            }
            BlurSource::Resident { buffer, uv_slope: Some(uv_slope), .. } => {
                let base = if bound { plane("Directional blur sheared base") } else { pyramid.clone() };
                Self::encode_shear(
                    &mut self.shear_pipeline,
                    device,
                    &self.normalized,
                    &mut encoder,
                    [width, height],
                    kind,
                    passes.first()?.horizontal,
                    uv_slope,
                    maximum,
                    buffer,
                    &base,
                    true,
                )?;
                dispatches += 1;
                (base, bound)
            }
            BlurSource::Host(image) => {
                let base = if bound { plane("Blur input") } else { pyramid.clone() };
                let mut staging = self.opened.queue.write_buffer_with(&base, 0, wgpu::BufferSize::new(bytes)?)?;
                let mut offset = 0;
                image.visit_float_samples(|samples| {
                    let bytes = bytemuck::cast_slice(samples);
                    let end = offset + bytes.len();
                    staging.slice(offset..end).copy_from_slice(bytes);
                    offset = end;
                });
                drop(staging);
                input_upload_bytes = bytes;
                (base, bound)
            }
        };

        // Every pass reads its settings from one buffer at a dynamic offset
        const SETTINGS_BYTES: usize = 12 * size_of::<u32>();
        let stride = SETTINGS_BYTES.next_multiple_of(limits.min_uniform_buffer_offset_alignment as usize);
        let levels = |axis: &BlurAxis| (1..=reduction_levels(*axis, [width, height], sheared)).chain(std::iter::once(0));
        let count: usize = passes.iter().map(|axis| levels(axis).count()).sum();
        let size = stride.checked_mul(count)?;
        if size as u64 > limits.max_buffer_size.min(u64::from(u32::MAX)) {
            return None;
        }

        let base_elements = u32::try_from(level_zero / size_of::<f32>() as u64).ok()?;
        let mut settings = vec![0u8; size];
        for (slot, (axis, level)) in settings.chunks_exact_mut(stride).zip(passes.iter().flat_map(|axis| levels(axis).map(move |level| (axis, level)))) {
            let words = [
                width,
                height,
                kind.channels() as u32,
                u32::from(axis.horizontal),
                level,
                u32::from(level != 0),
                maximum,
                if !sheared && axis.is_short() { 1.0_f32 } else { 0.5 / (0.5 + axis.reach) }.to_bits(),
                u32::from(uv_slope.is_some()),
                base_elements,
                0,
                0,
            ];
            slot[..SETTINGS_BYTES].copy_from_slice(bytemuck::cast_slice(&words));
        }
        let uniform = super::initialized_buffer(device, "Blur settings", Usage::UNIFORM, &settings)?;
        let mut pass_index = 0u32;

        // A bound base alternates two planes, since one pass cannot read and write the same buffer
        for (index, axis) in passes.iter().enumerate() {
            if cancelled() {
                return None;
            }
            if index != 0 {
                if bound {
                    let next = if base_owned { base } else { plane("Blur output") };
                    base = std::mem::replace(&mut output, next);
                    base_owned = true;
                } else {
                    encoder.copy_buffer_to_buffer(&output, 0, &pyramid, 0, bytes);
                    device_copy_bytes += bytes;
                }
            }
            let length = if axis.horizontal { width } else { height };
            let (windows, uploaded) = self.windows.get(device, *axis, length, uv_slope)?;
            window_uploads += u32::from(uploaded);

            let settings_binding = wgpu::BufferBinding { buffer: &uniform, offset: 0, size: wgpu::BufferSize::new(SETTINGS_BYTES as u64) };
            let mut entries = vec![wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(settings_binding) }];
            entries.extend(
                [&pyramid, &output, &windows, &self.normalized]
                    .into_iter()
                    .zip(1..)
                    .map(|(buffer, binding)| wgpu::BindGroupEntry { binding, resource: buffer.as_entire_binding() }),
            );
            if bound {
                // A shared source can be larger than this plane, so bind only the plane
                let level_zero_plane = wgpu::BufferBinding { buffer: &base, offset: 0, size: wgpu::BufferSize::new(bytes) };
                entries.push(wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Buffer(level_zero_plane) });
            }
            let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("Blur axis"), layout: &self.layout, entries: &entries });

            // Separate dispatches publish each mip before the next reads it
            for level in levels(axis) {
                let beginning = (pass_index == 0).then_some(0);
                let end = (index + 1 == passes.len() && level == 0).then_some(1);
                let timestamp_writes = queries.as_ref().filter(|_| beginning.is_some() || end.is_some()).map(|query_set| wgpu::ComputePassTimestampWrites {
                    query_set,
                    beginning_of_pass_write_index: beginning,
                    end_of_pass_write_index: end,
                });
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("Blur"), timestamp_writes });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &bindings, &[pass_index * stride as u32]);
                pass_index += 1;
                let (w, h) = if axis.horizontal { (width >> level, height) } else { (width, height >> level) };
                dispatches += 1;
                pass.dispatch_workgroups(w.div_ceil(WORKGROUP_SIDE), h.div_ceil(WORKGROUP_SIDE), 1);
            }
        }

        let (output, spare) = if let Some(slope) = uv_slope {
            // A level zero plane this job filled itself is no longer read, so the final shear writes into it
            let final_plane = if base_owned { base } else { buffer("Directional blur output", bytes, Usage::STORAGE | Usage::COPY_SRC) };
            Self::encode_shear(
                &mut self.shear_pipeline,
                device,
                &self.normalized,
                &mut encoder,
                [width, height],
                kind,
                passes.first()?.horizontal,
                slope,
                maximum,
                &output,
                &final_plane,
                false,
            )?;
            dispatches += 1;
            (final_plane, Some(output))
        } else {
            (output, base_owned.then_some(base))
        };
        if let Some(readback) = &readback {
            encoder.copy_buffer_to_buffer(&output, 0, readback, 0, bytes);
            if let Some(queries) = &queries {
                let resolved = buffer("Blur query resolve", timestamp_bytes, Usage::QUERY_RESOLVE | Usage::COPY_SRC);
                encoder.resolve_query_set(queries, 0..2, &resolved, 0);
                encoder.copy_buffer_to_buffer(&resolved, 0, readback, bytes, timestamp_bytes);
            }
        }
        if cancelled() || self.opened.health.fault().is_some() {
            return None;
        }
        let submitted = Instant::now();
        let index = self.submit_plane(encoder, bytes + pyramid_bytes, cancelled)?;
        if let Some(spare) = spare {
            self.scratch.recycle(spare);
        }
        self.scratch.recycle(pyramid);

        Some(BlurSubmission {
            index,
            readback,
            output,
            plane_bytes: bytes,
            submitted,
            dispatches,
            input_upload_bytes,
            reused_input_bytes: bytes - input_upload_bytes,
            device_copy_bytes,
            window_uploads,
        })
    }

    fn encode_shear(
        pipeline: &mut Option<wgpu::ComputePipeline>,
        device: &wgpu::Device,
        normalized: &wgpu::Buffer,
        encoder: &mut wgpu::CommandEncoder,
        size: [u32; 2],
        kind: Kind,
        horizontal: bool,
        uv_slope: f32,
        maximum: u32,
        source: &wgpu::Buffer,
        output: &wgpu::Buffer,
        forward: bool,
    ) -> Option<()> {
        let pipeline = pipeline.get_or_insert_with(|| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Directional blur shear"),
                source: wgpu::ShaderSource::Wgsl(
                    concat!(include_str!("blur_shear.wgsl"), include_str!("normalized_address.wgsl"), include_str!("normalized.wgsl")).into(),
                ),
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("Directional blur shear"),
                layout: None,
                module: &module,
                entry_point: Some("shear"),
                compilation_options: Default::default(),
                cache: None,
            })
        });
        let slope = if forward { uv_slope } else { -uv_slope };
        let settings = [size[0], size[1], u32::from(horizontal), u32::from(forward), slope.to_bits(), maximum, kind.channels() as u32, 0];
        let uniform = super::initialized_buffer(device, "Directional blur shear settings", wgpu::BufferUsages::UNIFORM, bytemuck::bytes_of(&settings))?;
        let buffers = [&uniform, source, output, normalized];
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Directional blur shear"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &std::array::from_fn::<_, 4, _>(|index| wgpu::BindGroupEntry { binding: index as u32, resource: buffers[index].as_entire_binding() }),
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("Directional blur shear"), timestamp_writes: None });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.dispatch_workgroups(size[0].div_ceil(WORKGROUP_SIDE), size[1].div_ceil(WORKGROUP_SIDE), 1);
        Some(())
    }
}

fn reduction_levels(axis: BlurAxis, size: [u32; 2], sheared: bool) -> u32 {
    if !sheared && axis.is_short() {
        return 0;
    }

    let length = size[usize::from(!axis.horizontal)];
    (((axis.reach + 0.5) * 2.0).ceil() as u32).min(length).ilog2()
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn cancelled_checked_draw_drains_before_the_next_submission() {
    let mut device = BlurDevice::open(true).unwrap();
    let gpu = device.opened.device.clone();
    let submit = |device: &mut BlurDevice, cancel: &dyn Fn() -> bool| {
        let buffer = gpu.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 4,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.create_command_encoder(&Default::default());
        encoder.clear_buffer(&buffer, 0, None);
        device.submit_checked_plane(encoder, buffer.size(), &buffer, cancel)
    };

    let submitted = std::cell::Cell::new(false);
    assert!(submit(&mut device, &|| submitted.replace(true)).is_none());
    assert!(device.pending_drain.is_some());
    assert!(submit(&mut device, &|| true).is_none());
    assert!(device.pending_drain.is_some());

    assert!(submit(&mut device, &|| false).is_some());
    assert!(device.pending_drain.is_none());
    assert_eq!(device.queued_bytes, 0);
}

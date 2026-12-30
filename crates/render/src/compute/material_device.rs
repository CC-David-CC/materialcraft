mod device_gray;

pub(crate) use device_gray::DeviceGray;

mod levels_tables;
mod metal_partitions;
mod pipelines;

use super::blur_device::{BlurDevice, WORKGROUP_SIDE};
use super::blur_source::BlurSource;
use super::buffer_plane::BufferPlane;
use super::distance_device::DistanceDevice;
use craft_gpu_device::DeviceHealth;
use craft_texture::{Image, ImageBacking, Kind, StoredSamples};
use materialcraft_nodes::atomic::{BlurExecution, MaterialInput, MaterialPass, MaterialPlane};
use std::{
    sync::{Arc, OnceLock},
    time::Instant,
};
use wgpu::{BufferUsages as Usage, util::DeviceExt};

pub(super) type ResizeCache = super::input_cache::InputCache<([u32; 2], Kind, u32, [bool; 2]), Arc<dyn MaterialPlane>>;

const GRAY_FLOAT: u32 = 1;
const RGBA_FLOAT: u32 = 2;
const RGBA_WORDS: u32 = 3;
const RGBA_BYTES: u32 = 4;
const GRAY_WORDS: u32 = 5;
const GRAY_BYTES: u32 = 6;

// Each storage word carries four bytes or two short codes in sample order
fn material_samples(image: &Image) -> (u32, &[u8]) {
    let gray = image.is_gray();
    match image.stored_samples() {
        StoredSamples::U8(codes) => (if gray { GRAY_BYTES } else { RGBA_BYTES }, codes),
        StoredSamples::U16(codes) => (if gray { GRAY_WORDS } else { RGBA_WORDS }, bytemuck::cast_slice(codes)),
        _ => (if gray { GRAY_FLOAT } else { RGBA_FLOAT }, bytemuck::cast_slice(image.data())),
    }
}

pub(super) struct MaterialDevice {
    module: Option<wgpu::ShaderModule>,
    scalar: super::function_device::FunctionDevice,
    distance: Option<DistanceDevice>,
    pipelines: pipelines::Pipelines,
    empty: wgpu::Buffer,
    uploads: Vec<(ImageBacking, wgpu::Buffer)>,
    levels: levels_tables::LevelsTables,
    reciprocal: wgpu::Buffer,
}

/// The storage plane for a viewport using the very same wgpu device.
pub(crate) fn resident_plane<'a>(image: &'a materialcraft_nodes::atomic::MaterialImage, device: &wgpu::Device) -> Option<(&'a wgpu::Buffer, u32)> {
    let float = image.plane.as_any().downcast_ref::<super::fx_map_float_plane::FxMapFloatPlane>();
    let plane = float.map_or(&image.plane, |fx| &fx.stored).as_any().downcast_ref::<BufferPlane>()?;
    let layout = plane.display_layout(float.is_some());
    (&plane.device == device && plane.health.is_ok() && image.size == plane.size && image.kind == plane.kind).then_some((&plane.buffer, layout))
}

/// [`MaterialPlane::reduced_gray`] without the readback: the plane reduced to at most `side`
/// texels a side, left on the device. A plane within the side is kept at its size, which that read
/// leaves to the host; `None` for a plane that is not resident or not a whole multiple of the side
pub(crate) fn reduced_gray_on_device(image: &materialcraft_nodes::atomic::MaterialImage, side: u32) -> Option<DeviceGray> {
    let float = image.plane.as_any().downcast_ref::<super::fx_map_float_plane::FxMapFloatPlane>();
    let plane = float.map_or(&image.plane, |fx| &fx.stored).as_any().downcast_ref::<BufferPlane>()?;
    if !(plane.health.is_ok() && image.size == plane.size && image.kind == plane.kind) {
        return None;
    }

    let (encoder, texels, size) = plane.encode_gray_reduction(side, float.is_some())?;
    Some(DeviceGray {
        device: plane.device.clone(),
        queue: plane.queue.clone(),
        health: plane.health.clone(),
        encoder,
        texels,
        size,
        pipelines: plane.relief.clone(),
    })
}

/// A gray plane holding exactly `values` on `device`, for tests that need stored floats no pass would write (NaN)
#[cfg(test)]
pub(crate) fn gray_plane(device: &wgpu::Device, queue: &wgpu::Queue, health: DeviceHealth, size: [u32; 2], values: &[f32]) -> Arc<dyn MaterialPlane> {
    test_plane(device, queue, health, size, Kind::Gray, values)
}

#[cfg(test)]
pub(super) fn test_plane(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    health: DeviceHealth,
    size: [u32; 2],
    kind: Kind,
    values: &[f32],
) -> Arc<dyn MaterialPlane> {
    test_plane_bytes(device, queue, health, size, kind, bytemuck::cast_slice(values))
}

/// Uploads a display fixture in the same buffer layout as a resident U16 cook.
#[cfg(any(test, feature = "test-support"))]
pub fn resident_test_plane(device: &wgpu::Device, queue: &wgpu::Queue, health: DeviceHealth, image: &Image) -> Arc<dyn MaterialPlane> {
    let size = [image.width(), image.height()];
    let kind = image.kind();
    if image.is_gray() {
        return test_plane_bytes(device, queue, health, size, kind, bytemuck::cast_slice(image.data()));
    }

    let scale = f32::from(u16::MAX);
    let codes: Vec<u16> = image.data().iter().map(|&sample| (sample.clamp(0.0, 1.0) * scale).round() as u16).collect();
    test_plane_bytes(device, queue, health, size, kind, bytemuck::cast_slice(&codes))
}

#[cfg(any(test, feature = "test-support"))]
fn test_plane_bytes(device: &wgpu::Device, queue: &wgpu::Queue, health: DeviceHealth, size: [u32; 2], kind: Kind, bytes: &[u8]) -> Arc<dyn MaterialPlane> {
    let stored =
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("Test plane"), contents: bytes, usage: Usage::STORAGE | Usage::COPY_SRC });
    Arc::new(BufferPlane {
        buffer: stored,
        size,
        kind,
        device: device.clone(),
        queue: queue.clone(),
        health,
        thumbnail: Arc::default(),
        histogram: Arc::default(),
        relief: Arc::default(),
        normalized: None,
        mean_pipeline: Arc::default(),
        mean: OnceLock::new(),
    })
}

pub(super) fn map_readback<T>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    health: &DeviceHealth,
    encoder: wgpu::CommandEncoder,
    readback: &wgpu::Buffer,
    cancelled: impl Fn() -> bool,
    decode: impl FnOnce(&[u8]) -> Option<T>,
) -> Option<T> {
    if cancelled() || health.fault().is_some() {
        return None;
    }

    let submission = queue.submit([encoder.finish()]);
    read_submitted(device, health, submission, readback, cancelled, decode)
}

pub(crate) fn read_submitted<T>(
    device: &wgpu::Device,
    health: &DeviceHealth,
    submission: wgpu::SubmissionIndex,
    readback: &wgpu::Buffer,
    cancelled: impl Fn() -> bool,
    decode: impl FnOnce(&[u8]) -> Option<T>,
) -> Option<T> {
    crate::gpu_wait::map_read(health, device, submission, readback, crate::gpu_wait::COOK_WAIT, cancelled)?;
    let mapped = readback.slice(..).get_mapped_range().ok()?;
    let result = decode(&mapped);
    drop(mapped);
    readback.unmap();
    result
}

impl MaterialDevice {
    pub(super) fn trim_uploads(&mut self, limit: u64) -> u64 {
        let mut bytes = self.uploads.iter().map(|(_, buffer)| buffer.size()).sum::<u64>();
        while bytes > limit {
            bytes -= self.uploads.remove(0).1.size();
        }
        self.levels.trim(limit - bytes)
    }

    pub(super) fn new(device: &wgpu::Device, metal: bool) -> Self {
        let (module, pipelines) = if metal {
            (None, pipelines::Pipelines::metal())
        } else {
            let module = pipelines::module(device, pipelines::SOURCE.into());
            let pipelines = pipelines::Pipelines::fused(device, &module);
            (Some(module), pipelines)
        };

        // A fourth lane gives each coefficient triple the array stride required by WGSL uniforms
        let coefficients = materialcraft_nodes::function::gpu_reciprocal_coefficients().map(|[a, b, c]| [a, b, c, 0]);
        let reciprocal = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Material reciprocal coefficients"),
            contents: bytemuck::bytes_of(&coefficients),
            usage: Usage::UNIFORM,
        });

        Self {
            module,
            scalar: Default::default(),
            distance: None,
            pipelines,
            empty: buffer(device, "Unused material input", 16, Usage::STORAGE),
            uploads: Vec::new(),
            levels: Default::default(),
            reciprocal,
        }
    }

    fn prepare_distance(&mut self, device: &wgpu::Device) -> Option<()> {
        if self.distance.is_none() {
            self.distance = Some(super::function_device::scoped(device, || {
                let distance_module;
                let module = if let Some(module) = &self.module {
                    module
                } else {
                    distance_module = pipelines::module(device, pipelines::SOURCE.into());
                    &distance_module
                };

                Some(DistanceDevice::new(device, module))
            })?);
        }

        Some(())
    }

    fn input(&mut self, device: &wgpu::Device, input: MaterialInput<'_>, previous: Option<wgpu::Buffer>, uploaded: &mut u64) -> Option<(u32, wgpu::Buffer)> {
        let host = match input {
            MaterialInput::Device(image) => {
                if let Some(resident) = image.plane.as_any().downcast_ref::<BufferPlane>().filter(|plane| &plane.device == device) {
                    let encoding = if resident.kind == Kind::Gray { GRAY_FLOAT } else { RGBA_WORDS };
                    return Some((encoding, resident.buffer.clone()));
                }

                image.host()?
            }
            MaterialInput::Host(host) => host,
        };
        if !host.integer_sampling() || !host.is_portable_unorm() {
            return None;
        }

        // Legacy blur and warp slots always contain floats, even for packed host images
        if let Some(live) = previous {
            return Some((if host.is_gray() { GRAY_FLOAT } else { RGBA_FLOAT }, live));
        }

        let (encoding, samples) = material_samples(host);
        if let Some((_, live)) = self.uploads.iter().rev().find(|(backing, _)| backing.matches(host)) {
            return Some((encoding, live.clone()));
        }

        let limit = device.limits().max_buffer_size.min(device.limits().max_storage_buffer_binding_size);

        // Include the final storage word in the device limit and upload budget
        let bytes = (samples.len() as u64).next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT);
        if bytes > limit {
            return None;
        }

        let buffer = super::initialized_buffer(device, "Material input", Usage::STORAGE, samples)?;
        *uploaded += bytes;

        // Reuse recent host boundaries without growing the device working set with the document
        const CACHE_BYTES: u64 = 4 * super::MAX_PLANE_BYTES as u64;
        if bytes <= CACHE_BYTES {
            self.trim_uploads(CACHE_BYTES - bytes);
            self.uploads.push((host.backing(), buffer.clone()));
        }
        Some((encoding, buffer))
    }
}

pub(super) fn buffer(device: &wgpu::Device, label: &'static str, size: u64, usage: Usage) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false })
}

impl BlurDevice {
    pub(super) fn device_plane(&self, buffer: wgpu::Buffer, size: [u32; 2], kind: Kind) -> Arc<dyn MaterialPlane> {
        Arc::new(self.buffer_plane(buffer, size, kind))
    }

    pub(super) fn buffer_plane(&self, buffer: wgpu::Buffer, size: [u32; 2], kind: Kind) -> BufferPlane {
        BufferPlane {
            buffer,
            size,
            kind,
            device: self.opened.device.clone(),
            queue: self.opened.queue.clone(),
            health: self.opened.health.clone(),
            thumbnail: Arc::clone(&self.material_thumbnail),
            histogram: Arc::clone(&self.material_histogram),
            relief: Arc::clone(&self.relief_pipelines),
            normalized: Some(self.normalized.clone()),
            mean_pipeline: Arc::clone(&self.material_mean),
            mean: OnceLock::new(),
        }
    }

    pub(super) fn restore_preview(&mut self, image: &Image, cancelled: &dyn Fn() -> bool) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        let start = Instant::now();
        let (layout, samples) = material_samples(image);
        let bytes = samples.len() as u64;

        // Only BufferPlane downloads use these layouts. Float FX-Map accumulators use a different sampler
        if !image.integer_sampling() || !matches!(layout, GRAY_FLOAT | RGBA_WORDS) || !self.admits_planes(bytes, bytes.saturating_mul(2)) || cancelled() {
            return None;
        }

        let input = super::initialized_buffer(&self.opened.device, "Restored preview", Usage::STORAGE | Usage::COPY_SRC, samples)?;

        // Flush mapped staging before restoring another input to the same filter
        self.submit_plane(self.opened.device.create_command_encoder(&Default::default()), bytes, cancelled)?;
        let execution = BlurExecution {
            adapter: self.name.clone(),
            dispatches: 0,
            input_upload_bytes: bytes,
            reused_input_bytes: 0,
            device_copy_bytes: 0,
            readback_bytes: 0,
            window_uploads: 0,
            setup_ms: 0.0,
            encode_ms: start.elapsed().as_secs_f64() * 1000.0,
            submit_to_host_ms: 0.0,
            device_pass_ms: None,
        };
        Some((self.device_plane(input, [image.width(), image.height()], image.kind()), execution))
    }

    pub(super) fn material(
        &mut self,
        pass: &MaterialPass,
        inputs: &[Option<MaterialInput<'_>>],
        size: [u32; 2],
        kind: Kind,
        maximum: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        let start = Instant::now();
        let (pass, properties) = match pass {
            MaterialPass::DynamicProperties { filter, functions } => (filter.as_ref(), Some(functions)),
            _ => (pass, None),
        };

        let blur = match pass {
            MaterialPass::Blur { passes } => Some((passes.as_slice(), None)),
            MaterialPass::AxisBlur { axis } => Some((std::slice::from_ref(axis), None)),
            MaterialPass::ShearedBlur { axis, uv_slope } => Some((std::slice::from_ref(axis), Some(*uv_slope))),
            _ => None,
        };

        if let Some((passes, uv_slope)) = blur {
            let input = inputs.first().copied().flatten()?;
            if input.kind() != kind || input.size() != size {
                return None;
            }

            // Check the larger working layout before allocating or unpacking an RGBA plane
            let (bytes, _) = self.blur_sizes(size, kind, passes, uv_slope.is_some(), kind == Kind::Gray && matches!(input, MaterialInput::Device(_)))?;
            let unpack = kind == Kind::Color && matches!(input, MaterialInput::Device(_));
            let (buffer, private, uploaded, reused) = match input {
                MaterialInput::Device(input) => {
                    let plane = input.plane.as_any().downcast_ref::<BufferPlane>()?;
                    if plane.device != self.opened.device || input.kind != plane.kind || plane.size != size {
                        return None;
                    }

                    let source = if unpack { self.convert_color(size, &plane.buffer, false, cancelled)? } else { plane.buffer.clone() };
                    (source, unpack, 0, plane.buffer.size())
                }
                MaterialInput::Host(image) if image.integer_sampling() && image.is_portable_unorm() => {
                    if let Some(resident) = self.resident(image) {
                        (resident.clone(), false, 0, resident.size())
                    } else {
                        (super::upload_plane(&self.opened.device, "Blur input", image)?, true, bytes, 0)
                    }
                }
                MaterialInput::Host(_) => return None,
            };

            let source = BlurSource::Resident { buffer: &buffer, private, uv_slope };
            let job = self.submit_source(size, kind, source, passes, maximum, cancelled)?;
            let output = if kind == Kind::Color {
                let packed = self.convert_color(size, &job.output, true, cancelled)?;
                self.scratch.recycle(job.output);
                packed
            } else {
                job.output
            };

            let stats = BlurExecution {
                adapter: self.name.clone(),
                dispatches: job.dispatches + u32::from(unpack) + u32::from(kind == Kind::Color),
                input_upload_bytes: uploaded,
                reused_input_bytes: reused,
                device_copy_bytes: job.device_copy_bytes,
                readback_bytes: 0,
                window_uploads: job.window_uploads,
                setup_ms: 0.0,
                encode_ms: start.elapsed().as_secs_f64() * 1000.0,
                submit_to_host_ms: 0.0,
                device_pass_ms: None,
            };

            return Some((self.device_plane(output, size, kind), stats));
        }

        let device = &self.opened.device;
        let limits = device.limits();
        let bytes = u64::from(size[0]) * u64::from(size[1]) * if kind == Kind::Gray { 4 } else { 8 };

        if limits.max_storage_buffers_per_shader_stage < 5
            || bytes > limits.max_buffer_size.min(limits.max_storage_buffer_binding_size)
            || size.into_iter().any(|side| side.div_ceil(WORKGROUP_SIDE) > limits.max_compute_workgroups_per_dimension)
            || cancelled()
        {
            return None;
        }

        let input = |index: usize| inputs.get(index).copied().flatten();

        // A shared downsample is reusable only at the same precision and boundary conditions
        let reduction = match (pass, properties, input(0)) {
            (MaterialPass::Transform { nearest: false, transpose: false, source, scale, translation, tile }, None, Some(image))
                if *source == image.size()
                    && *source != size
                    && size[0] <= source[0]
                    && size[1] <= source[1]
                    && *scale == [1.0; 2]
                    && *translation == [0.0; 2]
                    && image.kind() == kind =>
            {
                Some((image, (size, kind, maximum, *tile)))
            }
            _ => None,
        };

        if let Some((image, key)) = reduction
            && let Some(plane) = self.resizes.get(image, &key)
        {
            let stats = BlurExecution {
                adapter: self.name.clone(),
                dispatches: 0,
                input_upload_bytes: 0,
                reused_input_bytes: plane.bytes(),
                device_copy_bytes: 0,
                readback_bytes: 0,
                window_uploads: 0,
                setup_ms: 0.0,
                encode_ms: start.elapsed().as_secs_f64() * 1000.0,
                submit_to_host_ms: 0.0,
                device_pass_ms: None,
            };

            return Some((plane, stats));
        }

        // Include upload and staging for each host input, even when wider than its destination
        // Only buffers on this device are already accounted for by its allocator
        let mut largest = bytes;
        let mut working = bytes;
        for input in inputs.iter().flatten() {
            let upload = match input {
                MaterialInput::Host(image) => (material_samples(image).1.len() as u64).next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT),
                MaterialInput::Device(image) if image.plane.as_any().downcast_ref::<BufferPlane>().is_some_and(|plane| &plane.device == device) => continue,
                MaterialInput::Device(image) => u64::from(image.size[0]) * u64::from(image.size[1]) * image.kind.channels() as u64 * size_of::<f32>() as u64,
            };
            largest = largest.max(upload);
            working = working.saturating_add(upload.saturating_mul(2));
        }

        if matches!(pass, MaterialPass::Distance { .. }) {
            let sites = (u64::from(size[0]) * u64::from(size[1]) + 1) * size_of::<u32>() as u64;
            largest = largest.max(sites);
            working = working.saturating_add(sites.saturating_mul(2));
        }

        if !self.admits_planes(largest, working) {
            return None;
        }

        if let MaterialPass::Levels { curve } = pass {
            if curve.table_bytes() > super::ordinary_limit(&limits) {
                return None;
            }

            if let Some(MaterialInput::Host(image)) = input(0) {
                if !image.integer_sampling() || !image.is_portable_unorm() {
                    return None;
                }

                // Packed U8 and U16 codes are already canonical
                // Float intermediates tagged for integer sampling may carry fractional values
                if let StoredSamples::Float(samples) = image.stored_samples()
                    && !samples.iter().all(|&value| ((value * 65535.0).round() / 65535.0).to_bits() == value.to_bits())
                {
                    return None;
                }
            }
        }

        let previous = |input| match input {
            MaterialInput::Host(image) if image.integer_sampling() && image.is_portable_unorm() => self.resident(image).cloned(),
            _ => None,
        };
        let previous = [input(0).and_then(previous), input(1).and_then(previous), input(2).and_then(previous)];

        let material = self.material_device.get_or_insert_with(|| MaterialDevice::new(device, self.opened.info.backend == wgpu::Backend::Metal));
        material.uploads.retain(|(backing, _)| backing.is_live());

        let mut uploaded = 0;
        let mut reused = 0;
        let empty = material.empty.clone();

        // Bind every port, but count a plane only on its first encounter in this dispatch
        let mut seen = [None, None, None];
        let mut load = |i: usize, input| {
            let before = uploaded;
            let (mode, buffer) = material.input(device, input, previous[i].clone(), &mut uploaded)?;
            if uploaded == before && !seen.iter().flatten().any(|prior| prior == &buffer) {
                reused += buffer.size();
            }
            seen[i] = Some(buffer.clone());
            Some((mode, buffer))
        };

        let (a_mode, a) = if let Some(source) = input(0) { load(0, source)? } else { (0, empty.clone()) };
        let [aw, ah] = input(0).map_or(size, |image| image.size());
        let [bw, bh] = input(1).map_or(size, |image| image.size());
        let mut source_sizes = [aw, ah, bw, bh];

        let (operation, parameters, (b_mode, b), (mask_mode, mask)) = match pass {
            MaterialPass::DynamicProperties { .. } | MaterialPass::Blur { .. } | MaterialPass::AxisBlur { .. } | MaterialPass::ShearedBlur { .. } => {
                return None;
            }
            MaterialPass::Distance { radius, tile, units, metric, combine, .. } => {
                let source = if let Some(input) = input(1) { load(1, input)? } else { (0, empty.clone()) };
                let tiling = u32::from(tile[0]) | (u32::from(tile[1]) << 1);
                let inverse = if *radius >= 0.5 * units[0].min(units[1]) { radius.recip() } else { 0.0 };
                ([17, tiling, *metric as u32, u32::from(*combine)], [units[0], units[1], *radius, inverse].map(f32::to_bits), source, (0, empty.clone()))
            }
            MaterialPass::Bitmap => {
                ([18, (1.0 / size[0] as f32).to_bits(), (1.0 / size[1] as f32).to_bits(), 0], [0; 4], (0, empty.clone()), (0, empty.clone()))
            }
            MaterialPass::LinearBitmap { tile } => ([19, u32::from(*tile), 0, 0], [0; 4], (0, empty.clone()), (0, empty.clone())),
            MaterialPass::Copy => ([15, 0, 0, 0], [0; 4], (0, empty.clone()), (0, empty.clone())),
            MaterialPass::ShortBlur { delta, tile, center, edge } => (
                [14, u32::from(tile[0]), u32::from(tile[1]), 0],
                [delta[0], delta[1], *center, *edge].map(f32::to_bits),
                (0, empty.clone()),
                (0, empty.clone()),
            ),
            MaterialPass::Blend { mode, alpha, color_blending, .. } | MaterialPass::DynamicBlend { mode, alpha, color_blending, .. } => {
                let opacity = if let MaterialPass::Blend { opacity, .. } = pass { *opacity } else { 0.0 };
                let bg = if let Some(input) = input(1) { load(1, input)? } else { (0, empty.clone()) };
                let mask = if let Some(input) = input(2) { load(2, input)? } else { (0, empty.clone()) };
                ([0, *mode as u32, u32::from(*alpha), *color_blending as u32], [opacity.to_bits(), 0, 0, 0], bg, mask)
            }
            MaterialPass::Gradient { table, tile } => {
                let b = super::upload_plane(device, "Material gradient table", table)?;
                ([1, u32::from(*tile), 0, 0], [table.width(), 0, 0, 0], (RGBA_FLOAT, b), (0, empty.clone()))
            }
            MaterialPass::Curve { table, tile } => {
                let b = super::upload_plane(device, "Material curve table", table)?;
                ([12, u32::from(*tile), 0, 0], [table.width(), 0, 0, 0], (GRAY_FLOAT, b), (0, empty.clone()))
            }
            MaterialPass::GradientDynamic { position, vertical, tile } => {
                ([13, u32::from(*vertical), u32::from(*tile), 0], [position.to_bits(), 0, 0, 0], load(1, input(1)?)?, (0, empty.clone()))
            }
            MaterialPass::Levels { curve } if properties.is_some() => {
                let (input_curve, low, high) = curve.split_output()?;
                let b = material.levels.bind(device, &input_curve, &mut uploaded, &mut reused)?;

                // The input extent lives in the operation row, leaving room for the upper endpoint
                source_sizes = high.map(f32::to_bits);
                ([3, 1, aw, ah], low.map(f32::to_bits), (GRAY_FLOAT, b), (0, empty.clone()))
            }
            MaterialPass::Levels { curve } => {
                let b = material.levels.bind(device, curve, &mut uploaded, &mut reused)?;
                ([3, 0, aw, ah], [0; 4], (GRAY_FLOAT, b), (0, empty.clone()))
            }
            MaterialPass::Grayscale { weights, flatten, matte } => {
                ([5, u32::from(*flatten), matte.to_bits(), 0], weights.map(f32::to_bits), (0, empty.clone()), (0, empty.clone()))
            }
            MaterialPass::Shuffle { selectors, tile } => {
                let second = if let Some(input) = input(1) { load(1, input)? } else { (0, empty.clone()) };
                ([6, u32::from(*tile), 0, 0], *selectors, second, (0, empty.clone()))
            }
            MaterialPass::Svg { background, tile } => {
                let fg = if let Some(input) = input(1) { load(1, input)? } else { (0, empty.clone()) };
                let parameters = background.unwrap_or_default().map(f32::to_bits);
                ([21, u32::from(*tile), 0, u32::from(background.is_some())], parameters, fg, (0, empty.clone()))
            }
            MaterialPass::Text { geometry, background, tile } => {
                let contents = bytemuck::cast_slice(geometry);
                if contents.is_empty() || contents.len() as u64 > super::ordinary_limit(&limits) {
                    return None;
                }

                let strokes = super::initialized_buffer(device, "Text strokes", Usage::STORAGE, contents)?;
                uploaded += strokes.size();
                let parameters = background.unwrap_or_default().map(f32::to_bits);
                ([20, u32::from(*tile), 0, u32::from(background.is_some())], parameters, (0, strokes), (0, empty.clone()))
            }
            MaterialPass::Sharpen { weights: [horizontal, vertical, center], tile } => (
                [7, u32::from(tile[0]), u32::from(tile[1]), 0],
                [horizontal.to_bits(), vertical.to_bits(), center.to_bits(), 0],
                (0, empty.clone()),
                (0, empty.clone()),
            ),
            MaterialPass::Hsl { shifts: [hue, saturation, lightness] } => {
                ([8, 0, 0, 0], [hue.to_bits(), saturation.to_bits(), lightness.to_bits(), 0], (0, empty.clone()), (0, empty.clone()))
            }
            MaterialPass::Emboss { highlight, shadow, tile, resize_tile, .. } => {
                let repeat = u32::from(tile[0]) | (u32::from(tile[1]) << 1) | (u32::from(*resize_tile) << 2);
                let [r, g, b] = highlight.map(f32::to_bits);
                let [sr, sg, sb] = shadow.map(f32::to_bits);
                ([11, r, g, b], [sr, sg, sb, repeat], load(1, input(1)?)?, (0, empty.clone()))
            }
            MaterialPass::Warp { scale, tile, .. }
            | MaterialPass::DynamicWarp { scale, tile, .. }
            | MaterialPass::DynamicDirectionalWarp { scale, tile, .. } => {
                let directional = matches!(pass, MaterialPass::Warp { directional: true, .. } | MaterialPass::DynamicDirectionalWarp { .. });
                let nearest = matches!(pass, MaterialPass::Warp { nearest: true, .. } | MaterialPass::DynamicWarp { nearest: true, .. });
                let pending_angle = matches!(pass, MaterialPass::DynamicDirectionalWarp { angle: Some(_), .. });
                let gradient = load(1, input(1)?)?;
                let repeat = u32::from(tile[0]) | (u32::from(tile[1]) << 1);
                (
                    [9, repeat, u32::from(directional), u32::from(nearest || pending_angle)],
                    [scale[0].to_bits(), scale[1].to_bits(), input(0)?.size()[0], input(0)?.size()[1]],
                    gradient,
                    (0, empty.clone()),
                )
            }
            MaterialPass::Transform { nearest, transpose, tile, source, scale, translation } => (
                [10, source[0], source[1], u32::from(*nearest) | (u32::from(*transpose) << 1) | (u32::from(tile[0]) << 2) | (u32::from(tile[1]) << 3)],
                [scale[0], scale[1], translation[0], translation[1]].map(f32::to_bits),
                (0, empty.clone()),
                (0, empty.clone()),
            ),
            MaterialPass::AffineTransform { nearest, matrix, translation, tile, .. }
            | MaterialPass::DynamicTransform { nearest, matrix, translation, tile, .. } => (
                [16, translation[0].to_bits(), translation[1].to_bits(), u32::from(*nearest) | (u32::from(tile[0]) << 1) | (u32::from(tile[1]) << 2)],
                matrix.map(f32::to_bits),
                (0, empty.clone()),
                (0, empty.clone()),
            ),
            MaterialPass::Uniform { color } => ([4, 0, 0, 0], color.map(f32::to_bits), (0, empty.clone()), (0, empty.clone())),
            MaterialPass::Normal { intensity, directx, tile, height_alpha } => {
                ([2, u32::from(*directx), u32::from(*tile), u32::from(*height_alpha)], [intensity.to_bits(), 0, 0, 0], (0, empty.clone()), (0, empty.clone()))
            }
        };

        // Emboss has no mask, so both spare input words can carry the full precision light vector
        let inputs = match pass {
            MaterialPass::Emboss { light, .. } => [a_mode, b_mode, light[0].to_bits(), light[1].to_bits()],
            MaterialPass::AffineTransform { matte, .. } | MaterialPass::DynamicTransform { matte, .. } => {
                let [r, g, b, a] = matte.map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() as u32);
                [a_mode, 0, r | (g << 16), b | (a << 16)]
            }
            MaterialPass::Warp { .. } | MaterialPass::DynamicWarp { .. } | MaterialPass::DynamicDirectionalWarp { .. } => {
                [a_mode, b_mode, input(1)?.size()[0], input(1)?.size()[1]]
            }
            _ => [a_mode, b_mode, mask_mode, 0],
        };

        let settings = [[size[0], size[1], maximum, kind.channels() as u32], inputs, operation, parameters, source_sizes];
        let (scalar, angle) = match pass {
            MaterialPass::DynamicBlend { opacity, .. } => (Some(opacity), None),
            MaterialPass::DynamicWarp { intensity, .. } => (Some(intensity), None),
            MaterialPass::DynamicDirectionalWarp { intensity, angle, .. } => (intensity.as_ref(), angle.as_ref()),
            MaterialPass::DynamicTransform { offset, .. } => (Some(offset), None),
            _ => (None, None),
        };

        // Prepare fallible pipelines before allocating the output or distance site planes
        if matches!(pass, MaterialPass::Distance { .. }) {
            material.prepare_distance(device)?;
        }

        let pipeline = material.pipelines.for_operation(device, operation[0])?;
        let parameter_passes = u32::from(scalar.is_some()) + u32::from(angle.is_some()) + properties.map_or(0, |values| values.len() as u32);
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Material filter settings"),
            contents: bytemuck::cast_slice(&settings),
            usage: if parameter_passes > 0 { Usage::UNIFORM | Usage::STORAGE } else { Usage::UNIFORM },
        });
        let output = buffer(device, "Material intermediate", bytes, Usage::STORAGE | Usage::COPY_SRC);
        let mut encoder = device.create_command_encoder(&Default::default());

        if let Some(properties) = properties {
            for (name, shader) in properties {
                material.scalar.encode_scalar(device, &mut encoder, shader, &uniform, name)?;
            }
        }
        if let Some(shader) = scalar {
            material.scalar.encode_scalar(device, &mut encoder, shader, &uniform, "scalar")?;
        }
        if let Some(shader) = angle {
            material.scalar.encode_scalar(device, &mut encoder, shader, &uniform, "angle")?;
        }

        let (mask, coefficients, dispatches, storage) = if let MaterialPass::Distance { jumps, .. } = pass {
            let distance = material.distance.as_ref()?;
            let sites = distance.propagate(device, &mut encoder, &a, &self.normalized, settings, jumps, cancelled)?;
            let bytes = output.size() + 2 * sites.size();
            (sites, &distance.roots, 2 + jumps.len() as u32, bytes)
        } else {
            (mask, &material.reciprocal, 1 + parameter_passes, output.size())
        };

        let bound = [&uniform, &a, &b, &mask, &output, &self.normalized, coefficients];
        let binding = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Material filter inputs"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &std::array::from_fn::<_, 7, _>(|slot| wgpu::BindGroupEntry { binding: slot as u32, resource: bound[slot].as_entire_binding() }),
        });
        {
            let mut compute = encoder.begin_compute_pass(&Default::default());
            compute.set_pipeline(pipeline);
            compute.set_bind_group(0, &binding, &[]);
            compute.dispatch_workgroups(size[0].div_ceil(WORKGROUP_SIDE), size[1].div_ceil(WORKGROUP_SIDE), 1);
        }

        if cancelled() || self.opened.health.fault().is_some() {
            return None;
        }

        self.submit_plane(encoder, storage, cancelled)?;
        let execution = BlurExecution {
            adapter: self.name.clone(),
            dispatches,
            input_upload_bytes: uploaded,
            reused_input_bytes: reused,
            device_copy_bytes: 0,
            readback_bytes: 0,
            window_uploads: 0,
            setup_ms: 0.0,
            encode_ms: start.elapsed().as_secs_f64() * 1000.0,
            submit_to_host_ms: 0.0,
            device_pass_ms: None,
        };

        let plane = self.device_plane(output, size, kind);
        if let Some((image, key)) = reduction {
            self.resizes.insert(image, key, plane.clone(), plane.bytes());
        }

        Some((plane, execution))
    }
}

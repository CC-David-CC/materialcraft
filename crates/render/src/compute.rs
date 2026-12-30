//! Normalized image filters. One session owns its pipelines and most recent host/device result.
mod blur_device;
mod blur_source;
mod blur_submission;
mod blur_windows;
mod buffer_plane;
mod distance_device;
mod filter_device_state;
mod filter_gpu;
mod function_device;
mod fx_map_bitmap;
mod fx_map_device;
mod fx_map_float_plane;
mod fx_map_pipelines;
mod fx_map_resident;
mod fx_map_traversal_device;
mod input_cache;
mod input_identity;
mod large_plane;
pub(crate) mod material_device;
mod mip_chain;
mod pixel_device;
mod preview_memory;
mod scratch_planes;
mod slot;
mod warp_device;
mod window_buffer;

use blur_device::BlurDevice;
use craft_texture::Image;
use filter_device_state::FilterDeviceState;
use filter_gpu::FilterGpu;
pub use large_plane::configure_material_device;
pub(crate) use large_plane::{headroom, ordinary_limit};
use materialcraft_core::OutputFormat;
use materialcraft_nodes::{
    atomic::{BlurAxis, BlurExecution, BlurExecutor, GrayFilter, MaterialInput, MaterialPass, MaterialPlane, WarpSampling},
    function::{GpuFunction, GpuFunctionOutput, PixelShader},
    pattern::{GpuRaster, GpuTraversal, TRAVERSAL_WORDS},
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

// Blur, warp and the FX-Map atlas read float channels even from packed host allocations
fn plane_bytes(image: &Image) -> usize {
    image.width() as usize * image.height() as usize * image.kind().channels() * size_of::<f32>()
}

fn upload_plane(device: &wgpu::Device, label: &'static str, image: &Image) -> Option<wgpu::Buffer> {
    use wgpu::BufferUsages as Usage;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: plane_bytes(image) as u64,
        usage: Usage::STORAGE | Usage::COPY_SRC,
        mapped_at_creation: true,
    });
    {
        let mut mapped = buffer.slice(..).get_mapped_range_mut().ok()?;
        let mut offset = 0;
        image.visit_float_samples(|samples| {
            let bytes = bytemuck::cast_slice(samples);
            let end = offset + bytes.len();
            mapped.slice(offset..end).copy_from_slice(bytes);
            offset = end;
        });
    }
    buffer.unmap();
    Some(buffer)
}

// Cap the base plane separately from device binding limits. A job also owns a mip chain,
// its output and a readback; an adjacent filter may have one previous output on device
const MAX_PLANE_BYTES: usize = 64 << 20;
// The cold crossover includes opening a compute device. A one-axis job amortizes that cost later
const COLD_PIXEL_PASSES: u64 = 2 * 2048 * 2048;

pub(super) fn executor() -> Option<Arc<dyn BlurExecutor>> {
    new_executor(None)
}

pub fn presentation_executor(device: wgpu::Device, queue: wgpu::Queue, info: wgpu::AdapterInfo, health: crate::DeviceHealth) -> Option<Arc<dyn BlurExecutor>> {
    new_executor(Some(FilterGpu { device, queue, info, health }))
}

fn new_executor(gpu: Option<FilterGpu>) -> Option<Arc<dyn BlurExecutor>> {
    let preference = std::env::var("MATERIALCRAFT_COMPUTE").unwrap_or_default();
    (preference != "cpu").then(|| {
        let force = preference == "gpu";

        // Presentation pipelines must stay on the queue that owns the viewport
        let filters = if gpu.is_some() {
            NativeFilters::new(force, gpu)
        } else {
            let pool = filter_device_state::DevicePool::for_mode(force);
            NativeFilters { force, device: pool.acquire(), pool: Some(pool), ..Default::default() }
        };
        Arc::new(filters) as _
    })
}

#[derive(Default)]
struct NativeFilters {
    #[cfg(test)]
    contention: Option<std::sync::mpsc::Sender<()>>,
    force: bool,
    device: Arc<slot::Slot>,
    pool: Option<&'static filter_device_state::DevicePool>,
    memory: Arc<Mutex<preview_memory::PreviewMemory>>,
    gpu: Option<FilterGpu>,
}

impl BlurExecutor for NativeFilters {
    fn accepts_graph(&self, pixel_passes: u64) -> bool {
        // A warm headless device can amortize submission over one preview-sized pass
        const WARM_PIXEL_PASSES: u64 = 512 * 512;

        self.force
            || self.gpu.is_some()
            || pixel_passes >= COLD_PIXEL_PASSES
            || (pixel_passes >= WARM_PIXEL_PASSES && !self.device.state.try_lock().is_ok_and(|slot| slot.cold()))
    }

    fn preview_memory(&self) -> Option<(u64, u64)> {
        let gpu = self.gpu.as_ref()?;
        preview_memory::PreviewMemory::sample(&self.memory, gpu).map(|(reading, _)| reading)
    }

    fn set_preview_storage_limit(&self, bytes: u64) {
        self.device.set_storage_limit(bytes.min(4 * MAX_PLANE_BYTES as u64));
    }

    fn preview_reserved_bytes(&self) -> Option<u64> {
        Some(self.gpu.as_ref()?.device.generate_allocator_report()?.total_reserved_bytes)
    }

    fn execute(&self, image: &Image, passes: &[BlurAxis], format: OutputFormat, cancel: Option<&AtomicBool>) -> Option<(Image, BlurExecution)> {
        let maximum = maximum_level(format)?;
        let (w, h) = (image.width(), image.height());
        if !image.integer_sampling()
            || !w.is_power_of_two()
            || !h.is_power_of_two()
            || w.max(h) > craft_texture::MAX_SIDE
            || plane_bytes(image) > MAX_PLANE_BYTES
            || passes.is_empty()
            || !passes.iter().all(|axis| axis.supports_normalized_window(if axis.horizontal { w } else { h }))
        {
            return None;
        }

        let pixels = u64::from(w) * u64::from(h);
        self.run(Some(pixels * passes.len() as u64), false, cancel, |device, cancelled| device.filter(image, passes, maximum, cancelled))
    }

    fn directional_warp(&self, source: &Image, map: &Image, sampling: WarpSampling, cancel: Option<&AtomicBool>) -> Option<(Image, BlurExecution)> {
        maximum_level(sampling.destination)?;
        if !source.integer_sampling()
            || ![source, map].iter().all(|image| {
                image.is_gray()
                    && image.width().is_power_of_two()
                    && image.height().is_power_of_two()
                    && image.width().max(image.height()) <= craft_texture::MAX_SIDE
                    && plane_bytes(image) <= MAX_PLANE_BYTES
            })
            || !sampling.step.iter().all(|v| v.is_finite())
        {
            return None;
        }
        let pixels = u64::from(map.width()) * u64::from(map.height());
        // Four texture taps and a second input. Include both transfers when choosing the cold crossover.
        self.run(Some(pixels * 2), true, cancel, |device, cancelled| {
            device.filters(&[source, map], &[GrayFilter::DirectionalWarp { source: 0, map: 1, sampling }], map, cancelled)
        })
    }

    fn pixel_processor(
        &self,
        shader: &PixelShader,
        size: [u32; 2],
        format: OutputFormat,
        cancel: Option<&AtomicBool>,
    ) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        let maximum = maximum_level(format)?;
        let pixels = u64::from(size[0]) * u64::from(size[1]);
        if !shader.grey || !shader.images.is_empty() || !size.iter().all(|side| side.is_power_of_two()) || pixels > (MAX_PLANE_BYTES / size_of::<f32>()) as u64
        {
            return None;
        }

        // Use the same admission policy as image filters
        self.run(None, false, cancel, |device, cancelled| device.pixel_processor(shader, size, maximum, cancelled))
    }

    fn retain_host_fallback(&self) -> bool {
        !self.force
    }

    fn require_fx_map_gpu(&self) -> bool {
        self.force
    }

    fn fx_map_resident(
        &self,
        job: &GpuTraversal<'_>,
        params: &materialcraft_nodes::pattern::ResidentQuadrants,
        format: OutputFormat,
        cancel: Option<&AtomicBool>,
    ) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        self.run(None, false, cancel, |device, cancelled| device.resident_quadrants(job, params, fx_map_device::precision(format), cancelled))
    }

    fn fx_map_traversal(&self, job: &GpuTraversal<'_>, cancel: Option<&AtomicBool>) -> Option<(Vec<[u32; TRAVERSAL_WORDS]>, BlurExecution)> {
        // Traversal precedes the tile counts used to estimate raster work
        self.run(None, false, cancel, |device, _| device.fx_map_traversal(job, cancel))
    }

    fn fx_map(&self, batch: &GpuRaster<'_>, format: OutputFormat, cancel: Option<&AtomicBool>) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        let maximum = fx_map_device::precision(format);
        let [cols, rows] = batch.size.map(|side| side.div_ceil(materialcraft_nodes::pattern::TILE_SIDE));
        let tile_count = cols.checked_mul(rows)? as usize;
        if *batch.tiles.get(tile_count)? as usize <= tile_count {
            return None;
        }
        self.run(None, false, cancel, |device, cancelled| device.fx_map(batch, maximum, cancelled))
    }

    fn restore_preview(&self, image: &Image, cancel: Option<&AtomicBool>) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        self.run(None, false, cancel, |device, cancelled| device.restore_preview(image, cancelled))
    }

    fn material_pass(
        &self,
        pass: &MaterialPass,
        inputs: &[Option<MaterialInput<'_>>],
        size: [u32; 2],
        kind: craft_texture::Kind,
        destination: OutputFormat,
        cancel: Option<&AtomicBool>,
    ) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        let maximum = maximum_level(destination)?;
        self.run(None, false, cancel, |device, cancelled| device.material(pass, inputs, size, kind, maximum, cancelled))
    }

    fn gpu_function(
        &self,
        shader: &GpuFunction,
        inputs: &[&dyn MaterialPlane],
        output: GpuFunctionOutput,
        cancel: Option<&AtomicBool>,
    ) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        self.run(None, false, cancel, |device, cancelled| device.gpu_function(shader, inputs, output, cancelled))
    }

    fn gray_filters(&self, inputs: &[&Image], filters: &[GrayFilter], cancel: Option<&AtomicBool>) -> Option<(Image, BlurExecution)> {
        let grid = *inputs.first()?;
        if filters.len() < 2
            || !grid.width().is_power_of_two()
            || !grid.height().is_power_of_two()
            || grid.width().max(grid.height()) > craft_texture::MAX_SIDE
            || plane_bytes(grid) > MAX_PLANE_BYTES
            || !inputs.iter().all(|image| image.is_gray() && image.integer_sampling() && (image.width(), image.height()) == (grid.width(), grid.height()))
        {
            return None;
        }
        let pixels = u64::from(grid.width()) * u64::from(grid.height());
        self.run(Some(pixels.saturating_mul(filters.len() as u64)), true, cancel, |device, cancelled| device.filters(inputs, filters, grid, cancelled))
    }
}

// Packed grayscale inputs may end in a partial storage word
fn initialized_buffer(device: &wgpu::Device, label: &str, usage: wgpu::BufferUsages, bytes: &[u8]) -> Option<wgpu::Buffer> {
    let size = (bytes.len() as u64).next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: true });
    buffer.slice(..).get_mapped_range_mut().ok()?.slice(..bytes.len()).copy_from_slice(bytes);
    buffer.unmap();
    Some(buffer)
}

pub(crate) fn maximum_level(format: OutputFormat) -> Option<u32> {
    match format {
        OutputFormat::U8 => Some(255),
        OutputFormat::Inherit | OutputFormat::U16 => Some(65535),
        _ => None,
    }
}

impl NativeFilters {
    fn new(force: bool, gpu: Option<FilterGpu>) -> Self {
        let filters = Self { force, gpu, ..Default::default() };
        if filters.gpu.is_some() {
            let _ = filters.preview_memory();
        }
        filters
    }

    fn run<T>(
        &self,
        standalone_work: Option<u64>,
        warp: bool,
        cancel: Option<&AtomicBool>,
        submit: impl FnOnce(&mut BlurDevice, &dyn Fn() -> bool) -> Option<(T, BlurExecution)>,
    ) -> Option<(T, BlurExecution)> {
        let cancelled = || cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));

        // Only standalone operations returning a host image have a startup threshold.
        // A graph producer may feed a long device chain, even at a single pixel.
        let skip_startup = !self.force && self.gpu.is_none() && standalone_work.is_some_and(|work| work < COLD_PIXEL_PASSES);

        if cancelled() {
            return None;
        }

        // Wait for shared scratch buffers to avoid switching to CPU during contention
        let slot = match self.device.state.try_lock() {
            Ok(slot) => slot,
            Err(std::sync::TryLockError::WouldBlock) => {
                #[cfg(test)]
                if let Some(signal) = &self.contention {
                    let _ = signal.send(());
                }

                // Let a superseded branch leave while another submission waits on the GPU
                match cancel {
                    Some(token) => self.device.wait_for_device(token)?,
                    None => self.device.state.lock().ok()?,
                }
            }
            Err(_) => return None,
        };
        self.device.with_state(slot, |slot| {
            if cancelled() || (skip_startup && slot.cold()) {
                return None;
            }

            if matches!(*slot, FilterDeviceState::Draining { .. }) {
                if !slot.reap() {
                    return None;
                }

                if let Some(pool) = self.pool {
                    pool.release();
                }
            }

            let (device, setup_ms) = slot.acquire(self.force, warp, self.gpu.as_ref())?;
            if self.gpu.is_some() && device.preview_memory.is_none() {
                device.preview_memory = Some(self.memory.clone());
            }

            let mut result = device.drain_pending(&cancelled).and_then(|()| submit(device, &cancelled));
            if let Some(fault) = device.opened.health.fault() {
                log::warn!("Material filter compute failed: {fault}");

                // A new device gets fresh pipelines and no images from the lost device
                if let FilterDeviceState::Ready(device) = std::mem::take(slot) {
                    *slot = FilterDeviceState::Draining { device, retry: fault.is_lost() || fault.is_out_of_memory() };

                    // The editor can release its executor before the worker returns
                    // Retain a draining slot until a nonblocking poll confirms the queue is idle
                    if let Some(pool) = self.pool {
                        pool.retain(&self.device);
                    }
                }
                return None;
            }

            if let Some((_, stats)) = &mut result {
                stats.setup_ms = setup_ms;
            }
            result
        })
    }
}

#[cfg(test)]
mod tests;

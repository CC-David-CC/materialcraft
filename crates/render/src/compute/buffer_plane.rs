mod mean;
mod thumbnail_plane;
mod value_buffer;

use super::{
    blur_device::WORKGROUP_SIDE,
    material_device::{buffer, map_readback},
};
use craft_gpu_device::DeviceHealth;
use craft_texture::{Image, Kind, Limits};
use materialcraft_nodes::{atomic::MaterialPlane, function::GpuFunctionBinding};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use thumbnail_plane::ThumbnailPlane;
use value_buffer::ValueBuffer;
use wgpu::{BufferUsages as Usage, util::DeviceExt};

pub(super) struct BufferPlane {
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    pub(super) health: DeviceHealth,
    pub(super) buffer: wgpu::Buffer,
    pub(super) size: [u32; 2],
    pub(super) kind: Kind,
    pub(super) thumbnail: Arc<OnceLock<wgpu::ComputePipeline>>,
    pub(super) normalized: Option<wgpu::Buffer>,
    pub(super) mean_pipeline: Arc<OnceLock<wgpu::ComputePipeline>>,
    pub(super) mean: OnceLock<Option<[f32; 4]>>,
    pub(super) histogram: Arc<OnceLock<wgpu::ComputePipeline>>,
    /// The device's 3D view relief pipelines, compiled for the first relief raised from one of its planes
    pub(super) relief: Arc<OnceLock<crate::gpu_viewport::relief::ReliefPipelines>>,
}

/// Buffer storage and encoding must match the generated function's binding.
pub(super) fn function_plane<'a>(plane: &'a dyn MaterialPlane, binding: &GpuFunctionBinding) -> Option<&'a BufferPlane> {
    match binding {
        GpuFunctionBinding::Image(_) => plane.as_any().downcast_ref::<BufferPlane>(),
        GpuFunctionBinding::Value(_) => plane.as_any().downcast_ref::<ValueBuffer>().map(|value| &value.0),
    }
}

impl MaterialPlane for BufferPlane {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn bytes(&self) -> u64 {
        self.buffer.size()
    }

    fn download(&self) -> Option<Image> {
        let encoder = self.device.create_command_encoder(&Default::default());
        let [w, h] = self.size;
        self.read(encoder, &self.buffer, |mapped| {
            let image = match self.kind {
                Kind::Gray => Image::from_data(w, h, self.kind, bytemuck::try_cast_slice::<_, f32>(mapped).ok()?.to_vec(), &Limits::default()),
                Kind::Color => Image::from_unorm16(w, h, self.kind, bytemuck::try_cast_slice::<_, u16>(mapped).ok()?.to_vec(), &Limits::default()),
            };
            image.ok().map(|image| image.with_integer_sampling(true))
        })
    }

    fn read_texels(&self, texels: &[[u32; 2]], pixels: &mut [[f32; 4]], cancel: Option<&AtomicBool>) -> Option<u64> {
        self.read_texels_with_layout(false, texels, pixels, cancel)
    }

    fn prepare_means(&self, planes: &[&dyn MaterialPlane]) {
        self.reduce_means(planes);
    }

    fn mean(&self) -> Option<[f32; 4]> {
        if self.mean.get().is_none() {
            self.reduce_means(&[self]);
        }
        self.mean.get().copied().flatten()
    }

    fn histogram(&self) -> Option<Vec<[u32; 256]>> {
        if self.health.fault().is_some() {
            return None;
        }

        let device = &self.device;
        let pipeline = self.histogram.get_or_init(|| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Levels histogram"),
                source: wgpu::ShaderSource::Wgsl(include_str!("material_histogram.wgsl").into()),
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("Levels histogram"),
                layout: None,
                module: &module,
                entry_point: Some("histogram"),
                compilation_options: Default::default(),
                cache: None,
            })
        });
        const MAX_HISTOGRAM_SIDE: u32 = 256;
        let size = self.size.map(|side| side.min(MAX_HISTOGRAM_SIDE));
        let channels = if self.kind == Kind::Gray { 1_u32 } else { 3 };
        let settings = [[self.size[0], self.size[1], size[0], size[1]], [channels, 0, 0, 0]];
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Levels histogram settings"),
            contents: bytemuck::bytes_of(&settings),
            usage: Usage::UNIFORM,
        });
        let output = buffer(device, "Levels histogram bins", u64::from(channels) * size_of::<[u32; 256]>() as u64, Usage::STORAGE | Usage::COPY_SRC);
        let buffers = [&params, &self.buffer, &output];
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Levels histogram buffers"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &std::array::from_fn::<_, 3, _>(|index| wgpu::BindGroupEntry { binding: index as u32, resource: buffers[index].as_entire_binding() }),
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut compute = encoder.begin_compute_pass(&Default::default());
            compute.set_pipeline(pipeline);
            compute.set_bind_group(0, &bindings, &[]);
            compute.dispatch_workgroups(size[0].div_ceil(WORKGROUP_SIDE), size[1].div_ceil(WORKGROUP_SIDE), 1);
        }
        self.read(encoder, &output, |bytes| Some(bytemuck::try_cast_slice::<_, [u32; 256]>(bytes).ok()?.to_vec()))
    }

    fn thumbnail(&self, side: u32) -> Option<Vec<u8>> {
        self.thumbnail_bytes(side, false)
    }

    fn reduced_gray(&self, side: u32) -> Option<Image> {
        self.gray_reduction(side, false)
    }

    fn compact_thumbnail(&self, side: u32) -> Option<Arc<dyn MaterialPlane>> {
        self.thumbnail_plane(side, false)
    }
}

impl BufferPlane {
    // Shared layout codes for thumbnails and both viewport shaders
    pub(super) fn display_layout(&self, float_color: bool) -> u32 {
        match self.kind {
            Kind::Gray => 0,
            Kind::Color if float_color => 2,
            Kind::Color => 1,
        }
    }

    pub(super) fn read_texels_with_layout(&self, float_color: bool, texels: &[[u32; 2]], pixels: &mut [[f32; 4]], cancel: Option<&AtomicBool>) -> Option<u64> {
        if self.health.fault().is_some()
            || texels.is_empty()
            || texels.len() != pixels.len()
            || texels.iter().any(|&[x, y]| x >= self.size[0] || y >= self.size[1])
        {
            return None;
        }

        let stride = if self.kind == Kind::Gray {
            size_of::<f32>() as u64
        } else if float_color {
            size_of::<[f32; 4]>() as u64
        } else {
            size_of::<[u16; 4]>() as u64
        };
        let bytes = texels.len() as u64 * stride;
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let readback = buffer(&self.device, "Material texel readback", bytes, Usage::COPY_DST | Usage::MAP_READ);
        for (index, &[x, y]) in texels.iter().enumerate() {
            let offset = (u64::from(y) * u64::from(self.size[0]) + u64::from(x)) * stride;
            encoder.copy_buffer_to_buffer(&self.buffer, offset, &readback, index as u64 * stride, stride);
        }
        self.map_readback(encoder, &readback, cancel, |mapped| {
            match self.kind {
                Kind::Gray => {
                    let samples = bytemuck::try_cast_slice::<_, f32>(mapped).ok()?;
                    for (pixel, &gray) in pixels.iter_mut().zip(samples) {
                        *pixel = [gray, gray, gray, 1.0];
                    }
                }
                Kind::Color if float_color => {
                    pixels.copy_from_slice(bytemuck::try_cast_slice::<_, [f32; 4]>(mapped).ok()?);
                }
                Kind::Color => {
                    let samples = bytemuck::try_cast_slice::<_, [u16; 4]>(mapped).ok()?;
                    for (pixel, &codes) in pixels.iter_mut().zip(samples) {
                        *pixel = codes.map(|code| f32::from(code) / f32::from(u16::MAX));
                    }
                }
            }
            Some(bytes)
        })
    }

    pub(super) fn float_thumbnail(&self, side: u32) -> Option<Vec<u8>> {
        self.thumbnail_bytes(side, true)
    }

    pub(super) fn compact_float_thumbnail(&self, side: u32) -> Option<Arc<dyn MaterialPlane>> {
        self.thumbnail_plane(side, true)
    }

    pub(super) fn reduced_float_gray(&self, side: u32) -> Option<Image> {
        self.gray_reduction(side, true)
    }

    fn thumbnail_bytes(&self, side: u32, float_color: bool) -> Option<Vec<u8>> {
        let (encoder, output) = self.encode_thumbnail(side, float_color, false)?;
        self.read(encoder, &output, |bytes| Some(bytes.to_vec()))
    }

    // A plane within the side would come back at full size anyway, so the exact host path reads it
    fn gray_reduction(&self, side: u32, float_color: bool) -> Option<Image> {
        if self.size[0] <= side && self.size[1] <= side {
            return None;
        }

        let (encoder, output, [width, height]) = self.encode_gray_reduction(side, float_color)?;
        self.read(encoder, &output, |bytes| {
            Image::from_data(width, height, Kind::Gray, bytemuck::try_cast_slice::<_, f32>(bytes).ok()?.to_vec(), &Limits::default()).ok()
        })
    }

    /// The plane reduced to at most `side` texels a side as one f32 gray value per texel, encoded
    /// but not submitted, with its size. The block average matches the host resize's box
    /// average, up to f32 rounding, only at whole-number ratios, so other sizes give `None`
    pub(super) fn encode_gray_reduction(&self, side: u32, float_color: bool) -> Option<(wgpu::CommandEncoder, wgpu::Buffer, [u32; 2])> {
        let size = self.size.map(|length| length.min(side));
        if self.size[0].checked_rem(size[0]) != Some(0) || self.size[1].checked_rem(size[1]) != Some(0) {
            return None;
        }

        let (encoder, output) = self.encode_thumbnail(side, float_color, true)?;
        Some((encoder, output, size))
    }

    fn thumbnail_plane(&self, side: u32, float_color: bool) -> Option<Arc<dyn MaterialPlane>> {
        let (encoder, pixels) = self.encode_thumbnail(side, float_color, false)?;
        self.queue.submit([encoder.finish()]);
        Some(Arc::new(ThumbnailPlane { device: self.device.clone(), queue: self.queue.clone(), health: self.health.clone(), pixels, side }))
    }

    /// Four bytes per texel: RGBA8, or with `gray` one unclamped f32 gray value
    fn encode_thumbnail(&self, side: u32, float_color: bool, gray: bool) -> Option<(wgpu::CommandEncoder, wgpu::Buffer)> {
        let [width, height] = self.size.map(|length| length.min(side));
        let groups = [width, height].map(|length| length.div_ceil(WORKGROUP_SIDE));
        let bytes = u64::from(width) * u64::from(height) * size_of::<[u8; 4]>() as u64;
        let device = &self.device;
        let limits = device.limits();
        if side == 0
            || bytes > super::ordinary_limit(&limits)
            || groups[0].max(groups[1]) > limits.max_compute_workgroups_per_dimension
            || self.health.fault().is_some()
        {
            return None;
        }

        let pipeline = self.thumbnail.get_or_init(|| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Material thumbnail"),
                source: wgpu::ShaderSource::Wgsl(include_str!("material_thumbnail.wgsl").into()),
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("Material thumbnail"),
                layout: None,
                module: &module,
                entry_point: Some("thumbnail"),
                compilation_options: Default::default(),
                cache: None,
            })
        });

        let settings = [[self.size[0], self.size[1], side, self.display_layout(float_color)], [u32::from(gray), 0, 0, 0]];
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Material thumbnail settings"),
            contents: bytemuck::bytes_of(&settings),
            usage: Usage::UNIFORM,
        });
        let output = buffer(device, "Material thumbnail pixels", bytes, Usage::STORAGE | Usage::COPY_SRC);
        let buffers = [&params, &self.buffer, &output];
        let binding = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Material thumbnail inputs"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &std::array::from_fn::<_, 3, _>(|slot| wgpu::BindGroupEntry { binding: slot as u32, resource: buffers[slot].as_entire_binding() }),
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut compute = encoder.begin_compute_pass(&Default::default());
            compute.set_pipeline(pipeline);
            compute.set_bind_group(0, &binding, &[]);
            compute.dispatch_workgroups(groups[0], groups[1], 1);
        }

        Some((encoder, output))
    }

    pub(super) fn into_function_output(self, kind: Option<Kind>) -> Arc<dyn MaterialPlane> {
        match kind {
            Some(_) => Arc::new(self),
            None => Arc::new(ValueBuffer(self)),
        }
    }

    pub(super) fn read<T>(&self, mut encoder: wgpu::CommandEncoder, source: &wgpu::Buffer, decode: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
        if self.health.fault().is_some() {
            return None;
        }

        let readback = buffer(&self.device, "Material readback", source.size(), Usage::COPY_DST | Usage::MAP_READ);
        encoder.copy_buffer_to_buffer(source, 0, &readback, 0, source.size());
        self.map_readback(encoder, &readback, None, decode)
    }

    fn map_readback<T>(
        &self,
        encoder: wgpu::CommandEncoder,
        readback: &wgpu::Buffer,
        cancel: Option<&AtomicBool>,
        decode: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Option<T> {
        map_readback(&self.device, &self.queue, &self.health, encoder, readback, || cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)), decode)
    }
}

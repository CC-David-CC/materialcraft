//! Native ray-traced viewport. The cook and the window share one wgpu device.
mod geometry;
mod map_kind;
mod map_texture;
mod missing_map;
mod path_accumulation;
pub(crate) mod relief;
mod render_error;
mod source;
mod uniform;
mod viewport_frame;

use std::sync::Arc;

use materialcraft_nodes::atomic::MaterialInput;
use wgpu::util::DeviceExt;

use crate::{Lighting, Scene, Settings};
use geometry::Geometry;
use map_kind::MapKind;
use map_texture::MapTexture;
use path_accumulation::PathAccumulation;

pub use render_error::RenderError;
pub use viewport_frame::ViewportFrame;

const CHANNELS: usize = 10;
// Different painted materials can select either source at the same time.
const BASE_CUTOUT: usize = CHANNELS;
const OPACITY_CUTOUT: usize = CHANNELS + 1;
const MAP_SLOTS: usize = CHANNELS + 2;
// Roughness, metallic, occlusion, opacity, height and scattering: the shader reads one value from each
const SCALAR_CHANNELS: [usize; 6] = crate::preview::LayerMaps::SCALAR;
const WORKGROUP_SIDE: u32 = 8;
const FRAME_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
// Software drivers can spend over a minute compiling a cold viewport dispatch
const SOFTWARE_FRAME_WAIT: std::time::Duration = std::time::Duration::from_secs(180);
const PATH_PIXEL_BYTES: u64 = size_of::<[f32; 4]>() as u64;

fn map_slots<'a>(maps: [Option<MaterialInput<'a>>; CHANNELS], settings: &Settings) -> [Option<MaterialInput<'a>>; MAP_SLOTS] {
    let mut slots = [None; MAP_SLOTS];
    slots[..CHANNELS].copy_from_slice(&maps);
    if settings.transparency || settings.alpha_view {
        for look in std::iter::once(&settings.look).chain(settings.materials.added()).filter(|look| look.opacity_threshold > 0.0) {
            if look.opacity_map && settings.layer_maps.at(6).is_none() && maps[6].is_some() {
                slots[OPACITY_CUTOUT] = maps[6];
            } else if look.base_color_map && settings.layer_maps.at(0).is_none() {
                slots[BASE_CUTOUT] = maps[0].filter(|input| input.kind() == craft_texture::Kind::Color);
            }
        }
    }
    slots
}

pub struct GpuViewport {
    device: wgpu::Device,
    queue: wgpu::Queue,
    health: crate::DeviceHealth,
    frame_wait: std::time::Duration,
    next_frame_wait: std::time::Duration,
    pipeline: wgpu::ComputePipeline,
    unpack: wgpu::ComputePipeline,
    unpack_scalar: wgpu::ComputePipeline,
    unpack_cutout: wgpu::ComputePipeline,
    unpack_color_cutout: wgpu::ComputePipeline,
    geometry: Option<Geometry>,
    maps: [Option<MapTexture>; MAP_SLOTS],
    empty: wgpu::TextureView,
    sampler: wgpu::Sampler,
    environment_sampler: wgpu::Sampler,
    environment: Option<(std::sync::Weak<Lighting>, wgpu::TextureView)>,
    panorama: Option<wgpu::TextureView>,
    frames: [Option<ViewportFrame>; 2],
    /// The path tracer's running sum per pixel (RGB and the ray count) and the frame size it is for
    accumulation: Option<PathAccumulation>,
    /// What binding 21 holds when no path tracer pass runs
    no_accumulation: wgpu::Buffer,
}

impl GpuViewport {
    pub fn available(device: &wgpu::Device, adapter: &wgpu::Adapter) -> bool {
        let info = adapter.get_info();
        let mode = std::env::var_os("MATERIALCRAFT_COMPUTE");
        let mode = mode.as_deref();

        (info.device_type != wgpu::DeviceType::Cpu || mode.is_some_and(|mode| mode == "gpu"))
            && !mode.is_some_and(|mode| mode == "cpu")
            && Self::supports_adapter(device, adapter, info.backend)
    }

    fn supports_adapter(device: &wgpu::Device, adapter: &wgpu::Adapter, backend: wgpu::Backend) -> bool {
        let limits = device.limits();
        let supported_backend =
            backend == wgpu::Backend::Vulkan || cfg!(windows) && backend == wgpu::Backend::Dx12 || cfg!(target_os = "macos") && backend == wgpu::Backend::Metal;

        supported_backend
            && adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS)
            && limits.max_storage_buffers_per_shader_stage >= 5
            && limits.max_storage_textures_per_shader_stage >= 1
            && limits.max_sampled_textures_per_shader_stage >= (MAP_SLOTS + 2) as u32
            && limits.max_bindings_per_bind_group >= 23
            && limits.max_samplers_per_shader_stage >= 2
            && limits.max_compute_invocations_per_workgroup >= WORKGROUP_SIDE * WORKGROUP_SIDE
    }

    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, health: crate::DeviceHealth) -> Self {
        // Microsoft's software D3D12 compiler needs the traversal without a per-ray box stack
        const MICROSOFT_PCI_VENDOR_ID: u32 = 0x1414;
        let adapter = device.adapter_info();
        let software_adapter = adapter.device_type == wgpu::DeviceType::Cpu;
        let software_d3d12 = adapter.backend == wgpu::Backend::Dx12 && software_adapter && adapter.vendor == MICROSOFT_PCI_VENDOR_ID;

        // Software Vulkan can recompile when a later scene or shader variant is first dispatched
        let frame_wait = if adapter.backend == wgpu::Backend::Vulkan && software_adapter { SOFTWARE_FRAME_WAIT } else { FRAME_WAIT };
        let traversal: &[(&str, f64)] = if software_d3d12 { &[("FORCE_STORED_ORDER", 1.0)] } else { &[] };
        let pipeline = |label, source: &'static str, entry_point, constants| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(source.into()) });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: None,
                module: &module,
                entry_point: Some(entry_point),
                compilation_options: wgpu::PipelineCompilationOptions { constants, ..Default::default() },
                cache: None,
            })
        };
        let sampler = |address_mode_v| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            })
        };
        Self {
            device: device.clone(),
            queue: queue.clone(),
            health,
            frame_wait,
            next_frame_wait: if software_d3d12 { SOFTWARE_FRAME_WAIT } else { frame_wait },
            pipeline: pipeline(
                "3D material viewport",
                concat!(include_str!("gpu_viewport/rays.wgsl"), include_str!("gpu_viewport/shade.wgsl")),
                "render_viewport",
                traversal,
            ),
            unpack: pipeline("Viewport resident plane to texture", include_str!("gpu_viewport/convert.wgsl"), "unpack_map", &[]),
            unpack_scalar: pipeline("Viewport resident plane to scalar texture", include_str!("gpu_viewport/convert.wgsl"), "unpack_scalar_map", &[]),
            unpack_cutout: pipeline("Viewport cutout mask", include_str!("gpu_viewport/convert.wgsl"), "unpack_cutout", &[]),
            unpack_color_cutout: pipeline("Viewport color cutout mask", include_str!("gpu_viewport/convert.wgsl"), "unpack_color_cutout", &[]),
            geometry: None,
            maps: std::array::from_fn(|_| None),
            empty: map_texture::texture(device, [1; 2], 1).create_view(&Default::default()),
            sampler: sampler(wgpu::AddressMode::Repeat),
            environment_sampler: sampler(wgpu::AddressMode::ClampToEdge),
            environment: None,
            panorama: None,
            frames: [None, None],
            accumulation: None,
            no_accumulation: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("No path tracer sums"),
                size: 16,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            }),
        }
    }

    /// Features that still need the exact CPU renderer: only the headless key light.
    pub fn supports(settings: &Settings) -> bool {
        settings.key_light == 0.0
    }

    /// Whether the device can bind one path-tracing sum per pixel for this viewport.
    pub fn supports_path_size(device: &wgpu::Device, size: [u32; 2]) -> bool {
        let limits = device.limits();
        let limit = limits.max_storage_buffer_binding_size.min(limits.max_buffer_size);
        Self::path_buffer_size(size).is_some_and(|bytes| bytes <= limit)
    }

    fn path_buffer_size([width, height]: [u32; 2]) -> Option<u64> {
        (u64::from(width) * u64::from(height)).checked_mul(PATH_PIXEL_BYTES)
    }

    /// Release the path-tracing sums when the viewport stops showing that render path.
    pub fn clear_path(&mut self) {
        self.accumulation = None;
    }

    /// Uses resident cook buffers directly. Only CPU-generated maps need an upload.
    pub fn render(
        &mut self,
        scene: &Arc<Scene>,
        maps: [Option<MaterialInput<'_>>; CHANNELS],
        light: &Arc<Lighting>,
        settings: &Settings,
        size: [u32; 2],
    ) -> Result<ViewportFrame, RenderError> {
        self.render_with_memory(scene, maps, light, settings, size, || None)
    }

    /// Include the presentation adapter's latest (total, free) byte counts for large map sets.
    pub fn render_with_memory(
        &mut self,
        scene: &Arc<Scene>,
        maps: [Option<MaterialInput<'_>>; CHANNELS],
        light: &Arc<Lighting>,
        settings: &Settings,
        size: [u32; 2],
        memory: impl FnOnce() -> Option<(u64, u64)>,
    ) -> Result<ViewportFrame, RenderError> {
        let limit = self.device.limits().max_texture_dimension_2d;
        if !self.health.is_ok() || !Self::supports(settings) || size.into_iter().any(|side| side == 0 || side > limit) {
            return Err(RenderError::Unsupported);
        }

        let path = settings.path;
        if path.is_some() && !Self::supports_path_size(&self.device, size) {
            return Err(RenderError::Unsupported);
        }

        let samples = path.map_or(settings.supersample, |pass| pass.sample_count(settings.supersample));
        if path.is_none() || self.accumulation.as_ref().is_some_and(|sum| sum.size != size) {
            self.clear_path();
        }

        let previous_samples = self.accumulation.as_ref().map_or(0, |sum| sum.samples);
        if path.is_some_and(|pass| samples == 0 || (pass.done != 0 && pass.done != previous_samples)) {
            return Err(RenderError::Unsupported);
        }

        let settings = &Settings { path, supersample: samples, ..*settings };
        let frame_slot = self
            .frames
            .iter()
            .position(|f| f.as_ref().is_some_and(|f| f.reusable() && f.size == size))
            .or_else(|| self.frames.iter().position(|f| f.as_ref().is_none_or(ViewportFrame::reusable)))
            .ok_or(RenderError::Timeout)?;

        // Displayed frames own their output, so release obsolete maps before allocating replacements
        // A replacement of the same size refills the old texture instead of allocating and clearing a new one
        let maps = map_slots(maps, settings);
        let mut reusable: [Option<wgpu::Texture>; MAP_SLOTS] = std::array::from_fn(|_| None);
        for (index, ((old, input), reuse)) in self.maps.iter_mut().zip(maps).zip(&mut reusable).enumerate() {
            if !input.is_some_and(|input| old.as_ref().is_some_and(|map| map.matches(input))) {
                *reuse = old.take().zip(input).and_then(|(map, input)| map.reusable_for(index, input));
            }
        }

        // Account for every missing channel before queuing the first texture write
        let missing = self.maps.iter().zip(maps).zip(&reusable).enumerate().filter_map(|(index, ((old, input), reuse))| {
            let input = input?;
            old.is_none().then(|| missing_map::MissingMap {
                size: input.size(),
                kind: MapKind::for_slot(index, input.kind()),
                allocate: reuse.is_none(),
                host: matches!(input, MaterialInput::Host(_)),
            })
        });
        let reserved = || self.device.generate_allocator_report().map(|report| report.total_reserved_bytes);
        if let Err(error) = map_texture::admit(missing, memory, reserved) {
            self.maps.fill_with(|| None);
            return Err(error);
        }

        let mut encoder = self.device.create_command_encoder(&Default::default());
        if self.geometry.as_ref().is_none_or(|geometry| !geometry.matches(scene)) {
            // The displayed frame owns its texture and no longer needs the old geometry
            self.geometry = None;
            self.geometry = Geometry::new(&self.device, scene);
        }

        let geometry = self.geometry.as_ref().ok_or(RenderError::Unsupported)?;
        let mut map_flags = 0;
        let mut converted = std::array::from_fn::<_, MAP_SLOTS, _>(|_| None);
        for (index, input) in maps.iter().copied().enumerate() {
            if let Some(input) = input {
                let kind = MapKind::for_slot(index, input.kind());
                map_flags |= 1 << index;
                if kind == MapKind::ColorOpacity {
                    map_flags |= 1 << (CHANNELS + 4);
                }
                if index >= CHANNELS
                    && match input {
                        MaterialInput::Host(image) => image.integer_sampling(),
                        MaterialInput::Device(image) => crate::compute::maximum_level(image.format).is_some(),
                    }
                {
                    map_flags |= 1 << (index + 2);
                }
                if self.maps[index].is_none() {
                    let unpack = match kind {
                        MapKind::Color => &self.unpack,
                        MapKind::Scalar => &self.unpack_scalar,
                        MapKind::BaseAlpha | MapKind::Opacity => &self.unpack_cutout,
                        MapKind::ColorOpacity => &self.unpack_color_cutout,
                    };
                    let map = MapTexture::new(&self.device, &mut encoder, unpack, input, kind, reusable[index].take());
                    converted[index] = Some(map.ok_or(RenderError::Unsupported)?);
                }
            }
        }

        let lighting = Arc::downgrade(light);
        if self.environment.as_ref().is_none_or(|(owner, _)| !owner.ptr_eq(&lighting)) {
            self.environment = None;
            self.panorama = None;
            let first = light.specular.first().ok_or(RenderError::Unsupported)?;
            let texture = map_texture::texture(&self.device, [first.width, first.height], light.specular.len() as u32);
            for (mip, level) in light.specular.iter().enumerate() {
                map_texture::upload_environment(&self.queue, &texture, mip as u32, level);
            }
            self.environment = Some((lighting, texture.create_view(&Default::default())));
        }

        let (_, environment) = self.environment.as_ref().ok_or(RenderError::Unsupported)?;
        let backdrop = if settings.background == materialcraft_geom::view::Background::Environment
            && let Some(panorama) = &light.panorama
        {
            self.panorama.get_or_insert_with(|| {
                let size = [panorama.width, panorama.height];
                let texture = map_texture::texture(&self.device, size, 1);
                map_texture::upload_environment(&self.queue, &texture, 0, panorama);
                texture.create_view(&Default::default())
            })
        } else {
            environment
        };

        if settings.path.is_some() && self.accumulation.is_none() {
            let bytes = Self::path_buffer_size(size).ok_or(RenderError::Unsupported)?;
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Path tracer sums"),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            });
            self.accumulation = Some(PathAccumulation { buffer, size, samples: 0 });
        }

        let uniforms = uniform::make(scene, light, settings, size, map_flags, geometry.node_count);
        let params = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Viewport camera and material"),
            contents: bytemuck::cast_slice(&uniforms),
            usage: wgpu::BufferUsages::UNIFORM,
        });

        // Binding 20, after the maps: each material's look and the material of each mesh part
        let material_rows = uniform::materials(settings, map_flags);
        let materials = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Viewport materials"),
            contents: bytemuck::cast_slice(&material_rows),
            usage: wgpu::BufferUsages::STORAGE,
        });

        let frame = self.frames[frame_slot].get_or_insert_with(|| ViewportFrame::new(&self.device, &self.queue, &self.health, size));
        if frame.size != size {
            *frame = ViewportFrame::new(&self.device, &self.queue, &self.health, size);
        }

        let bindings = [
            params.as_entire_binding(),
            geometry.nodes.as_entire_binding(),
            geometry.vertices.as_entire_binding(),
            geometry.triangles.as_entire_binding(),
            wgpu::BindingResource::TextureView(&frame.view),
            wgpu::BindingResource::Sampler(&self.sampler),
            wgpu::BindingResource::Sampler(&self.environment_sampler),
            wgpu::BindingResource::TextureView(environment),
        ];
        let entries: Vec<_> = bindings
            .into_iter()
            .chain(converted.iter().zip(&self.maps).map(|(new, old)| {
                let selected = new.as_ref().or(old.as_ref());
                wgpu::BindingResource::TextureView(selected.map_or(&self.empty, |map| &map.view))
            }))
            .chain(std::iter::once(materials.as_entire_binding()))
            .chain(std::iter::once(self.accumulation.as_ref().map_or(&self.no_accumulation, |sum| &sum.buffer).as_entire_binding()))
            .chain(std::iter::once(wgpu::BindingResource::TextureView(backdrop)))
            .enumerate()
            .map(|(index, resource)| wgpu::BindGroupEntry { binding: index as u32, resource })
            .collect();
        let binding = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("3D viewport inputs"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        {
            let mut compute = encoder.begin_compute_pass(&Default::default());
            compute.set_pipeline(&self.pipeline);
            compute.set_bind_group(0, &binding, &[]);
            compute.dispatch_workgroups(size[0].div_ceil(WORKGROUP_SIDE), size[1].div_ceil(WORKGROUP_SIDE), 1);
        }

        // Queue writes retain their textures until submission, even if a later map fails
        for (index, (map, input)) in converted.iter().zip(maps).enumerate() {
            if let (Some(map), Some(MaterialInput::Host(image))) = (map, input) {
                map_texture::upload_host(&self.queue, &map.texture, image, MapKind::for_slot(index, image.kind()));
            }
        }

        let submission = self.queue.submit([encoder.finish()]);

        // Wait on the worker before publishing or reusing writable textures
        let timeout = std::mem::replace(&mut self.next_frame_wait, self.frame_wait);
        if !crate::gpu_wait::wait(&self.health, &self.device, submission, timeout, || false) {
            self.accumulation = None;
            return Err(if self.health.is_ok() { RenderError::Timeout } else { RenderError::Unsupported });
        }

        if let (Some(pass), Some(sum)) = (path, self.accumulation.as_mut()) {
            sum.samples = pass.done + samples;
        }

        for (new, old) in converted.into_iter().zip(&mut self.maps) {
            if new.is_some() {
                *old = new;
            }
        }

        Ok(frame.clone())
    }

    /// After a path tracer pass drew `frame`, run more passes back to back on this thread, each
    /// adding at most `settings.supersample` rays per pixel, until the frame sums the pass's target
    /// or `more` declines another pass. Returns the last frame and the rays per pixel it sums;
    /// settings without a path pass keep `frame` as it is
    pub fn add_path_passes(
        &mut self,
        mut frame: ViewportFrame,
        scene: &Arc<Scene>,
        maps: [Option<MaterialInput<'_>>; CHANNELS],
        light: &Arc<Lighting>,
        settings: &Settings,
        mut more: impl FnMut() -> bool,
    ) -> Result<(ViewportFrame, Option<u32>), RenderError> {
        let Some(mut pass) = settings.path else { return Ok((frame, None)) };
        let size = frame.size;
        loop {
            let summed = self.accumulation.as_ref().map_or(0, |sum| sum.samples);
            if summed >= pass.target || !more() {
                return Ok((frame, Some(summed)));
            }

            // Release this slot for the next pass while the other stays on screen
            drop(frame);
            pass.done = summed;
            frame = self.render_with_memory(scene, maps, light, &Settings { path: Some(pass), ..*settings }, size, || None)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_gpu_device::{Preference, Request};
    use craft_texture::{Image, Kind};

    pub(super) fn compute_device() -> Option<craft_gpu_device::Opened> {
        let required = std::env::var_os("MC_VIEWPORT_GPU_REQUIRED").filter(|value| !value.is_empty());
        assert!(required.as_ref().is_none_or(|value| value == "1"), "set MC_VIEWPORT_GPU_REQUIRED to 1 or leave it empty");
        let required = required.is_some();

        let device = crate::native_gpu_instance().and_then(|instance| craft_gpu_device::open(&instance, None, &Preference::Auto, &Request::default()));
        let Ok(device) = device else {
            assert!(!required, "a compute adapter is required: {device:?}");
            eprintln!("skipping GPU viewport test without a native adapter");
            return None;
        };

        viewport_test_device(device, required)
    }

    fn viewport_test_device(device: craft_gpu_device::Opened, required: bool) -> Option<craft_gpu_device::Opened> {
        let info = device.adapter.get_info();
        eprintln!("viewport adapter {info:?}");

        // Software Vulkan can exercise the same pipeline as hardware even when the app would select CPU rendering
        if !GpuViewport::supports_adapter(&device.device, &device.adapter, info.backend) {
            assert!(!required, "the adapter cannot run the viewport pipeline: {info:?}");
            eprintln!("skipping GPU viewport test on an unsupported adapter");
            return None;
        }

        Some(device)
    }

    #[test]
    fn viewport_tests_reject_devices_with_insufficient_storage_bindings() {
        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };
        let instance = crate::native_gpu_instance().unwrap();
        let limits = wgpu::Limits { max_storage_buffers_per_shader_stage: 4, ..device.device.limits() };
        let request = Request { limits: Some(limits), ..Request::default() };
        let limited = craft_gpu_device::open(&instance, None, &Preference::Auto, &request).unwrap();
        assert!(limited.adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS));

        let accepted = viewport_test_device(limited, false);

        assert!(accepted.is_none(), "a compute adapter without enough storage bindings was admitted");
    }

    #[test]
    fn an_unavailable_resident_map_does_not_queue_the_other_uploads() {
        use materialcraft_core::OutputFormat;
        use materialcraft_nodes::atomic::MaterialImage;

        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };

        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("sphere"));
        let light = Arc::new(Lighting::new("studio"));
        let settings = Settings::default();
        let health = crate::DeviceHealth::new();
        let plane = crate::compute::material_device::gray_plane(&device.device, &device.queue, health.clone(), [1; 2], &[0.5]);
        let unavailable = MaterialImage::new([1; 2], Kind::Gray, OutputFormat::F32, plane, || None);
        health.confirm_device_lost("stale map".into());
        let allocations = || {
            device.device.poll(wgpu::PollType::Poll).unwrap();
            device
                .device
                .generate_allocator_report()
                .map(|report| report.allocations.iter().filter(|item| item.name == "Viewport source texture").map(|item| item.size).sum::<u64>())
        };

        let first = gpu.render(&scene, [None; CHANNELS], &light, &settings, [32; 2]).unwrap();
        let pixels = first.read_rgba8().unwrap();
        let initial = allocations();
        let mut counts = Vec::new();
        for value in [0.1, 0.4, 0.7, 0.9] {
            let host = Image::filled(512, 512, Kind::Gray, [value; 4]);
            let mut maps = [None; CHANNELS];
            maps[2] = Some(MaterialInput::Host(&host));
            maps[3] = Some(MaterialInput::Device(&unavailable));

            assert!(matches!(gpu.render(&scene, maps, &light, &settings, [32; 2]), Err(RenderError::Unsupported)));
            counts.push(allocations());
        }

        eprintln!("Before {initial:?}, rejected map sets {counts:?}");
        assert!(counts.iter().all(|snapshot| snapshot == &initial), "a rejected frame retained uploads");
        let retried = gpu.render(&scene, [None; CHANNELS], &light, &settings, [32; 2]).unwrap();
        assert_eq!(retried.read_rgba8().unwrap(), pixels);
        assert_eq!(first.read_rgba8().unwrap(), pixels);
    }

    #[test]
    fn viewport_shades_the_maps_and_keeps_a_displayed_frame_unchanged() {
        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };

        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("sphere"));
        let light = Arc::new(Lighting::new("studio"));
        let red = Image::filled(16, 16, Kind::Color, [0.8, 0.1, 0.1, 1.0]);
        let blue = Image::filled(16, 16, Kind::Color, [0.1, 0.1, 0.8, 1.0]);
        let mut maps = [None; CHANNELS];
        let settings = Settings::default();
        maps[0] = Some(MaterialInput::Host(&red));
        let first = gpu.render(&scene, maps, &light, &settings, [64, 64]).unwrap();
        maps[0] = Some(MaterialInput::Host(&blue));
        let second = gpu.render(&scene, maps, &light, &settings, [64, 64]).unwrap();
        let first = first.read_rgba8().unwrap();
        let second = second.read_rgba8().unwrap();
        let center = (32 * 64 + 32) * 4;
        assert!(first[center] > first[center + 2], "the old displayed frame was overwritten");
        assert!(second[center + 2] > second[center], "the new material did not reach the viewport");
        let cpu = crate::render(&scene, &crate::Maps { base_color: Some(red), ..Default::default() }, &light, &settings, 64, 64);
        assert!(first[center..center + 3].iter().zip(&cpu[center..center + 3]).all(|(gpu, cpu)| gpu.abs_diff(*cpu) <= 8));
    }

    #[test]
    fn extra_material_images_use_spare_gpu_bindings_without_replacing_the_base_channels() {
        use materialcraft_core::MaterialChannel::{CoatColor, CoatOpacity, CoatRoughness};
        use materialcraft_geom::view::{MaterialValue, View3d};
        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };
        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("sphere"));
        let light = Arc::new(Lighting::new("studio"));
        let tint = Image::filled(4, 4, Kind::Color, [0.75, 0.25, 0.125, 1.0]);
        let level = Image::filled(4, 4, Kind::Gray, [0.75; 4]);
        let roughness = Image::filled(4, 4, Kind::Gray, [0.25; 4]);
        let layout = crate::preview::LayerMaps::pack([false; CHANNELS], [CoatColor, CoatOpacity, CoatRoughness]).unwrap();
        let settings = Settings { layer_maps: layout, ..Settings::default() };
        let maps = std::array::from_fn(|index| match layout.at(index) {
            Some(CoatColor) => Some(MaterialInput::Host(&tint)),
            Some(CoatOpacity) => Some(MaterialInput::Host(&level)),
            Some(CoatRoughness) => Some(MaterialInput::Host(&roughness)),
            _ => None,
        });
        let mapped = gpu.render(&scene, maps, &light, &settings, [32; 2]).unwrap().read_rgba8().unwrap();
        let mut view = View3d::default();
        let mut plain = |view: &View3d| gpu.render(&scene, [None; CHANNELS], &light, &Settings::for_view(view), [32; 2]).unwrap().read_rgba8().unwrap();
        assert!(mapped != plain(&view));
        view.material.insert("coatWeight".into(), MaterialValue::Number(0.75));
        view.material.insert("coatColor".into(), MaterialValue::Color([0.75, 0.25, 0.125]));
        view.material.insert("coatRoughness".into(), MaterialValue::Number(0.25));
        assert!(mapped.iter().zip(plain(&view)).all(|(a, b)| a.abs_diff(b) <= 1));
    }

    #[test]
    fn gpu_opacity_threshold_and_scattering_switches_apply_to_the_active_material() {
        use materialcraft_core::OutputFormat;
        use materialcraft_geom::view::{MaterialValue, Shader, View3d};
        use materialcraft_nodes::atomic::MaterialImage;

        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };
        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("sphere"));
        let light = Arc::new(Lighting::new("studio"));
        let mut draw = |view: &View3d, alpha: f32| {
            let mut maps = [None; CHANNELS];
            let base = Image::filled(4, 4, Kind::Color, [0.25, 0.25, 0.25, alpha]);
            maps[0] = Some(MaterialInput::Host(&base));
            gpu.render(&scene, maps, &light, &Settings::for_view(view), [32; 2]).unwrap().read_rgba8().unwrap()
        };
        let mut view = View3d { shader: Shader::OpenPbr, transparency: true, sss: true, ..Default::default() };
        let clear = draw(&view, 0.0);
        let solid = draw(&view, 1.0);
        let blend = draw(&view, 0.5);
        assert!(blend != clear && blend != solid);
        view.material.insert("opacityThreshold".into(), MaterialValue::Number(0.5));
        assert!(draw(&view, 0.25) == clear);
        assert!(draw(&view, 0.5_f32.next_down()) == clear);
        assert!(draw(&view, 0.5) == solid);
        view.material.insert("opacityThreshold".into(), MaterialValue::Number(0.2));
        assert!(draw(&view, 0.2) == solid);
        view.material.insert("opacityThreshold".into(), MaterialValue::Number(0.0));
        assert!(draw(&view, 0.5) == blend);

        view.material.insert("subsurfaceWeight".into(), MaterialValue::Number(1.0));
        view.material.insert("subsurfaceRadiusScale".into(), MaterialValue::Color([1.0; 3]));
        let neutral = draw(&view, 1.0);
        view.material.insert("scatteringRedShift".into(), MaterialValue::Number(1.0));
        let shifted = draw(&view, 1.0);
        assert!(shifted != neutral);
        view.material.insert("scatter".into(), MaterialValue::Toggle(false));
        assert!(draw(&view, 1.0) == solid);
        view.material.insert("scatter".into(), MaterialValue::Toggle(true));
        assert!(draw(&view, 1.0) == shifted);
        view.sss = false;
        assert!(draw(&view, 1.0) == solid);

        // An explicit mask overrides the opposite base alpha, including on resident planes.
        let mut view = View3d { shader: Shader::OpenPbr, transparency: true, sss: true, ..Default::default() };
        let gray = |alpha| Image::filled(4, 4, Kind::Gray, [alpha; 4]);
        let red = Image::filled(4, 4, Kind::Color, [1.0, 0.0, 0.0, 1.0]).with_integer_sampling(true);
        let cpu = craft_texture::luminance(red.sample_stored(0.5, 0.5, true));
        let rounded_luminance = (cpu * 65535.0).round() / 65535.0;
        let threshold = (cpu + rounded_luminance) * 0.5;
        assert!(cpu < threshold && threshold < rounded_luminance);
        for (threshold, mask, format, expected, opposite) in [
            (0.2, gray(0.2), OutputFormat::F32, &solid, 0.0),
            (threshold, red, OutputFormat::U16, &clear, 1.0),
            (0.5, gray(0.5_f32.next_down()), OutputFormat::F32, &clear, 1.0),
        ] {
            view.material.insert("opacityThreshold".into(), MaterialValue::Number(threshold));
            let base = Image::filled(4, 4, Kind::Color, [0.25, 0.25, 0.25, opposite]);
            let plane = crate::compute::material_device::resident_test_plane(&device.device, &device.queue, device.health.clone(), &mask);
            let resident = MaterialImage::new([4; 2], mask.kind(), format, plane, || None);
            for input in [MaterialInput::Host(&mask), MaterialInput::Device(&resident)] {
                let mut maps = [None; CHANNELS];
                maps[0] = Some(MaterialInput::Host(&base));
                maps[6] = Some(input);
                let frame = gpu.render(&scene, maps, &light, &Settings::for_view(&view), [32; 2]).unwrap();
                assert!(&frame.read_rgba8().unwrap() == expected, "{format:?} mask at threshold {threshold}");
            }
        }
    }

    #[test]
    fn tangent_maps_rotate_gpu_highlights_independently() {
        use materialcraft_core::MaterialChannel::{CoatTangent, Tangent};
        use materialcraft_geom::view::{MaterialValue, PointLight, Shader, View3d};

        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };
        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("sphere"));
        let light = Arc::new(Lighting::new("studio"));
        let quarter_turn = Image::filled(8, 8, Kind::Color, [0.5, 1.0, 0.5, 1.0]);
        let mut draw = |view: &View3d, channel| {
            let mut settings = Settings::for_view(view);
            let mut maps = [None; CHANNELS];
            if let Some(channel) = channel {
                settings.layer_maps = crate::preview::LayerMaps::pack([false; CHANNELS], [channel]).unwrap();
                let slot = (0..CHANNELS).find(|&i| settings.layer_maps.at(i) == Some(channel)).unwrap();
                maps[slot] = Some(MaterialInput::Host(&quarter_turn));
            }
            gpu.render(&scene, maps, &light, &settings, [32; 2]).unwrap().read_rgba8().unwrap()
        };
        for environment in [true, false] {
            for (channel, other, strength) in [(Tangent, CoatTangent, "specularAnisotropy"), (CoatTangent, Tangent, "coatAnisotropy")] {
                let mut view = View3d { shader: Shader::OpenPbr, env_enabled: environment, ..Default::default() };
                view.lights[0] = PointLight { enabled: !environment, yaw: view.yaw + 25.0, pitch: view.pitch, ..view.lights[0] };
                view.material.insert("coatWeight".into(), MaterialValue::Number(1.0));
                view.material.insert("coatRoughness".into(), MaterialValue::Number(0.3));
                assert!(draw(&view, Some(channel)) == draw(&view, None));
                view.material.insert(strength.into(), MaterialValue::Number(0.85));
                let original = draw(&view, None);
                assert!(draw(&view, Some(other)) == original);
                let turned = draw(&view, Some(channel));
                assert!(turned != original, "{channel:?} had no effect with environment lighting {environment}");
                view.material.insert(channel.id().into(), MaterialValue::Color([0.5, 1.0, 0.5]));
                assert!(draw(&view, None) == turned);
                view.disabled.insert(channel.id().into());
                assert!(draw(&view, Some(channel)) == original);
            }
        }
    }

    #[test]
    fn mapped_base_weight_scales_the_base_texture_only_on_openpbr() {
        use materialcraft_core::MaterialChannel::BaseWeight;
        use materialcraft_geom::view::{Shader, View3d};

        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };
        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("sphere"));
        let light = Arc::new(Lighting::new("studio"));
        let tint = Image::filled(8, 8, Kind::Color, [0.5, 0.25, 0.125, 1.0]);
        let mask = Image::gray(8, 8, |x, _| (x % 2) as f32);
        let painted = Image::generate(8, 8, Kind::Color, |x, _| {
            let weight = (x % 2) as f32;
            [0.5 * weight, 0.25 * weight, 0.125 * weight, 1.0]
        });

        let mut occupied = [false; CHANNELS];
        occupied[0] = true;
        let layout = crate::preview::LayerMaps::pack(occupied, [BaseWeight]).unwrap();
        let mut draw = |shader, base: &Image, weighted| {
            let mut settings = Settings::for_view(&View3d { shader, ..Default::default() });
            let mut maps = [None; CHANNELS];
            maps[0] = Some(MaterialInput::Host(base));
            if weighted {
                settings.layer_maps = layout;
                let slot = (0..CHANNELS).find(|&i| layout.at(i) == Some(BaseWeight)).unwrap();
                maps[slot] = Some(MaterialInput::Host(&mask));
            }
            gpu.render(&scene, maps, &light, &settings, [32; 2]).unwrap().read_rgba8().unwrap()
        };

        let mapped = draw(Shader::OpenPbr, &tint, true);
        assert!(mapped != draw(Shader::OpenPbr, &tint, false));
        // Filtering the weight and color separately can change the final byte by one
        assert!(mapped.iter().zip(draw(Shader::OpenPbr, &painted, false)).all(|(a, b)| a.abs_diff(b) <= 1));
        assert!(draw(Shader::MetallicRoughness, &tint, true) == draw(Shader::MetallicRoughness, &tint, false));
    }

    #[test]
    fn a_color_map_on_a_scalar_channel_shades_as_its_luminance_from_the_host_and_the_device() {
        use materialcraft_core::OutputFormat;
        use materialcraft_nodes::atomic::MaterialImage;

        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };

        // An odd width leaves a padded staging row and a half-filled last word in the scalar unpack
        // Fifteenths and thirds divide 65535, so the resident U16 codes hold the same samples as the host image
        let size = [13, 7];
        let rgb = |x: u32, y: u32| [x as f32 / 15.0, y as f32 / 15.0, ((x + y) % 4) as f32 / 3.0];
        let color = Image::generate(size[0], size[1], Kind::Color, |x, y| {
            let [r, g, b] = rgb(x, y);
            [r, g, b, 1.0]
        });
        let luminance = Image::gray(size[0], size[1], |x, y| {
            let [r, g, b] = rgb(x, y);
            0.2126 * r + 0.7152 * g + 0.0722 * b
        });
        let red = Image::gray(size[0], size[1], |x, y| rgb(x, y)[0]);
        let resident = |image: &Image| {
            let plane = crate::compute::material_device::resident_test_plane(&device.device, &device.queue, device.health.clone(), image);
            MaterialImage::new(size, image.kind(), OutputFormat::U16, plane, || None)
        };
        let resident_color = resident(&color);
        let resident_luminance = resident(&luminance);

        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("sphere"));
        let light = Arc::new(Lighting::new("studio"));
        let settings = Settings::default();
        let mut draw = |roughness: MaterialInput<'_>| {
            let mut maps = [None; CHANNELS];
            maps[2] = Some(roughness);
            gpu.render(&scene, maps, &light, &settings, [64, 64]).unwrap().read_rgba8().unwrap()
        };
        let expected = draw(MaterialInput::Host(&luminance));
        let cases = [
            ("host color", MaterialInput::Host(&color)),
            ("device color", MaterialInput::Device(&resident_color)),
            ("device gray", MaterialInput::Device(&resident_luminance)),
        ];

        // Each case starts from a texture that holds one channel, so a refill it skips keeps the wrong picture
        for (case, roughness) in cases {
            let red_only = draw(MaterialInput::Host(&red));
            assert!(red_only.iter().zip(&expected).any(|(red, expected)| red.abs_diff(*expected) > 1), "the fixture must tell luminance from one channel");

            let frame = draw(roughness);
            assert!(frame.iter().zip(&expected).all(|(shown, expected)| shown.abs_diff(*expected) <= 1), "{case} roughness differs from its luminance");
        }
    }

    #[test]
    fn a_recooked_scalar_map_refills_its_half_float_texture() {
        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };

        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("sphere"));
        let light = Arc::new(Lighting::new("studio"));
        let settings = Settings::default();
        let side = 512;
        let smooth = Image::filled(side, side, Kind::Gray, [0.1; 4]);
        let rough = Image::filled(side, side, Kind::Gray, [0.9; 4]);
        let source_allocations = || {
            device.device.generate_allocator_report().map(|report| {
                report
                    .allocations
                    .into_iter()
                    .filter(|allocation| allocation.name == "Viewport source texture")
                    .map(|allocation| allocation.size)
                    .collect::<Vec<_>>()
            })
        };
        let roughness = |image| {
            let mut maps = [None; CHANNELS];
            maps[2] = Some(MaterialInput::Host(image));
            maps
        };

        gpu.render(&scene, [None; CHANNELS], &light, &settings, [64, 64]).unwrap();
        let without_map = source_allocations();
        let first = gpu.render(&scene, roughness(&smooth), &light, &settings, [64, 64]).unwrap().read_rgba8().unwrap();
        let texture = gpu.maps[2].as_ref().unwrap().texture.clone();
        let with_map = source_allocations();
        let second = gpu.render(&scene, roughness(&rough), &light, &settings, [64, 64]).unwrap().read_rgba8().unwrap();
        let after_recook = source_allocations();

        assert!(first != second, "the refilled texture kept the old map");
        assert!(gpu.maps[2].as_ref().unwrap().texture == texture, "the same-size recook allocated another texture");
        if let (Some(without_map), Some(with_map), Some(after_recook)) = (without_map, with_map, after_recook) {
            let added: u64 = with_map.iter().sum::<u64>() - without_map.iter().sum::<u64>();
            let texels = u64::from(side) * u64::from(side);

            // Drivers may pad an optimally tiled image, but far less than the four halves per texel of a color map
            assert!((2 * texels..4 * texels).contains(&added), "a scalar map took {added} bytes for {texels} texels");
            assert_eq!(after_recook, with_map, "the recook changed the source texture allocations");
        }
    }

    #[test]
    fn viewport_finds_the_nearest_surface_where_parts_hide_each_other() {
        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };

        // The handle and lid occlude differently shaded faces of the crate from above
        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("crate"));
        let light = Arc::new(Lighting::new("studio"));
        let view = materialcraft_geom::view::View3d { pitch: 35.0, shader: materialcraft_geom::view::Shader::Lambert, ..Default::default() };
        let settings = Settings::for_view(&view);

        let side = 96;
        let shown = gpu.render(&scene, [None; CHANNELS], &light, &settings, [side, side]).unwrap().read_rgba8().unwrap();
        let cpu = crate::render(&scene, &crate::Maps::default(), &light, &settings, side, side);

        let differing = shown.chunks(4).zip(cpu.chunks(4)).filter(|(gpu, cpu)| gpu[..3].iter().zip(&cpu[..3]).any(|(g, c)| g.abs_diff(*c) > 8)).count();

        // Edge pixels may round either way
        assert!(differing * 100 < 3 * (side * side) as usize, "{differing} pixels show another surface than on the CPU");
    }

    /// Pixels whose color differs by more than 8 of 255 in any channel
    fn differing(first: &[u8], second: &[u8]) -> usize {
        first.chunks(4).zip(second.chunks(4)).filter(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(a, b)| a.abs_diff(*b) > 8)).count()
    }

    #[test]
    fn viewport_traces_the_cpu_ambient_occlusion_rays() {
        use materialcraft_geom::view::{Shader, View3d};

        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };

        // The ball rests on its base, so the rays find the mesh around where they meet
        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("material_ball"));
        let light = Arc::new(Lighting::new("studio"));
        let side = 96;
        let pixels = (side * side) as usize;

        // Rays that graze an edge may decide either way, but far fewer pixels than the rays darken
        // One ray leaves a pixel open or covered, so a seed or tangent unlike the CPU's flips many pixels
        // Two samples take the Hammersley offsets, four the 2×2 grid
        for (rays, supersample, slack) in [(8, 4, 4), (1, 1, 10), (1, 2, 10)] {
            let view =
                View3d { pitch: 20.0, shader: Shader::Lambert, shadows: false, ambient_occlusion: rays, ambient_occlusion_opacity: 1.0, ..Default::default() };
            let settings = Settings { supersample, ..Settings::for_view(&view) };

            let shown = gpu.render(&scene, [None; CHANNELS], &light, &settings, [side, side]).unwrap().read_rgba8().unwrap();
            let cpu = crate::render(&scene, &crate::Maps::default(), &light, &settings, side, side);
            let open = crate::render(&scene, &crate::Maps::default(), &light, &Settings { ao_rays: 0, ..settings }, side, side);

            let occluded = differing(&open, &cpu);
            let off = differing(&shown, &cpu);
            assert!(occluded * 100 > pixels, "{rays} rays at {supersample} samples: the fixture must have occluded surfaces");
            assert!(
                off * 100 < 3 * pixels && off * slack < occluded,
                "{rays} rays at {supersample} samples: {off} pixels are occluded otherwise than on the CPU, {occluded} by the rays"
            );
        }
    }

    #[test]
    fn viewport_wireframe_matches_the_cpu_lines() {
        use materialcraft_geom::view::{Projection, Shader, View3d};

        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };

        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("cube"));
        let light = Arc::new(Lighting::new("studio"));
        let side = 96;
        let pixels = (side * side) as usize;
        for projection in [Projection::Perspective, Projection::Orthographic] {
            let view = View3d { pitch: 30.0, yaw: 30.0, shader: Shader::Lambert, shadows: false, wireframe: true, projection, ..Default::default() };
            let settings = Settings::for_view(&view);

            let shown = gpu.render(&scene, [None; CHANNELS], &light, &settings, [side, side]).unwrap().read_rgba8().unwrap();
            let cpu = crate::render(&scene, &crate::Maps::default(), &light, &settings, side, side);
            let solid = crate::render(&scene, &crate::Maps::default(), &light, &Settings { wireframe: false, ..settings }, side, side);

            // The lines change about 7% (orthographic) to 10% (perspective) of this cube's pixels
            assert!(differing(&solid, &cpu) * 20 > pixels, "the wireframe must change the faces");

            // Pixels on the edge of a line may round either way
            let off = differing(&shown, &cpu);
            assert!(off * 100 < 3 * pixels, "{projection:?}: {off} pixels differ from the CPU lines");
        }
    }

    #[test]
    fn transmission_volume_maps_match_the_gpu_material_controls() {
        use materialcraft_core::MaterialChannel::{
            TransmissionDispersionAbbeNumber, TransmissionDispersionScale, TransmissionScatter, TransmissionScatterAnisotropy,
        };
        use materialcraft_geom::view::{MaterialValue, View3d};

        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };
        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("sphere"));
        let light = Arc::new(Lighting::new("studio"));
        let scatter = Image::filled(4, 4, Kind::Color, [0.5, 0.25, 0.0, 1.0]);
        let signed = Image::filled(4, 4, Kind::Gray, [-0.5; 4]);
        let scale = Image::filled(4, 4, Kind::Gray, [1.0; 4]);
        let abbe = Image::filled(4, 4, Kind::Gray, [10.0; 4]);
        let roles = [TransmissionScatter, TransmissionScatterAnisotropy, TransmissionDispersionScale, TransmissionDispersionAbbeNumber];
        let layout = crate::preview::LayerMaps::pack([false; CHANNELS], roles).unwrap();
        let maps = std::array::from_fn(|index| match layout.at(index) {
            Some(TransmissionScatter) => Some(MaterialInput::Host(&scatter)),
            Some(TransmissionScatterAnisotropy) => Some(MaterialInput::Host(&signed)),
            Some(TransmissionDispersionScale) => Some(MaterialInput::Host(&scale)),
            Some(TransmissionDispersionAbbeNumber) => Some(MaterialInput::Host(&abbe)),
            _ => None,
        });
        let mut view = View3d::default();
        view.material.insert("transmissionWeight".into(), MaterialValue::Number(1.0));
        view.material.insert("transmissionDepth".into(), MaterialValue::Number(1.0));
        let settings = Settings { layer_maps: layout, ..Settings::for_view(&view) };
        let mapped = gpu.render(&scene, maps, &light, &settings, [32; 2]).unwrap().read_rgba8().unwrap();
        let mut draw = |view: &View3d| gpu.render(&scene, [None; CHANNELS], &light, &Settings::for_view(view), [32; 2]).unwrap().read_rgba8().unwrap();
        let clear = draw(&view);
        view.material.insert("transmissionScatter".into(), MaterialValue::Color([0.5, 0.25, 0.0]));
        let isotropic = draw(&view);
        assert!(isotropic != clear);
        view.material.insert("transmissionScatterAnisotropy".into(), MaterialValue::Number(-0.5));
        let directional = draw(&view);
        assert!(directional != isotropic);
        view.material.insert("transmissionDispersionScale".into(), MaterialValue::Number(1.0));
        let dispersed = draw(&view);
        assert!(dispersed != directional);
        view.material.insert("transmissionDispersionAbbeNumber".into(), MaterialValue::Number(10.0));
        let both = draw(&view);
        assert!(both != dispersed);
        assert!(mapped.iter().zip(both).all(|(a, b)| a.abs_diff(b) <= 1));
    }

    #[test]
    fn emissive_map_brightness_is_local_to_each_painted_material() {
        use materialcraft_geom::view::{MaterialValue, SceneMaterial, Shader, View3d};

        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };
        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("crate"));
        let light = Arc::new(Lighting::new("studio"));
        let glow = Image::filled(2, 2, Kind::Color, [0.5, 0.0, 0.0, 1.0]);
        let mut maps = [None; CHANNELS];
        maps[5] = Some(MaterialInput::Host(&glow));
        let mut draw = |view: &View3d| {
            let settings = Settings { materials: crate::MeshMaterials::of(view, &scene.mesh), ..Settings::for_view(view) };
            gpu.render(&scene, maps, &light, &settings, [32; 2]).unwrap().read_rgba8().unwrap()
        };

        let mut view = View3d { pitch: 35.0, shader: Shader::Unlit, ..Default::default() };
        view.material.insert("baseColor".into(), MaterialValue::Color([0.0; 3]));
        view.materials.push(SceneMaterial { parts: vec!["Lid".into()], shader: view.shader, material: view.material.clone(), ..Default::default() });
        let full = draw(&view);
        view.materials[0].material.insert("emissionLuminance".into(), MaterialValue::Number(0.0));
        let dark_lid = draw(&view);
        view.material.insert("emissionLuminance".into(), MaterialValue::Number(0.5));
        let dim_sides = draw(&view);
        assert!(full.iter().zip(&dark_lid).any(|(lit, dark)| lit > dark), "the lid stayed lit");
        assert!(dark_lid.iter().zip(&dim_sides).any(|(lit, dim)| lit > dim), "turning off the lid also turned off the sides");
    }

    #[test]
    fn viewport_mesh_info_matches_the_cpu_alone_and_beside_another_material() {
        use materialcraft_geom::view::{MeshInfo, SceneMaterial, Shader, View3d};

        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };

        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("crate"));
        let light = Arc::new(Lighting::new("studio"));
        let side = 64;
        let pixels = (side * side) as usize;
        let mut draw = |view: &View3d| {
            let settings = Settings { materials: crate::MeshMaterials::of(view, &scene.mesh), ..Settings::for_view(view) };
            let shown = gpu.render(&scene, [None; CHANNELS], &light, &settings, [side, side]).unwrap().read_rgba8().unwrap();
            (shown, crate::render(&scene, &crate::Maps::default(), &light, &settings, side, side))
        };

        for &mesh_info in MeshInfo::ALL {
            let alone = View3d { pitch: 35.0, shader: Shader::MeshInfo, mesh_info, ..Default::default() };

            // An unlit default with Mesh Info on the lid mixes a color with data in one frame
            // With no lit material in it the ground plane stays off
            let mut beside = View3d { shader: Shader::Unlit, ground_plane: true, ..alone.clone() };
            beside.materials.push(SceneMaterial { parts: vec!["Lid".into()], shader: Shader::MeshInfo, ..Default::default() });
            for (case, view) in [("alone", alone), ("beside unlit", beside)] {
                let (shown, cpu) = draw(&view);
                let off = differing(&shown, &cpu);
                assert!(off * 100 < 3 * pixels, "{mesh_info:?} {case}: {off} pixels differ from the CPU");
            }
        }
    }

    #[test]
    fn viewport_uses_the_painted_materials_height_switch() {
        use materialcraft_geom::view::{HeightTechnique, SceneMaterial, View3d};

        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };

        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("cube"));
        let light = Arc::new(Lighting::new("studio"));
        let stripes = Image::gray(16, 16, |x, _| (x % 2) as f32);
        let height = Image::filled(16, 16, Kind::Gray, [1.0; 4]);
        let mut maps = [None; CHANNELS];
        maps[0] = Some(MaterialInput::Host(&stripes));
        maps[7] = Some(MaterialInput::Host(&height));
        let mut view = View3d { technique: HeightTechnique::Parallax, height_scale: 0.2, ..View3d::default() };
        view.materials.push(SceneMaterial { parts: scene.mesh.materials.clone(), ..Default::default() });
        let mut draw = |view: &View3d| {
            let settings = Settings { materials: crate::MeshMaterials::of(view, &scene.mesh), ..Settings::for_view(view) };
            gpu.render(&scene, maps, &light, &settings, [32, 32]).unwrap().read_rgba8().unwrap()
        };

        let raised = draw(&view);
        view.materials[0].disabled.insert("height".into());
        let flat = draw(&view);
        view.disabled.insert("height".into());
        let both_flat = draw(&view);

        assert!(raised != flat, "the assigned material's height switch must affect its texture");
        assert!(flat == both_flat, "the unassigned default must not shift the texture");
    }

    #[test]
    fn path_reflections_see_through_a_transparent_pane() {
        check_secondary_visibility(true);
    }

    #[test]
    fn diffuse_bounces_see_through_a_transparent_pane() {
        check_secondary_visibility(false);
    }

    #[test]
    fn transmission_replaces_diffuse_light_on_bounce_hits() {
        use materialcraft_geom::primitives::plane;
        use materialcraft_geom::view::{MaterialValue, SceneMaterial, Shader, View3d};

        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };

        // Backface culling hides the two upper planes from the camera while the receiver sees their undersides
        let mut mesh = plane(2.0, 1);
        for (name, height) in [("Pane", 0.1), ("Emitter", 0.2)] {
            let mut layer = plane(2.0, 1);
            layer.materials[0] = name.into();
            layer.positions.iter_mut().for_each(|point| point.y = height);
            layer.indices.reverse();
            mesh.append(&layer);
        }

        let mut view = View3d { pitch: 60.0, env_enabled: false, ..Default::default() };
        view.ambient.enabled = true;
        view.ambient.color = [0.25; 3];
        view.lights.iter_mut().for_each(|light| light.enabled = false);
        let mut pane = SceneMaterial { parts: vec!["Pane".into()], shader: Shader::OpenPbr, ..Default::default() };
        pane.material.insert("baseColor".into(), MaterialValue::Color([1.0; 3]));
        let mut emitter = SceneMaterial { parts: vec!["Emitter".into()], shader: Shader::Unlit, ..Default::default() };
        emitter.material.insert("baseColor".into(), MaterialValue::Color([0.25; 3]));
        view.materials.extend([pane, emitter]);
        let scene = Arc::new(Scene::new(mesh));
        let light = Arc::new(Lighting::new("studio"));
        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let path = crate::PathPass { done: 0, target: 4, reflections: 0.0, roughness: 0.0 };
        let mut draw = |opacity, transmission, emission| {
            let pane = &mut view.materials[0].material;
            for (parameter, value) in [("geometryOpacity", opacity), ("transmissionWeight", transmission), ("emissionLuminance", emission)] {
                pane.insert(parameter.into(), MaterialValue::Number(value));
            }

            let settings = Settings { path: Some(path), supersample: 4, materials: crate::MeshMaterials::of(&view, &scene.mesh), ..Settings::for_view(&view) };
            gpu.render(&scene, [None; CHANNELS], &light, &settings, [16, 16]).unwrap().read_rgba8().unwrap()
        };

        let invisible = draw(0.0, 1.0, 0.0);
        let transmitting = draw(1.0, 1.0, 0.0);
        let emissive = draw(1.0, 1.0, 1.0);

        assert!(invisible == transmitting, "a white transmitting pane added diffuse light to the return");
        assert!(emissive.iter().zip(&transmitting).any(|(emitted, plain)| emitted > plain), "transmission suppressed the pane's emission");
    }

    fn check_secondary_visibility(reflection: bool) {
        use materialcraft_geom::primitives::plane;
        use materialcraft_geom::view::{MaterialValue, SceneMaterial, Shader, View3d};

        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };

        // The camera sees only the receiver while upward rays enter the pane and then the emitter
        let mut mesh = if reflection { Default::default() } else { plane(2.0, 1) };
        let mut view = View3d { transparency: true, backface_culling: true, pitch: 60.0, env_enabled: false, ..Default::default() };
        for (name, height, opacity) in [("Pane", 0.1, 0.0), ("Emitter", 0.2, 1.0)] {
            let mut layer = plane(2.0, 1);
            layer.materials[0] = name.into();
            layer.positions.iter_mut().for_each(|point| point.y = height);
            layer.indices.reverse();
            mesh.append(&layer);
            let mut material = SceneMaterial { parts: vec![name.into()], shader: Shader::Unlit, ..Default::default() };
            material.material.insert("geometryOpacity".into(), MaterialValue::Number(opacity));
            view.materials.push(material);
        }

        let scene = Arc::new(Scene::new(mesh));
        let light = Arc::new(Lighting::new("studio"));
        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let path = crate::PathPass { done: 0, target: 4, reflections: 1.0, roughness: 0.0 };
        let ground = reflection.then_some(crate::Ground { height: -0.1, shadow_intensity: 0.0 });
        let mut draw = |pane, emitter| {
            for (material, color) in view.materials.iter_mut().zip([pane, emitter]) {
                material.material.insert("baseColor".into(), MaterialValue::Color(color));
            }

            let settings =
                Settings { path: Some(path), supersample: 4, ground, materials: crate::MeshMaterials::of(&view, &scene.mesh), ..Settings::for_view(&view) };
            gpu.render(&scene, [None; CHANNELS], &light, &settings, [16, 16]).unwrap().read_rgba8().unwrap()
        };

        let red = [1.0, 0.0, 0.0];
        let blue = [0.0, 0.0, 1.0];
        let original = draw(red, blue);
        let changed_pane = draw(blue, blue);
        let changed_emitter = draw(red, red);

        assert!(original == changed_pane, "an invisible pane contributed light");
        assert!(original != changed_emitter, "the receiver did not see the emitter");
    }

    #[test]
    fn viewport_panorama_follows_the_cpu_when_switching_environments_with_lighting_off() {
        use materialcraft_geom::view::Background;

        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };
        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("sphere"));
        let source_allocations = || {
            device.device.generate_allocator_report().map(|report| {
                report
                    .allocations
                    .into_iter()
                    .filter(|allocation| allocation.name == "Viewport source texture")
                    .map(|allocation| allocation.size)
                    .collect::<Vec<_>>()
            })
        };
        let initial_count = source_allocations().map(|allocations| allocations.len());

        for &(id, file) in materialcraft_geom::view::ENVIRONMENTS {
            let light = Arc::new(Lighting::new(id));
            let owner = Arc::downgrade(&light);
            let photo = light.panorama.as_ref().expect(file);
            assert!(photo.width > light.specular[0].width && photo.height > light.specular[0].height);
            for rotation in [0.0, 90.0] {
                let settings = Settings { env_light: false, background: Background::Environment, env_rotation: rotation, ..Settings::default() };
                let cpu = crate::render(&scene, &crate::Maps::default(), &light, &settings, 48, 32);
                let frame = gpu.render(&scene, [None; CHANNELS], &light, &settings, [48, 32]).unwrap().read_rgba8().unwrap();

                // Allow half-float filtering error on the sky-only top row
                let error: u32 = frame[..48 * 4].iter().zip(&cpu).map(|(gpu, cpu)| u32::from(gpu.abs_diff(*cpu))).sum();
                assert!(error < 48 * 3 * 2, "{file} background error {error} at {rotation} degrees");
            }

            let allocations = source_allocations();
            if let (Some(allocations), Some(initial_count)) = (&allocations, initial_count) {
                assert_eq!(allocations.len(), initial_count + 2, "only the current lighting mip chain and panorama should remain");
            }

            eprintln!("{id}: panorama {} bytes, source texture allocations {allocations:?}", photo.data.len() * size_of::<[f32; 3]>());
            drop(light);
            assert!(owner.upgrade().is_none(), "the GPU cache retained the CPU lighting");
        }

        drop(gpu);
        device.device.poll(wgpu::PollType::Poll).unwrap();
        let remaining = source_allocations();
        assert!(remaining.as_ref().is_none_or(Vec::is_empty), "source textures outlived the GPU viewport: {remaining:?}");
        eprintln!("after viewport drop: source texture allocations {remaining:?}");
    }

    #[test]
    fn assigned_unlit_colors_match_the_cpu_over_the_background() {
        use materialcraft_geom::view::{MaterialValue, SceneMaterial, Shader, View3d};

        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };

        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("cube"));
        let light = Arc::new(Lighting::new("studio"));
        let mut view = View3d { transparency: true, shader: Shader::Unlit, exposure: 2.0, ..Default::default() };
        view.material.insert("geometryOpacity".into(), MaterialValue::Number(0.5));
        view.material.insert("baseColor".into(), MaterialValue::Color([0.2, 0.1, 0.05]));
        let control = Settings { supersample: 4, ..Settings::for_view(&view) };
        let expected = crate::render(&scene, &crate::Maps::default(), &light, &control, 32, 32);
        view.materials.push(SceneMaterial {
            shader: view.shader,
            parts: scene.mesh.materials.clone(),
            material: std::mem::take(&mut view.material),
            ..Default::default()
        });
        view.shader = Shader::OpenPbr;
        let settings = Settings { supersample: 4, materials: crate::MeshMaterials::of(&view, &scene.mesh), ..Settings::for_view(&view) };

        let shown = gpu.render(&scene, [None; CHANNELS], &light, &settings, [32, 32]).unwrap().read_rgba8().unwrap();
        let cpu = crate::render(&scene, &crate::Maps::default(), &light, &settings, 32, 32);

        assert!(shown.iter().zip(&expected).filter(|(actual, expected)| actual.abs_diff(**expected) > 2).count() < 32, "GPU used the default exposure");
        assert_eq!(cpu, expected);
    }

    #[test]
    fn viewport_path_passes_stop_at_the_target_sample_count() {
        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };

        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let scene = Arc::new(Scene::builtin("sphere"));
        let light = Arc::new(Lighting::new("studio"));
        let size = [29, 23];
        let target = 11;
        let batch = 8;
        let mut path = crate::PathPass { done: 0, target, reflections: 0.0, roughness: 0.0 };
        let mut settings = Settings { supersample: target, path: Some(path), ..Settings::default() };

        let single = gpu.render(&scene, [None; CHANNELS], &light, &settings, size).unwrap().read_rgba8().unwrap();
        settings.supersample = batch;
        gpu.render(&scene, [None; CHANNELS], &light, &settings, size).unwrap();
        path.done = batch;
        settings.path = Some(path);
        let split = gpu.render(&scene, [None; CHANNELS], &light, &settings, size).unwrap().read_rgba8().unwrap();

        assert!(single.iter().zip(&split).all(|(single, split)| single.abs_diff(*split) <= 1), "the last pass added rays beyond the target");

        // One job that runs its passes back to back sums the same rays as a single pass
        let batch = 3;
        let path = crate::PathPass { done: 0, ..path };
        let settings = Settings { supersample: batch, path: Some(path), ..settings };
        let first = gpu.render(&scene, [None; CHANNELS], &light, &settings, size).unwrap();
        let (one, one_summed) = gpu.add_path_passes(first, &scene, [None; CHANNELS], &light, &settings, || false).unwrap();
        assert_eq!(one_summed, Some(batch), "a declined pass still ran");
        drop(one);

        let first = gpu.render(&scene, [None; CHANNELS], &light, &settings, size).unwrap();
        let mut passes = 1;
        let (job, summed) = gpu
            .add_path_passes(first, &scene, [None; CHANNELS], &light, &settings, || {
                passes += 1;
                true
            })
            .unwrap();
        let job = job.read_rgba8().unwrap();

        assert_eq!((summed, passes), (Some(target), target.div_ceil(batch)), "the job stopped before the target or passed it");
        assert!(single.iter().zip(&job).all(|(single, job)| single.abs_diff(*job) <= 1), "back-to-back passes differ from one pass");
    }

    #[test]
    fn switching_to_a_ray_traced_frame_releases_the_path_sums() {
        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(device) = compute_device() else { return };

        let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
        let light = Arc::new(Lighting::new("studio"));
        let path = crate::PathPass { done: 0, target: 4, reflections: 0.0, roughness: 0.0 };
        let ray = Settings { supersample: 1, ..Settings::default() };
        let settings = Settings { path: Some(path), ..ray };
        let report = || {
            device.device.generate_allocator_report().map(|report| {
                report.allocations.into_iter().filter(|allocation| allocation.name == "Path tracer sums").map(|allocation| allocation.size).collect::<Vec<_>>()
            })
        };

        for (name, size) in [("plane", [256, 160]), ("sphere", [386, 214])] {
            let scene = Arc::new(Scene::builtin(name));
            let frame = gpu.render(&scene, [None; CHANNELS], &light, &settings, size).unwrap();
            let pixels = frame.read_rgba8().unwrap();
            let allocated = gpu.accumulation.as_ref().unwrap().buffer.size();
            let live = report();

            gpu.render(&scene, [None; CHANNELS], &light, &ray, size).unwrap();
            let after = report();

            assert!(gpu.accumulation.is_none(), "the ray tracer retained the path sums");
            assert_eq!(frame.size, size, "the previous displayed frame remains usable");
            assert!(frame.read_rgba8().unwrap() == pixels, "the replacement changed the retained pixels");
            if let (Some(live), Some(after)) = (&live, &after) {
                assert_eq!(live.len(), 1, "exactly one accumulator should be live");
                assert!(after.is_empty(), "the accumulator still has a device allocation: {after:?}");
            }
            eprintln!("{name} {size:?}: path buffer {allocated} bytes, device allocation with path {live:?}, after ray frame {after:?}");
        }
    }
}

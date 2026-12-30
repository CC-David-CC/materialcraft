//! The 2D view's picture of a material image that stays on the device: a compute pass turns the resident plane into
//! the view's display pixels in a texture the window samples, so plain viewing reads nothing back to the host.
mod display_settings;
mod displayed_picture;
mod picture;

use std::{sync::Arc, time::Duration};

use craft_texture::{Image, ImageBacking};
use materialcraft_nodes::atomic::MaterialImage;
use wgpu::util::DeviceExt;

use crate::compute::material_device::resident_plane;
pub use display_settings::DisplaySettings;
pub use displayed_picture::DisplayedPicture;
use picture::Picture;

const PICTURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// The background's full share in thousandths
pub const MIX_ONE: u32 = 1000;
/// The low byte of the shader flags holds display options
const MIX_SHIFT: u32 = 8;
/// The shader's workgroup side
const WORKGROUP_SIDE: u32 = 8;
/// The widest block one picture texel averages: a farther zoom lets the window's sampler shrink the picture instead,
/// so a far view of a large image never loops over millions of pixels per texel
pub const MOST_BOX_FACTOR: u32 = 16;
/// How long an explicit export waits for the device before it gives up
const EXPORT_WAIT: Duration = Duration::from_secs(10);

/// Draws resident material images as the 2D view shows them, on the device that holds them.
pub struct ImageDisplay {
    device: wgpu::Device,
    queue: wgpu::Queue,
    health: crate::DeviceHealth,
    pipeline: wgpu::ComputePipeline,
    /// Bound in place of the background image when there is none
    empty: wgpu::Buffer,
    background: Option<(ImageBacking, [u32; 2], wgpu::Buffer)>,
    picture: Option<Picture>,
}

impl ImageDisplay {
    /// The display of the device `device`; `None` when the device cannot write the picture from a compute pass.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, health: crate::DeviceHealth) -> Option<Self> {
        let limits = device.limits();
        if limits.max_storage_buffers_per_shader_stage < 2 || limits.max_storage_textures_per_shader_stage < 1 {
            return None;
        }

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("2D view picture"),
            source: wgpu::ShaderSource::Wgsl(include_str!("image_display/image_display.wgsl").into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("2D view picture"),
            layout: None,
            module: &module,
            entry_point: Some("display_picture"),
            compilation_options: Default::default(),
            cache: None,
        });
        let empty = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("2D view without background"),
            size: 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        Some(Self { device: device.clone(), queue: queue.clone(), health, pipeline, empty, background: None, picture: None })
    }

    /// `image` lives on this display's device, which still works, so it can be drawn without a host copy
    pub fn shows(&self, image: &MaterialImage) -> bool {
        self.health.is_ok() && resident_plane(image, &self.device).is_some()
    }

    /// Draws `image` as `settings` show it, mixed with `background` as `settings.background_mix` says, unless the held picture already
    /// shows exactly that. The work is submitted on the device's queue and nothing waits for it: the window's frame,
    /// submitted later on the same queue, samples the finished picture. `None` when the image is not resident on this
    /// device, the device failed, or the background does not fit a storage buffer.
    pub fn draw(&mut self, image: &MaterialImage, settings: DisplaySettings, background: Option<&Image>) -> Option<DisplayedPicture<'_>> {
        self.draw_resized(image, image.size, settings, background)
    }

    /// Composite at the displayed extent before reduction so a provisional
    /// small foreground never discards detail from a full-size background.
    pub fn draw_resized(
        &mut self,
        image: &MaterialImage,
        extent: [u32; 2],
        settings: DisplaySettings,
        background: Option<&Image>,
    ) -> Option<DisplayedPicture<'_>> {
        let (source, layout) = resident_plane(image, &self.device)?;
        if extent != image.size && extent.iter().zip(image.size).any(|(&display, source)| u64::from(display) * u64::from(source) > u64::from(u32::MAX) / 2) {
            return None;
        }

        let limits = self.device.limits();
        let factor = picture_factor(extent, settings.factor, limits.max_texture_dimension_2d)?;
        let size = extent.map(|side| side.div_ceil(factor));
        if !self.health.is_ok() || size.iter().any(|side| side.div_ceil(WORKGROUP_SIDE) > limits.max_compute_workgroups_per_dimension) {
            return None;
        }

        let settings = DisplaySettings { background_mix: background.map_or(0, |_| settings.background_mix.min(MIX_ONE)), ..settings };

        // At zero mix keep only an upload the slider can reuse
        if settings.background_mix == 0 && self.background.as_ref().is_some_and(|(held, ..)| background.is_none_or(|image| !held.matches(image))) {
            self.background = None;
        }

        let background = background.filter(|_| settings.background_mix > 0);
        if self.picture.as_ref().is_some_and(|picture| picture.extent == extent && picture.shows(image, &settings, background)) {
            let picture = self.picture.as_ref()?;
            return Some(DisplayedPicture { view: &picture.view, size: picture.size, factor: picture.factor, reallocated: false });
        }

        let (background_size, background_pixels) = match background {
            Some(background) => {
                let (size, buffer) = self.background_buffer(background)?;
                (size, buffer.clone())
            }
            None => ([0; 2], self.empty.clone()),
        };

        let flags = u32::from(settings.srgb)
            | (u32::from(settings.premultiplied) << 1)
            | (u32::from(settings.black_backdrop) << 2)
            | (settings.background_mix << MIX_SHIFT);
        let channel = settings.channel.filter(|channel| *channel < 4 && image.kind == craft_texture::Kind::Color).unwrap_or(4);
        let uniforms = [
            [image.size[0], image.size[1], layout, channel],
            [size[0], size[1], factor, flags],
            [background_size[0], background_size[1], extent[0], extent[1]],
        ];
        let params = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("2D view picture settings"),
            contents: bytemuck::cast_slice(&uniforms),
            usage: wgpu::BufferUsages::UNIFORM,
        });

        // Prior frames are already submitted, so same-size pictures can reuse their storage
        let reallocated = self.picture.as_ref().is_none_or(|picture| picture.size != size);
        let (texture, view) = match self.picture.take().filter(|_| !reallocated) {
            Some(picture) => (picture.texture, picture.view),
            None => {
                let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("2D view picture"),
                    size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: PICTURE_FORMAT,
                    usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                let view = texture.create_view(&Default::default());
                (texture, view)
            }
        };

        let bindings = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("2D view picture inputs"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: source.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: background_pixels.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&view) },
            ],
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut compute = encoder.begin_compute_pass(&Default::default());
            compute.set_pipeline(&self.pipeline);
            compute.set_bind_group(0, &bindings, &[]);
            compute.dispatch_workgroups(size[0].div_ceil(WORKGROUP_SIDE), size[1].div_ceil(WORKGROUP_SIDE), 1);
        }

        self.queue.submit([encoder.finish()]);

        let picture = self.picture.insert(Picture {
            plane: Arc::downgrade(&image.plane),
            settings,
            background: background.map(Image::backing),
            extent,
            size,
            factor,
            texture,
            view,
        });
        Some(DisplayedPicture { view: &picture.view, size: picture.size, factor: picture.factor, reallocated })
    }

    /// The display pixels of the background image in one storage buffer, uploaded again only for another image
    fn background_buffer(&mut self, background: &Image) -> Option<([u32; 2], &wgpu::Buffer)> {
        if !self.background.as_ref().is_some_and(|(held, ..)| held.matches(background)) {
            self.background = None;
            let limits = self.device.limits();
            let bytes = u64::from(background.width()) * u64::from(background.height()) * size_of::<[u8; 4]>() as u64;
            if bytes == 0 || bytes > crate::compute::ordinary_limit(&limits) {
                return None;
            }

            let pixels = background.to_rgba8_display();
            let buffer = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("2D view background"),
                contents: &pixels,
                usage: wgpu::BufferUsages::STORAGE,
            });
            self.background = Some((background.backing(), [background.width(), background.height()], buffer));
        }

        self.background.as_ref().map(|(_, size, buffer)| (*size, buffer))
    }

    /// Drops the picture and the background, as the view does when it shows nothing
    pub fn release(&mut self) {
        self.picture = None;
        self.background = None;
    }

    /// The held picture's premultiplied RGBA8 texels, read back for an explicit export or a test.
    pub fn read_rgba8(&self) -> Option<(Vec<u8>, [u32; 2])> {
        let picture = self.picture.as_ref()?;
        if !self.health.is_ok() {
            return None;
        }

        let size = picture.size;
        let row = size[0] * 4;
        let alignment = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let stride = row.div_ceil(alignment) * alignment;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("2D view picture readback"),
            size: u64::from(stride) * u64::from(size[1]),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            picture.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: None } },
            wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        );

        let submission = self.queue.submit([encoder.finish()]);
        crate::gpu_wait::map_read(&self.health, &self.device, submission, &buffer, EXPORT_WAIT, || false)?;

        let mapped = buffer.slice(..).get_mapped_range().ok()?;
        let texels = mapped.chunks_exact(stride as usize).flat_map(|bytes| bytes[..row as usize].iter().copied()).collect();
        Some((texels, size))
    }
}

/// Source pixels per picture texel for an image of `size` when `requested` texels are wanted: at most
/// [`MOST_BOX_FACTOR`], raised until both sides fit the device's `limit`. `None` only for an empty image or limit.
pub fn picture_factor(size: [u32; 2], requested: u32, limit: u32) -> Option<u32> {
    if size.contains(&0) || limit == 0 {
        return None;
    }

    let mut factor = requested.clamp(1, MOST_BOX_FACTOR);
    while size.iter().any(|side| side.div_ceil(factor) > limit) {
        factor = factor.checked_mul(2)?;
    }
    Some(factor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_wider_than_the_device_limit_is_reduced_on_the_device() {
        assert_eq!(picture_factor([4096, 2048], 1, 8192), Some(1), "a picture inside the limit keeps every pixel");
        for (size, requested, limit) in [([8192, 512], 1, 4096), ([8192, 8192], 3, 2048)] {
            let factor = picture_factor(size, requested, limit).unwrap();
            assert!(factor >= requested && size.iter().all(|side| side.div_ceil(factor) <= limit), "{size:?} at {factor}");
        }
        assert!(picture_factor([64, 64], 1000, 8192).is_some_and(|factor| factor <= MOST_BOX_FACTOR), "a far view does not average huge blocks");
        assert_eq!(picture_factor([0, 64], 1, 8192), None);
    }

    #[test]
    fn a_nan_gray_value_shows_black_as_on_the_host() {
        let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Ok(instance) = craft_gpu_device::native_instance() else { return };
        let Ok(opened) = craft_gpu_device::open(&instance, None, &craft_gpu_device::Preference::Auto, &craft_gpu_device::Request::default()) else {
            return;
        };

        if !opened.adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS) {
            return;
        }

        // The white pixel distinguishes NaN handling from a completely black picture
        let values = [f32::NAN, f32::from_bits(0xffc0_0001), f32::from_bits(0x7f80_0001), 1.0];
        let plane = crate::compute::material_device::gray_plane(&opened.device, &opened.queue, opened.health.clone(), [2, 2], &values);
        let image = MaterialImage::new([2, 2], craft_texture::Kind::Gray, materialcraft_core::OutputFormat::F32, plane, || None);
        let mut display = ImageDisplay::new(&opened.device, &opened.queue, opened.health.clone()).expect("a compute adapter writes storage textures");

        for srgb in [true, false] {
            let settings = DisplaySettings { channel: None, srgb, premultiplied: false, black_backdrop: false, background_mix: 0, factor: 1 };
            display.draw(&image, settings, None).expect("the plane is resident on this device");
            let (texels, _) = display.read_rgba8().expect("the picture reads back");
            let (pixels, _) = texels.as_chunks::<4>();
            assert_eq!(pixels[3], [255; 4], "srgb {srgb}: the white pixel");
            assert!(pixels[..3].iter().all(|pixel| *pixel == [0, 0, 0, 255]), "srgb {srgb}: {pixels:?}");

            let background = Image::filled(2, 2, craft_texture::Kind::Color, [1.0, 0.0, 0.0, 1.0]);
            let mixing = DisplaySettings { background_mix: MIX_ONE, ..settings };
            display.draw(&image, mixing, Some(&background)).unwrap();
            assert_eq!(display.read_rgba8().unwrap().0[..4], [255, 0, 0, 255]);
            assert!(display.background.is_some());

            display.draw(&image, mixing, None).unwrap();
            assert_eq!(display.read_rgba8().unwrap().0, texels, "removing the background restores the source even at full mix");
            assert!(display.background.is_none(), "the removed background's storage buffer is released");

            display.draw(&image, mixing, Some(&background)).unwrap();
            display.draw(&image, settings, Some(&background)).unwrap();
            assert!(display.background.is_some(), "sliding to zero keeps the same upload reusable");

            let replacement = Image::filled(2, 2, craft_texture::Kind::Color, [0.0, 1.0, 0.0, 1.0]);
            display.draw(&image, settings, Some(&replacement)).unwrap();

            assert!(display.background.is_none(), "a different image at zero mix releases the previous upload");
            assert_eq!(display.read_rgba8().unwrap().0, texels);
        }
    }
}

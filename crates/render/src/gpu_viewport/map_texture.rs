use std::sync::Arc;

use craft_texture::{Image, Kind};
use materialcraft_nodes::atomic::MaterialInput;
use wgpu::util::DeviceExt;

use super::{RenderError, WORKGROUP_SIDE, map_kind::MapKind, missing_map::MissingMap, source::Source};
use crate::compute::material_device::resident_plane;

pub(super) const MAP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
// Must match LUMINANCE in convert.wgsl
const LUMINANCE: [f32; 3] = [0.2126, 0.7152, 0.0722];

// Hard cutouts add a full-precision mask, with four channels only for color opacity.
// Queue writes and the scalar unpack keep their staging data until the frame is submitted
pub(super) fn fits(missing: impl Iterator<Item = MissingMap>, available: impl FnOnce() -> u64) -> bool {
    const STANDARD_MAP_BYTES: u64 = 4096 * 4096 * MapKind::Color.texel_bytes();

    // One standard map uploaded from the host: its texture plus a staging copy with 256-byte-aligned rows
    const STANDARD_UPLOAD_BYTES: u64 = 2 * STANDARD_MAP_BYTES;
    let mut largest = 0;
    let mut working = 0_u64;
    for map in missing {
        let [width, height] = map.size;
        let row = u64::from(width) * map.kind.texel_bytes();
        let bytes = row.saturating_mul(u64::from(height));
        if map.allocate {
            largest = largest.max(bytes);
            working = working.saturating_add(bytes);
        }
        if map.staged() {
            let staging = row.next_multiple_of(u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)).saturating_mul(u64::from(height));
            working = working.saturating_add(staging);
        }
    }

    // Several standard maps together can still exceed what a single one needs
    largest <= STANDARD_MAP_BYTES && working <= STANDARD_UPLOAD_BYTES || working <= available()
}

// The first reading is queried asynchronously. Its absence is not a refusal of the map set
pub(super) fn admit(
    missing: impl Iterator<Item = MissingMap>,
    memory: impl FnOnce() -> Option<(u64, u64)>,
    reserved: impl FnOnce() -> Option<u64>,
) -> Result<(), RenderError> {
    let mut pending = false;
    let fits = fits(missing, || {
        let reserved = reserved();
        let memory = memory();
        pending = memory.is_none();
        crate::compute::headroom(memory, reserved)
    });
    match (fits, pending) {
        (true, _) => Ok(()),
        (false, true) => Err(RenderError::MemoryPending),
        (false, false) => Err(RenderError::Unsupported),
    }
}

pub(super) struct MapTexture {
    source: Source,
    size: [u32; 2],
    kind: Kind,
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
}

impl MapTexture {
    pub fn matches(&self, input: MaterialInput<'_>) -> bool {
        self.size == input.size()
            && self.kind == input.kind()
            && match (&self.source, input) {
                (Source::Host(owner), MaterialInput::Host(image)) => owner.matches(image),
                (Source::Device(owner), MaterialInput::Device(image)) => owner.ptr_eq(&Arc::downgrade(&image.plane)),
                _ => false,
            }
    }

    /// Decide before memory admission, including when a mask changes between gray and color.
    pub fn reusable_for(self, index: usize, input: MaterialInput<'_>) -> Option<wgpu::Texture> {
        (self.size == input.size() && self.texture.format() == MapKind::for_slot(index, input.kind()).format()).then_some(self.texture)
    }

    /// Encode device conversions here. The caller uploads host maps once all channels are ready.
    pub fn new(
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::ComputePipeline,
        input: MaterialInput<'_>,
        slot: MapKind,
        reuse: Option<wgpu::Texture>,
    ) -> Option<Self> {
        let size = input.size();
        let kind = input.kind();
        let limit = device.limits().max_texture_dimension_2d;
        if size.into_iter().any(|side| side == 0 || side > limit) {
            return None;
        }

        // A refilled texture is already initialized, so wgpu does not clear it before the unpack writes it again
        let texture = reuse.unwrap_or_else(|| map_texture(device, size, slot));
        let view = texture.create_view(&Default::default());
        let source = match input {
            MaterialInput::Device(image) => Source::Device(Arc::downgrade(&image.plane)),
            MaterialInput::Host(image) => Source::Host(image.backing()),
        };

        let map = Self { source, size, kind, texture, view };
        if let MaterialInput::Device(image) = input {
            let (pixels, layout) = resident_plane(image, device)?;
            unpack(device, encoder, pipeline, pixels, layout, &map, slot)?;
        }
        Some(map)
    }
}

fn unpack(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::ComputePipeline,
    pixels: &wgpu::Buffer,
    layout: u32,
    map: &MapTexture,
    slot: MapKind,
) -> Option<()> {
    let size = map.size;
    let scalar = slot == MapKind::Scalar;

    // R16Float is not storage-writable on every adapter: scalar maps are packed two halves per word and copied in
    let row_bytes = (size[0] * MapKind::Scalar.texel_bytes() as u32).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let staging = if scalar {
        let bytes = u64::from(row_bytes) * u64::from(size[1]);
        let limits = device.limits();
        if bytes > limits.max_storage_buffer_binding_size.min(limits.max_buffer_size) {
            return None;
        }

        Some(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Viewport scalar map staging"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        }))
    } else {
        None
    };
    let words_per_row = row_bytes / size_of::<u32>() as u32;
    let output_info = if scalar { words_per_row } else { u32::from(slot == MapKind::BaseAlpha) };
    let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Viewport material map layout"),
        contents: bytemuck::cast_slice(&[size[0], size[1], layout, output_info]),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let output = match &staging {
        Some(staging) => wgpu::BindGroupEntry { binding: 3, resource: staging.as_entire_binding() },
        None => {
            let binding = match slot {
                MapKind::Color => 2,
                MapKind::ColorOpacity => 5,
                _ => 4,
            };
            wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(&map.view) }
        }
    };
    let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Viewport material map"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: pixels.as_entire_binding() },
            output,
        ],
    });

    // A scalar invocation writes one word: two neighbouring texels of a padded row
    let columns = if scalar { words_per_row } else { size[0] };
    {
        let mut compute = encoder.begin_compute_pass(&Default::default());
        compute.set_pipeline(pipeline);
        compute.set_bind_group(0, &bindings, &[]);
        compute.dispatch_workgroups(columns.div_ceil(WORKGROUP_SIDE), size[1].div_ceil(WORKGROUP_SIDE), 1);
    }

    // Copying whole rows marks the texture initialized, so wgpu adds no clear before it
    if let Some(staging) = &staging {
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: staging,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row_bytes), rows_per_image: None },
            },
            map.texture.as_image_copy(),
            extent(size),
        );
    }
    Some(())
}

pub(super) fn texture(device: &wgpu::Device, size: [u32; 2], mips: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Viewport source texture"),
        size: extent(size),
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: MAP_FORMAT,
        usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
    })
}

fn map_texture(device: &wgpu::Device, size: [u32; 2], slot: MapKind) -> wgpu::Texture {
    if slot == MapKind::Color {
        return texture(device, size, 1);
    }

    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Viewport source texture"),
        size: extent(size),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: slot.format(),
        usage: wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::TEXTURE_BINDING
            | if slot == MapKind::Scalar { wgpu::TextureUsages::empty() } else { wgpu::TextureUsages::STORAGE_BINDING },
        view_formats: &[],
    })
}

pub(super) fn extent([width, height]: [u32; 2]) -> wgpu::Extent3d {
    wgpu::Extent3d { width, height, depth_or_array_layers: 1 }
}

pub(super) fn half(sample: f32) -> u16 {
    let limit = half::f16::MAX.to_f32();
    half::f16::from_f32(sample.clamp(-limit, limit)).to_bits()
}

pub(super) fn upload_environment(queue: &wgpu::Queue, texture: &wgpu::Texture, mip: u32, image: &crate::ibl::EnvImage) {
    let mut row = 0;
    let mut pixels = Vec::new();
    for rows in image.data.chunks((image.width * ROWS_PER_UPLOAD) as usize) {
        pixels.clear();
        pixels.extend(rows.iter().flat_map(|rgb| [rgb[0], rgb[1], rgb[2], 1.0].map(half)));
        let height = rows.len() as u32 / image.width;
        upload(queue, texture, mip, row, [image.width, height], &pixels);
        row += height;
    }
}

const ROWS_PER_UPLOAD: u32 = 32;

pub(super) fn upload_host(queue: &wgpu::Queue, texture: &wgpu::Texture, image: &Image, slot: MapKind) {
    // Stream small row groups without expanding the whole packed source on the host
    let width = image.width();
    let channels = image.kind().channels();
    let mut row = 0;
    let group_samples = (width * ROWS_PER_UPLOAD) as usize * slot.texel_bytes() as usize / size_of::<u16>();
    let mut pixels = Vec::with_capacity(group_samples);
    image.visit_float_samples(|samples| {
        for p in samples.chunks_exact(channels) {
            match slot {
                MapKind::BaseAlpha => pixels.extend(bytemuck::cast::<f32, [u16; 2]>(p[3])),
                MapKind::Opacity | MapKind::ColorOpacity => pixels.extend_from_slice(bytemuck::cast_slice(p)),
                MapKind::Scalar => {
                    let value = if channels == 1 { p[0] } else { p[0] * LUMINANCE[0] + p[1] * LUMINANCE[1] + p[2] * LUMINANCE[2] };
                    pixels.push(half(value));
                }
                MapKind::Color if channels == 1 => {
                    let gray = half(p[0]);
                    pixels.extend_from_slice(&[gray, gray, gray, half(1.0)]);
                }
                MapKind::Color => pixels.extend(p.iter().copied().map(half)),
            }
            if pixels.len() == group_samples {
                upload(queue, texture, 0, row, [width, ROWS_PER_UPLOAD], &pixels);
                row += ROWS_PER_UPLOAD;
                pixels.clear();
            }
        }
    });
    if row < image.height() {
        upload(queue, texture, 0, row, [width, image.height() - row], &pixels);
    }
}

/// `pixels` holds whole rows of `size` in 16-bit words, including two words per full-precision channel.
pub(super) fn upload(queue: &wgpu::Queue, texture: &wgpu::Texture, mip_level: u32, y: u32, size: [u32; 2], pixels: &[u16]) {
    let bytes_per_row = (pixels.len() / size[1] as usize * size_of::<u16>()) as u32;
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture, mip_level, origin: wgpu::Origin3d { x: 0, y, z: 0 }, aspect: wgpu::TextureAspect::All },
        bytemuck::cast_slice(pixels),
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes_per_row), rows_per_image: None },
        extent(size),
    );
}

#[cfg(test)]
fn color(size: [u32; 2], host: bool) -> MissingMap {
    MissingMap { size, kind: MapKind::Color, allocate: true, host }
}

#[test]
fn large_maps_charge_every_new_texture_and_the_host_uploads_together() {
    let device = color([8192; 2], false);
    let host = color([8192; 2], true);
    let room_for_two = || 1 << 30;

    assert!(fits([device, device].into_iter(), room_for_two));
    assert!(fits([host].into_iter(), room_for_two));
    assert!(!fits([device, host].into_iter(), room_for_two));
    assert!(!fits([device].into_iter(), || 0));
    assert!(fits([color([2048; 2], true)].into_iter(), || 0));
    assert!(fits(std::iter::empty(), || 0));
}

#[test]
fn standard_maps_together_are_charged_against_the_reading() {
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;
    let two_4k_uploads = || [color([4096; 2], true), color([4096; 2], true)].into_iter();
    let asked = std::cell::Cell::new(0);
    let low = || {
        asked.set(asked.get() + 1);
        256 * MIB
    };

    assert!(!fits(two_4k_uploads(), low));
    assert_eq!(asked.get(), 1, "the batch consults the headroom");

    let reserved = || Some(0);
    let sampled = std::cell::Cell::new(false);
    let sufficient = || {
        sampled.set(true);
        Some((32 * GIB, 16 * GIB))
    };
    assert_eq!(admit(two_4k_uploads(), sufficient, reserved), Ok(()));
    assert!(sampled.get());
    assert_eq!(admit(two_4k_uploads(), || Some((32 * GIB, GIB)), reserved), Err(RenderError::Unsupported));
    assert_eq!(admit(two_4k_uploads(), || None, reserved), Err(RenderError::MemoryPending));

    asked.set(0);
    assert!(fits([color([2048; 2], true)].into_iter(), low));
    assert!(fits([color([4096; 2], true)].into_iter(), low));
    assert_eq!(asked.get(), 0, "a single standard map keeps the fast path");
}

#[test]
fn a_large_set_waits_for_its_first_reading_and_is_refused_only_on_a_confirmed_shortfall() {
    const GIB: u64 = 1 << 30;
    let large = || [color([8192; 2], true)].into_iter();
    let reserved = || Some(0);

    assert_eq!(admit(large(), || None, reserved), Err(RenderError::MemoryPending));
    assert_eq!(admit(large(), || Some((32 * GIB, 16 * GIB)), reserved), Ok(()));
    assert_eq!(admit(large(), || Some((32 * GIB, GIB)), reserved), Err(RenderError::Unsupported));

    // A standard map set never needs a reading
    let sampled = std::cell::Cell::new(false);
    let memory = || {
        sampled.set(true);
        None
    };
    assert_eq!(admit([color([2048; 2], true)].into_iter(), memory, reserved), Ok(()));
    assert!(!sampled.get());
}

#[test]
fn scalar_maps_and_refilled_textures_are_charged_only_what_they_add() {
    let scalar = MissingMap { size: [8192; 2], kind: MapKind::Scalar, allocate: true, host: false };
    let refill = |host| MissingMap { allocate: false, ..color([8192; 2], host) };

    // An 8K scalar map with its packed staging takes what one standard host-uploaded color map takes
    assert!(fits([scalar].into_iter(), || 0));
    let mask = MissingMap { kind: MapKind::Opacity, ..scalar };
    assert!(!fits([MissingMap { host: true, ..mask }].into_iter(), || 0), "the uploaded cutout needs both a full-precision texture and staging");
    assert!(fits([MissingMap { allocate: false, ..mask }].into_iter(), || 0), "device masks refill in place");
    let small = MissingMap { size: [4096; 2], host: true, ..mask };
    assert!(fits([small].into_iter(), || 0));
    assert!(!fits([MissingMap { kind: MapKind::ColorOpacity, ..small }].into_iter(), || 0), "RGB cutouts keep their channels");
    assert!(!fits([color([8192; 2], false)].into_iter(), || 0));
    assert!(fits([refill(false)].into_iter(), || 0), "a refilled device map allocates nothing");
    assert!(!fits([refill(true)].into_iter(), || 0), "a refilled host map still stages its upload");
}

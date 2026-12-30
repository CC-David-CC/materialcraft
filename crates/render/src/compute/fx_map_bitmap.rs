//! FX-Map inputs share a logical atlas even when the original plane is bound separately.
use super::mip_chain::MipChain;
use super::{buffer_plane::BufferPlane, fx_map_device::precision, fx_map_float_plane::FxMapFloatPlane, fx_map_pipelines::FxMapPipelines, maximum_level};
use craft_texture::Kind;
use materialcraft_core::OutputFormat;
use materialcraft_nodes::{
    atomic::{BlurExecution, MaterialInput},
    pattern::{TILE_SIDE, next_filter_size},
};
use wgpu::{BufferUsages as Usage, util::DeviceExt};

pub(super) type MipCache = super::input_cache::InputCache<(Kind, OutputFormat, bool), MipChain>;

fn flags(kind: Kind, integer: bool, format: OutputFormat) -> u32 {
    let format = match format {
        OutputFormat::F32 => 0,
        OutputFormat::F16 => 1,
        OutputFormat::U8 => 2,
        _ => 3,
    };
    kind.channels() as u32 | (u32::from(integer) << 3) | (format << 4)
}

pub(super) fn direct_input(device: &wgpu::Device, input: MaterialInput<'_>) -> Option<(wgpu::Buffer, u64, u64)> {
    match input {
        MaterialInput::Host(image) => Some((super::upload_plane(device, "FX-Map input", image)?, super::plane_bytes(image) as u64, 0)),
        MaterialInput::Device(image) => {
            let storage = image
                .plane
                .as_any()
                .downcast_ref::<FxMapFloatPlane>()
                .map(|plane| &plane.stored)
                .or_else(|| (image.kind == Kind::Gray).then_some(&image.plane))?;
            let plane = storage.as_any().downcast_ref::<BufferPlane>()?;
            (&plane.device == device && plane.health.fault().is_none()).then(|| (plane.buffer.clone(), 0, plane.buffer.size()))
        }
    }
}

#[derive(Default)]
pub(super) struct InputLevels {
    pub words: u32,
    pub reductions: Vec<Reduction>,
}

pub(super) struct Reduction {
    source: [u32; 4],
    pub destination: [u32; 4],
    maximum: u32,
    pub background: bool,
}

impl InputLevels {
    fn reserve(&mut self, size: [u32; 2], kind: Kind, integer: bool, format: OutputFormat) -> Option<[u32; 4]> {
        let [w, h] = size;
        let offset = self.words;
        self.words = offset.checked_add(w.checked_mul(h)?.checked_mul(kind.channels() as u32)?)?;
        Some([offset, w, h, flags(kind, integer, format)])
    }

    pub fn add(
        &mut self,
        input: MaterialInput<'_>,
        format: OutputFormat,
        resize: Option<([u32; 2], OutputFormat)>,
        mipmaps: bool,
        max_groups: u32,
    ) -> Option<[u32; 4]> {
        let integer = match input {
            MaterialInput::Host(image) => image.integer_sampling(),
            MaterialInput::Device(image) => maximum_level(image.format).is_some(),
        };
        let [w, h] = input.size();
        if w == 0 || h == 0 {
            return None;
        }
        let base = self.reserve([w, h], input.kind(), integer, format)?;
        let mut source = base;
        let mut current = (w, h);
        let ([tw, th], output) = resize.unwrap_or(([1, 1], format));
        while (resize.is_some() || mipmaps) && current != (tw, th) {
            let next = if resize.is_some() { next_filter_size(current, (tw, th)) } else { (current.0.div_ceil(2), current.1.div_ceil(2)) };
            if next == current || next.0.max(next.1).div_ceil(TILE_SIDE) > max_groups {
                return None;
            }
            let destination = self.reserve([next.0, next.1], input.kind(), maximum_level(output).is_some(), output)?;
            self.reductions.push(Reduction { source, destination, maximum: precision(output), background: resize.is_some() });
            source = destination;
            current = next;
        }
        Some(if resize.is_some() { source } else { base })
    }
}

impl Reduction {
    pub fn encode(
        self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &FxMapPipelines,
        normalized: &wgpu::Buffer,
        atlas: &wgpu::Buffer,
        (target, start): (&wgpu::Buffer, u32),
        tiling: [bool; 2],
    ) -> u64 {
        let Self { mut source, mut destination, maximum, background } = self;
        let external = source[0] < start;
        if !external {
            source[0] -= start;
        }
        destination[0] -= start;
        let tiling = if background { u32::from(tiling[0]) | (u32::from(tiling[1]) << 1) } else { 0 };
        let params = [source, destination, [maximum, u32::from(background), tiling, u32::from(external)]];
        let settings = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("FX-Map input filtering"),
            contents: bytemuck::bytes_of(&params),
            usage: Usage::UNIFORM,
        });
        // In-place reductions cannot also bind their writable atlas for read-only access.
        let base = if external { atlas } else { normalized };
        let reduce = pipelines.reduce(device);
        let buffers = [&settings, base, target, normalized];
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("FX-Map input filtering"),
            layout: &reduce.get_bind_group_layout(0),
            entries: &std::array::from_fn::<_, 4, _>(|slot| wgpu::BindGroupEntry { binding: slot as u32, resource: buffers[slot].as_entire_binding() }),
        });
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(reduce);
        pass.set_bind_group(0, &bindings, &[]);
        pass.dispatch_workgroups(destination[1].div_ceil(TILE_SIDE), destination[2].div_ceil(TILE_SIDE), 1);
        settings.size()
    }
}

pub(super) fn bitmap_levels(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    pipelines: &FxMapPipelines,
    normalized: &wgpu::Buffer,
    input: MaterialInput<'_>,
    format: OutputFormat,
    mipmaps: bool,
    stats: &mut BlurExecution,
) -> Option<MipChain> {
    if input.kind() != Kind::Gray {
        return None;
    }
    let limits = device.limits();
    let limit = limits.max_buffer_size.min(limits.max_storage_buffer_binding_size);
    let mut levels = InputLevels::default();
    let descriptor = levels.add(input, format, None, mipmaps, limits.max_compute_workgroups_per_dimension)?;
    let split = descriptor[1] * descriptor[2];
    let mip_bytes = u64::from(levels.words - split) * 4;
    if u64::from(split) * 4 > limit || mip_bytes > limit {
        return None;
    }
    let (base, uploaded, reused) = direct_input(device, input)?;
    if base.size() != u64::from(split) * 4 {
        return None;
    }
    stats.input_upload_bytes += uploaded;
    stats.reused_input_bytes += reused;
    if mip_bytes == 0 {
        return Some(MipChain { original: base.clone(), mips: base, descriptor });
    }
    let mips = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("FX-Map bitmap mipmaps"),
        size: mip_bytes,
        usage: Usage::STORAGE,
        mapped_at_creation: false,
    });
    for level in levels.reductions {
        stats.input_upload_bytes += level.encode(device, encoder, pipelines, normalized, &base, (&mips, split), [false; 2]);
        stats.dispatches += 1;
    }
    Some(MipChain { original: base, mips, descriptor })
}

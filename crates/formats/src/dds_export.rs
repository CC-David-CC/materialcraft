use craft_texture::{Image, Kind, Limits, linear_to_srgb};
use dds::{Channels, ColorFormat, DataLayout, DataRegion, Encoder, Format, ImageView, Precision, header::Header};
use materialcraft_core::{Node, OutputFormat, Value};

use crate::{FormatError, Result};

/// One DDS texture, including the storage and mip count chosen on its output node.
pub struct DdsExport<'a> {
    image: &'a Image,
    format: Format,
    levels: u32,
}

impl<'a> DdsExport<'a> {
    /// The default follows the cooked channels and precision, including half floats.
    pub fn new(image: &'a Image, precision: OutputFormat) -> Self {
        let format = match (image.kind(), precision) {
            (Kind::Gray, OutputFormat::U8) => Format::R8_UNORM,
            (Kind::Color, OutputFormat::U8) => Format::R8G8B8A8_UNORM,
            (Kind::Gray, OutputFormat::U16 | OutputFormat::Inherit) => Format::R16_UNORM,
            (Kind::Color, OutputFormat::U16 | OutputFormat::Inherit) => Format::R16G16B16A16_UNORM,
            (Kind::Gray, OutputFormat::F16) => Format::R16_FLOAT,
            (Kind::Color, OutputFormat::F16) => Format::R16G16B16A16_FLOAT,
            (Kind::Gray, OutputFormat::F32) => Format::R32_FLOAT,
            (Kind::Color, OutputFormat::F32) => Format::R32G32B32A32_FLOAT,
        };
        Self { image, format, levels: 0 }
    }

    /// Output parameters are menu positions. The SBS codec handles their file codes separately.
    pub fn with_output(mut self, node: &Node) -> Result<Self> {
        let position = |name: &str| match node.params.get(name) {
            None => Ok(0),
            Some(Value::Enum(value)) => Ok(*value),
            Some(value) => value.as_i32().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| error(format!("invalid {name}"))),
        };
        self.format = match position("export_format")? {
            0 => self.format,
            1 => Format::R8G8B8A8_UNORM,
            2 => Format::R8_UNORM,
            3 => Format::R16G16B16A16_UNORM,
            4 => Format::R16_UNORM,
            5 => Format::BC1_UNORM,
            6 => Format::BC2_UNORM_PREMULTIPLIED_ALPHA,
            7 => Format::BC2_UNORM,
            8 => Format::BC3_UNORM_PREMULTIPLIED_ALPHA,
            9 => Format::BC3_UNORM,
            10 => Format::R16G16B16A16_FLOAT,
            11 => Format::R16_FLOAT,
            12 => Format::R32G32B32A32_FLOAT,
            13 => Format::R32_FLOAT,
            other => return Err(error(format!("unknown export format {other}"))),
        };
        self.levels = position("mipmaps")?;
        if self.levels as usize >= materialcraft_nodes::atomic::MIPMAPS.len() {
            return Err(error(format!("unknown mipmap count {}", self.levels)));
        }

        Ok(self)
    }

    pub fn is_float(&self) -> bool {
        self.format.precision() == Precision::F32
    }

    /// Keep linear samples when the requested format has no sRGB declaration.
    pub fn encode(&self, srgb: bool) -> Result<Vec<u8>> {
        let mut header = Header::new_image(self.image.width(), self.image.height(), self.format).with_mipmaps();
        if self.levels > 0 && self.levels < header.mipmap_count().get() {
            header = header.with_mipmap_count(self.levels);
        }
        if srgb && let Header::Dx10(data) = &mut header {
            data.dxgi_format = data.dxgi_format.to_srgb();
        }
        let srgb = header.is_srgb();

        // Only convert to grayscale here. The encoder can replicate gray into RGB without an extra color plane
        let kind = if self.format.channels() == Channels::Grayscale { Kind::Gray } else { self.image.kind() };
        let color = if kind == Kind::Gray { ColorFormat::GRAYSCALE_F32 } else { ColorFormat::RGBA_F32 };
        let limits = Limits::default();
        let mut level = self.image.try_to_kind(kind, &limits).map_err(error)?;

        // Reserve exactly once so a full float mip chain does not double the allocation at the last level
        let layout = DataLayout::from_header_with(&header, self.format.into()).map_err(error)?;
        let length = usize::try_from(layout.data_len()).map_err(error)?;
        let capacity = length.checked_add(Header::MAGIC.len() + header.byte_len()).ok_or_else(|| error("texture is too large"))?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(capacity).map_err(error)?;
        let mut encoder = Encoder::new(&mut bytes, self.format, &header).map_err(error)?;

        // Filter in linear light before applying the transfer to each level
        while let Some(surface) = encoder.surface_info() {
            let size = surface.size();
            level = level.try_resize(size.width, size.height, false, &limits).map_err(error)?;
            let encoded;
            let pixels = if srgb {
                encoded = level.try_map(kind, &limits, |[r, g, b, a]| [linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(b), a]).map_err(error)?;
                &encoded
            } else {
                &level
            };
            let view =
                ImageView::new(bytemuck::cast_slice(pixels.data()), size, color).ok_or_else(|| error("pixel count does not match surface dimensions"))?;
            encoder.write_surface(view).map_err(error)?;
        }
        encoder.finish().map_err(error)?;
        Ok(bytes)
    }
}

fn error(problem: impl std::fmt::Display) -> FormatError {
    FormatError::Image(format!("DDS export failed: {problem}"))
}

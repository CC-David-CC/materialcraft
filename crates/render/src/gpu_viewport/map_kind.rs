use super::{BASE_CUTOUT, OPACITY_CUTOUT, SCALAR_CHANNELS, map_texture};
use craft_texture::Kind;

/// Color opacity stays in RGB through interpolation, unlike ordinary scalar maps.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MapKind {
    Color,
    Scalar,
    BaseAlpha,
    Opacity,
    ColorOpacity,
}

impl MapKind {
    pub(super) fn for_slot(slot: usize, source: Kind) -> Self {
        match slot {
            BASE_CUTOUT => Self::BaseAlpha,
            OPACITY_CUTOUT if source == Kind::Color => Self::ColorOpacity,
            OPACITY_CUTOUT => Self::Opacity,
            _ if SCALAR_CHANNELS.contains(&slot) => Self::Scalar,
            _ => Self::Color,
        }
    }

    pub(super) fn format(self) -> wgpu::TextureFormat {
        match self {
            Self::Color => map_texture::MAP_FORMAT,
            Self::Scalar => wgpu::TextureFormat::R16Float,
            Self::BaseAlpha | Self::Opacity => wgpu::TextureFormat::R32Float,
            Self::ColorOpacity => wgpu::TextureFormat::Rgba32Float,
        }
    }

    pub(super) const fn texel_bytes(self) -> u64 {
        match self {
            Self::Color => size_of::<[u16; 4]>() as u64,
            Self::Scalar => size_of::<u16>() as u64,
            Self::BaseAlpha | Self::Opacity => size_of::<f32>() as u64,
            Self::ColorOpacity => size_of::<[f32; 4]>() as u64,
        }
    }
}

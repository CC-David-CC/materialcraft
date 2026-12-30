use super::{Look, Maps, Settings};
use materialcraft_core::MaterialChannel;
use materialcraft_geom::glam::{Vec2, Vec3};

/// Reuse vacant viewport bindings without changing their storage format or
/// requiring texture arrays. More maps than fit use the complete CPU path.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct LayerMaps {
    channels: [Option<MaterialChannel>; 10],
}

impl LayerMaps {
    /// Six R16F and four RGBA16F textures, in the viewport's binding order.
    pub const SCALAR: [usize; 6] = [2, 3, 4, 6, 7, 8];

    pub fn pack(occupied: [bool; 10], extra: impl IntoIterator<Item = MaterialChannel>) -> Option<Self> {
        let mut layout = Self::default();
        for channel in extra {
            let index = (0..occupied.len()).find(|&i| !occupied[i] && layout.channels[i].is_none() && Self::SCALAR.contains(&i) == channel.is_scalar())?;
            layout.channels[index] = Some(channel);
        }
        Some(layout)
    }

    pub fn at(self, index: usize) -> Option<MaterialChannel> {
        self.channels.get(index).copied().flatten()
    }
}

impl Settings {
    /// A single image can feed several slots, each with its own shader and switches.
    pub fn uses_layer(&self, channel: MaterialChannel) -> bool {
        !self.alpha_view
            && self.diagnostic == materialcraft_geom::view::DiagnosticMode::None
            && std::iter::once(&self.look).chain(self.materials.assigned()).any(|look| look.uses_layer(channel))
    }
}

impl Maps {
    /// The cook supplies linear-light RGB, raw vectors and scalar data. Scalar
    /// channels read luminance from a color image or the extracted component.
    pub(super) fn sample_layers(&self, mut look: Look, uv: Vec2) -> Look {
        use MaterialChannel::*;
        for &(channel, ref image) in &self.layers {
            if !look.uses_layer(channel) {
                continue;
            }
            let rgb = || {
                let [r, g, b, _] = image.sample(uv.x, uv.y, true);
                Vec3::new(r, g, b).clamp(Vec3::ZERO, Vec3::ONE)
            };
            let scalar = || image.sample_gray(uv.x, uv.y, true);
            match channel {
                BaseWeight => look.base_weight = scalar().clamp(0.0, 1.0),
                Specular => look.glossy_specular = rgb(),
                Glossiness => look.glossiness = scalar().clamp(0.0, 1.0),
                SpecularLevel => look.specular_level = scalar().clamp(0.0, 1.0),
                SpecularWeight => look.specular_weight = scalar().clamp(0.0, 1.0),
                SpecularEdgeColor => look.edge_color = rgb(),
                AnisotropyLevel => look.anisotropy = scalar().clamp(0.0, 1.0),
                AnisotropyAngle => look.anisotropy_angle = scalar().clamp(0.0, 1.0),
                Tangent => look.tangent = rgb(),
                CoatTangent => look.coat_tangent = rgb(),
                Ior => look.ior = scalar().clamp(1.0, 3.0),
                ScatteringDistance => look.subsurface_radius = scalar().clamp(0.0, 10.0),
                ScatteringDistanceScale => look.subsurface_tint = rgb(),
                Transmissive => look.transmission_weight = scalar().clamp(0.0, 1.0),
                AbsorptionColor => look.absorption_color = rgb(),
                TransmissionColor => look.transmission_color = rgb(),
                DiffuseRoughness => look.diffuse_roughness = scalar().clamp(0.0, 1.0),
                ThinFilm => look.thin_film_weight = scalar().clamp(0.0, 1.0),
                ThinFilmThickness => look.thin_film_thickness = scalar().clamp(0.0, 1.0),
                ThinFilmIor => look.thin_film_ior = scalar().clamp(1.0, 3.0),
                AbsorptionDistance => look.transmission_depth = scalar().clamp(0.0, 10.0),
                TransmissionScatter => look.transmission_scatter = rgb(),
                TransmissionScatterAnisotropy => look.transmission_scatter_anisotropy = scalar().clamp(-1.0, 1.0),
                TransmissionDispersionScale => look.dispersion_scale = scalar().clamp(0.0, 1.0),
                TransmissionDispersionAbbeNumber => look.dispersion_abbe = scalar().clamp(9.0, 91.0),
                CoatOpacity => look.coat_weight = scalar().clamp(0.0, 1.0),
                CoatColor => look.coat_color = rgb(),
                CoatRoughness => look.coat_roughness = scalar().clamp(0.0, 1.0),
                CoatSpecularLevel => look.coat_specular_level = scalar().clamp(0.0, 1.0),
                CoatNormal => look.coat_normal = rgb(),
                CoatIor => look.coat_ior = scalar().clamp(1.0, 3.0),
                SheenOpacity => look.fuzz_weight = scalar().clamp(0.0, 1.0),
                SheenColor => look.fuzz_color = rgb(),
                SheenRoughness => look.fuzz_roughness = scalar().clamp(0.0, 1.0),
                CoatAnisotropy => look.coat_anisotropy = scalar().clamp(0.0, 1.0),
                SpecularColor => look.specular_color = rgb(),
                _ => {}
            }
        }
        look
    }
}

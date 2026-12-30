use materialcraft_geom::glam::{Vec2, Vec3};

/// The tangent texture stores the cosine and sine of the rotation in red and green.
/// The extra rotation is in turns, relative to the sampled direction.
pub(super) fn orient_bitangent(tangent: Vec3, bitangent: Vec3, encoded: Vec3, turns: f32) -> Vec3 {
    let xy = encoded.truncate() * 2.0 - Vec2::ONE;
    // An 8-bit texture cannot encode 0.5 exactly. Treat a centered texel as neutral.
    let mut axis = if xy.length_squared() > 1e-4 { xy.normalize() } else { Vec2::X };
    if turns != 0.0 {
        let (sin, cos) = (turns * std::f32::consts::TAU).sin_cos();
        axis = Vec2::new(axis.x * cos - axis.y * sin, axis.x * sin + axis.y * cos);
    }
    bitangent * axis.x + tangent * axis.y
}

pub(super) struct SpecularLobe {
    pub(super) normal: Vec3,
    pub(super) bitangent: Vec3,
    pub(super) roughness: f32,
    pub(super) anisotropy: f32,
}

impl SpecularLobe {
    /// An anisotropic GGX distribution stretches the two axes by reciprocal factors
    /// so the product of their roughnesses stays constant.
    pub(super) fn distribution(&self, half: Vec3) -> f32 {
        let ndh = self.normal.dot(half).max(0.0);
        let a2 = (self.roughness * self.roughness).powi(2).max(1e-4);
        let mut denominator = ndh * ndh * (a2 - 1.0) + 1.0;
        if self.anisotropy > 0.0
            && let Some(tangent) = self.bitangent.cross(self.normal).try_normalize()
        {
            let aspect_squared = 1.0 - 0.9 * self.anisotropy;
            let x = tangent.dot(half);
            let y = self.normal.cross(tangent).dot(half);
            denominator = x * x * aspect_squared + y * y / aspect_squared + ndh * ndh * a2;
        }
        a2 / (std::f32::consts::PI * denominator.max(1e-6).powi(2))
    }
}

/// The surface at a ray's hit, ready for a shading model
pub(super) struct Surface {
    /// Shading normal, toward the viewer
    pub(super) n: Vec3,
    /// Toward the viewer
    pub(super) v: Vec3,
    pub(super) bitangent: Vec3,
    pub(super) coat_bitangent: Vec3,
    /// A point just off the true surface, for rays that start on it
    pub(super) p: Vec3,
    /// The true surface's normal, toward the viewer
    pub(super) face: Vec3,
    pub(super) coat_n: Vec3,
    pub(super) base: Vec3,
    pub(super) rough: f32,
    pub(super) metal: f32,
    pub(super) ao: f32,
    /// Subsurface weight and color at the hit: the material's values, or its scattering outputs
    pub(super) scattering: f32,
    pub(super) scattering_color: Vec3,
}

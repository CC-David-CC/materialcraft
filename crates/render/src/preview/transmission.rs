//! Single scattering and dispersive environment refraction for the preview's unit slab.
//! Medium coefficients and Cauchy indices follow the translucent base in
//! [OpenPBR Surface 1.1.2](https://academysoftwarefoundation.github.io/OpenPBR/).

use super::{Lighting, Look, Px, Settings, Surface, Vec3, ibl, reflectance, rotate_y};

/// The three Henyey-Greenstein bands available in the environment's irradiance.
/// Undo its Lambert convolution before applying phase moments 1, g and g².
fn sky_scatter(light: &Lighting, forward: Vec3, g: f32) -> Vec3 {
    let mut radiance = Vec3::ZERO;
    for (i, basis) in ibl::sh_basis(forward).into_iter().enumerate() {
        let weight = match i {
            0 => 1.0,
            1..=3 => 1.5 * g,
            _ => 4.0 * g * g,
        };
        radiance += Vec3::from(light.sh[i]) * (basis * weight);
    }
    radiance.max(Vec3::ZERO)
}

fn phase(cosine: f32, anisotropy: f32) -> f32 {
    // A point source cannot resolve the delta lobe at either endpoint
    let g = anisotropy.clamp(-0.999, 0.999);
    let d = 1.0 + g * g - 2.0 * g * cosine.clamp(-1.0, 1.0);
    (1.0 - g * g) / (4.0 * std::f32::consts::PI * d * d.sqrt())
}

/// Sample the Fraunhofer C, d and F lines with separate Snell directions.
/// Their separation relative to the GGX width sets how much of the background
/// the resolved spectrum replaces, continuously returning to the scene at zero.
fn spectrum(light: &Lighting, look: &Look, px: &Px, surface: &Surface) -> (Vec3, f32) {
    const C: f32 = 656.3;
    const D: f32 = 587.6;
    const F: f32 = 486.1;
    const RED_SHARE: f32 = (1.0 / (D * D) - 1.0 / (C * C)) / (1.0 / (F * F) - 1.0 / (C * C));

    let amplitude = (reflectance(look.ior) * look.specular_weight).sqrt();
    let index = (1.0 + amplitude) / (1.0 - amplitude);
    let spread = (index - 1.0) * look.dispersion_scale / look.dispersion_abbe.max(9.0);
    let refract = |ior: f32| {
        let cosine = surface.n.dot(surface.v).clamp(0.0, 1.0);
        let perpendicular = (surface.n * cosine - surface.v) / ior;
        perpendicular - surface.n * (1.0 - perpendicular.length_squared()).max(0.0).sqrt()
    };
    let red = refract(index - RED_SHARE * spread);
    let blue = refract(index + (1.0 - RED_SHARE) * spread);
    let sample = |direction| light.specular(rotate_y(direction, px.env_turn), surface.rough);
    let rgb = Vec3::new(sample(red).x, sample(refract(index)).y, sample(blue).z);
    let separation = red.distance(blue);
    (rgb, separation / (separation + surface.rough * surface.rough))
}

/// Return the radiance reaching the camera in the slab and the fraction
/// of the next scene hit visible through it.
pub(super) fn slab(light: &Lighting, settings: &Settings, look: &Look, px: &Px, surface: &Surface, lamps: impl Iterator<Item = (Vec3, Vec3)>) -> (Vec3, Vec3) {
    let weight = look.transmission_weight * (1.0 - surface.metal);
    if weight <= 0.0 {
        return (Vec3::ZERO, Vec3::ZERO);
    }

    let tint = look.transmission_color * look.absorption_color;
    if look.thin_walled {
        return (Vec3::ZERO, tint * weight);
    }

    let mut through = tint;
    let mut radiance = Vec3::ZERO;
    if look.transmission_depth > 0.0 {
        let distance = 1.0 / (look.transmission_depth * surface.n.dot(surface.v).max(0.05));
        through = tint.powf(distance);
        let scatter = look.transmission_scatter;
        if scatter.max_element() > 0.0 {
            // Add neutral extinction just far enough to keep absorption nonnegative
            let optical_depth = tint.max(Vec3::splat(f32::EPSILON)).map(|c| -c.ln());
            let correction = (scatter - optical_depth).max_element().max(0.0);
            through *= (-correction * distance).exp();
            let albedo = scatter / (optical_depth + correction).max(Vec3::splat(f32::EPSILON));

            let g = look.transmission_scatter_anisotropy;
            let mut incident = Vec3::from(settings.ambient);
            if settings.env_light {
                incident += sky_scatter(light, rotate_y(-surface.v, px.env_turn), g);
            }
            for (direction, power) in lamps {
                incident += power * phase(direction.dot(-surface.v), g);
            }
            radiance = incident * albedo * (Vec3::ONE - through);
        }
    }

    if look.dispersion_scale > 0.0 && settings.env_light && !light.specular.is_empty() {
        let (rgb, resolved) = spectrum(light, look, px, surface);
        radiance += through * rgb * resolved;
        through *= 1.0 - resolved;
    }
    (radiance * weight, through * weight)
}

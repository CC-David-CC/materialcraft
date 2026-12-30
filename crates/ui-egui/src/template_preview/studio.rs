//! Small orthographic studio for the catalog. Material data always comes from
//! the cooked graph. The light rig and camera stay fixed across all the cards.

use craft_host::queue::Cancel;
use materialcraft_engine::{
    core::{MaterialChannel, linear_to_srgb},
    geom::glam::Vec3,
    image::Image,
};
use materialcraft_render::Maps;
use std::f32::consts::PI;

/// The four stratified taps keep fine threads visible at ordinary screen density.
const TAPS: [[f32; 2]; 4] = [[0.125, 0.375], [0.625, 0.125], [0.375, 0.875], [0.875, 0.625]];

pub(in super::super) struct Studio {
    key: Vec3,
    fill: Vec3,
    display: [u8; 4096],
}

impl Default for Studio {
    fn default() -> Self {
        Self {
            key: Vec3::new(-0.61, 0.58, 0.54).normalize(),
            fill: Vec3::new(0.73, 0.29, 0.39).normalize(),
            display: std::array::from_fn(|i| (linear_to_srgb(i as f32 / 4095.0) * 255.0).round() as u8),
        }
    }
}

fn sample(channel: Option<&Image>, u: f32, v: f32, default: Vec3) -> Vec3 {
    let Some(image) = channel else { return default };
    let [r, g, b, _] = image.sample(u, v, true);
    Vec3::new(r, g, b)
}

fn level(channel: Option<&Image>, u: f32, v: f32, default: f32) -> f32 {
    channel.map_or(default, |i| i.sample_gray(u, v, true).clamp(0.0, 1.0))
}

/// Project the broad, rectangular studio lamp onto the curved surface.
/// Rougher surfaces widen the reflection and soften its edges.
fn softbox(n: Vec3, rough: f32, direction: f32) -> f32 {
    let x = (n.x + 0.39 + 0.08 * n.y - 0.18 * direction * n.y * n.y) / (0.116 + rough * 0.36);
    let y = (n.y - 0.34 + 0.25 * direction) / (0.086 + rough * 0.45 + direction * 0.7);
    let radius = x * x + y * y;
    let square = x.powi(4) + y.powi(4);
    let softness = (rough * 2.2 + direction * 0.6).min(1.0);
    let lobe = (-radius * 0.84).exp();
    let core = 1.0 / (1.0 + square * square);
    ((1.0 - softness) * core + softness * lobe) * n.z.max(0.0)
}

impl Studio {
    pub(super) fn render(&self, maps: &Maps, luminance: f32, side: u32, cancel: &Cancel) -> Option<Vec<u8>> {
        let mut rgba = Vec::new();
        let side = usize::try_from(side).ok()?;
        rgba.try_reserve_exact(side.checked_mul(side)?.checked_mul(4)?).ok()?;
        let step = 2.08 / side as f32;
        for row in 0..side {
            if cancel.is_cancelled() {
                return None;
            }
            for col in 0..side {
                let mut sum = Vec3::ZERO;
                let mut coverage = 0.0;
                for [dx, dy] in TAPS {
                    let x = (col as f32 + dx) * step - 1.04;
                    let y = 1.016 - (row as f32 + dy) * step;
                    let depth = 1.0 - x * x - y * y;
                    if depth > 0.0 {
                        let p = Vec3::new(x, y, depth.sqrt());
                        let (color, opacity) = self.shade(maps, luminance, p);
                        sum += color * opacity;
                        coverage += opacity;
                    } else if y < -0.86 {
                        let shadow = (-3.2 * x * x - 390.0 * (y + 0.98).powi(2)).exp();
                        coverage += 0.24 * shadow;
                    }
                }
                let color = sum / coverage.max(0.0001);
                rgba.extend(color.to_array().map(|c| self.display[(c.clamp(0.0, 1.0) * 4095.0).round() as usize]));
                rgba.push((coverage * 255.0 / TAPS.len() as f32).round() as u8);
            }
        }
        Some(rgba)
    }

    fn shade(&self, maps: &Maps, luminance: f32, p: Vec3) -> (Vec3, f32) {
        use MaterialChannel::*;
        let u = 0.5 + p.x.atan2(p.z) * (1.2 / PI);
        let v = 0.5 - p.y.asin() * (1.2 / PI);
        let extra = |role| maps.layers.iter().find_map(|(id, image)| (*id == role).then_some(image));
        let weight = |role, default| level(extra(role), u, v, default);
        let base = sample(maps.base_color.as_ref(), u, v, Vec3::splat(0.48)) * weight(BaseWeight, 1.0);
        let rough = level(maps.roughness.as_ref(), u, v, 1.0 - weight(Glossiness, 0.5));
        let metal = level(maps.metallic.as_ref(), u, v, 0.0);
        let ao = level(maps.ao.as_ref(), u, v, 1.0);
        let opacity = level(maps.opacity.as_ref(), u, v, 1.0);
        let tangent = Vec3::new(p.z, 0.0, -p.x).normalize_or_zero();
        let normal = sample(maps.normal.as_ref(), u, v, Vec3::new(0.5, 0.5, 1.0)) * 2.0 - Vec3::ONE;
        let n = (p * normal.z + 1.35 * (tangent * normal.x + p.cross(tangent) * normal.y)).normalize_or_zero();
        let key = n.dot(self.key);
        let fill = n.dot(self.fill).max(0.0);
        let edge = (1.0 - p.z).powi(3);
        let grazing = (1.0 - n.z.clamp(0.0, 1.0)).powi(4);
        let diffuse = 0.105 + 0.065 * n.y + 0.96 * key.max(0.0) + 0.145 * fill;
        let coat = weight(CoatOpacity, 0.0);
        let direction = weight(AnisotropyLevel, 0.0);
        let fuzz = weight(SheenOpacity, 0.0);
        let scatter = level(maps.scattering.as_ref(), u, v, 0.0);
        let spec = weight(SpecularWeight, 1.0) * (weight(SpecularLevel, 0.5) * (1.0 - metal) + 0.5 * metal);
        let highlight = softbox(n, rough, direction);
        let sheen = sample(extra(SheenColor), u, v, base);
        let strength = (1.0 - rough).powi(4);
        let glint = softbox(n, 0.06, direction) * 0.18 * (1.0 - rough);
        let broad = (1.0 + key).max(0.0).powi(4) / 16.0;
        let reflection = 0.053 + 0.14 * fill + 0.75 * broad + highlight * (1.65 + 4.5 * strength);
        let mut color = base * (diffuse * (1.0 - metal) + reflection * metal);
        color += Vec3::splat(spec * (0.12 + strength * 1.6) * highlight + glint + grazing * (0.14 + 0.3 * metal));
        color += Vec3::splat(metal * (0.48 + 0.3 * direction) * highlight);
        if coat > 0.0 {
            let clear = weight(CoatRoughness, rough);
            let gloss = softbox(n, clear, 0.0);
            color += sample(extra(CoatColor), u, v, Vec3::ONE) * coat * (gloss * 1.22 + edge * 0.12);
        }
        if scatter > 0.0 {
            let tint = sample(maps.scattering_color.as_ref(), u, v, base);
            let transmission = 0.5 * (1.0 - key);
            color += tint * scatter * transmission * 0.44;
            color += Vec3::new(0.0, 0.14, 0.13) * scatter * key.max(0.0);
        }
        color += sheen * fuzz * (edge * 0.86 + 0.095 * key.max(0.0));
        color += Vec3::new(0.74, 0.82, 1.0) * edge * (0.045 + 0.16 * fill);
        color *= ao;
        color += sample(maps.emissive.as_ref(), u, v, Vec3::ZERO) * luminance;
        (color, opacity)
    }
}

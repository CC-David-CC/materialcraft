//! Built-in meshes with clean UVs: material ball, sphere, (rounded) cube, cylinder, torus and
//! plane. Texels are square and, within a mesh, about one size; the texture wraps without a seam
//! where a mesh closes around itself. Y is up; triangles are counter-clockwise seen from outside.

use std::f32::consts::{PI, TAU};

use glam::{Vec2, Vec3};

use crate::mesh::{Mesh, SubMesh};

/// A UV-space rectangle: origin and size.
#[derive(Clone, Copy, Debug)]
struct UvRect {
    o: Vec2,
    s: Vec2,
}

impl UvRect {
    const FULL: UvRect = UvRect { o: Vec2::ZERO, s: Vec2::ONE };
    fn map(&self, u: f32, v: f32) -> Vec2 {
        self.o + self.s * Vec2::new(u, v)
    }
}

#[derive(Default)]
struct Builder {
    p: Vec<Vec3>,
    n: Vec<Vec3>,
    uv: Vec<Vec2>,
    idx: Vec<u32>,
}

impl Builder {
    fn vert(&mut self, p: Vec3, n: Vec3, uv: Vec2) -> u32 {
        self.p.push(p);
        self.n.push(n.try_normalize().unwrap_or(Vec3::Y));
        self.uv.push(uv);
        (self.p.len() - 1) as u32
    }

    /// A grid of (rows+1)×(cols+1) vertices from `f(row, col)`, rows going "down" the texture.
    fn grid(&mut self, rows: usize, cols: usize, mut f: impl FnMut(usize, usize) -> (Vec3, Vec3, Vec2)) {
        let base = self.p.len() as u32;
        for i in 0..=rows {
            for j in 0..=cols {
                let (p, n, uv) = f(i, j);
                self.vert(p, n, uv);
            }
        }
        let w = (cols + 1) as u32;
        for i in 0..rows as u32 {
            for j in 0..cols as u32 {
                let a = base + i * w + j;
                let (b, c, d) = (a + 1, a + w, a + w + 1);
                self.idx.extend_from_slice(&[a, c, d, a, d, b]);
            }
        }
    }

    fn finish(self, material: &str) -> Mesh {
        let count = self.idx.len() as u32;
        let mut m = Mesh {
            positions: self.p,
            normals: self.n,
            uvs: self.uv,
            indices: self.idx,
            tangents: Vec::new(),
            colors: Vec::new(),
            submeshes: vec![SubMesh { name: material.into(), material: 0, start: 0, count }],
            materials: vec![material.into()],
        };
        m.compute_tangents();
        m
    }
}

/// UV sphere of `radius` centred at `center`.
pub fn sphere(radius: f32, segments: usize, rings: usize) -> Mesh {
    let mut b = Builder::default();
    sphere_into(&mut b, Vec3::ZERO, radius, segments.max(3), rings.max(2), UvRect::FULL);
    b.finish("Sphere")
}

fn sphere_into(b: &mut Builder, center: Vec3, radius: f32, segs: usize, rings: usize, r: UvRect) {
    b.grid(rings, segs, |i, j| {
        let (u, v) = (j as f32 / segs as f32, i as f32 / rings as f32);
        let (theta, phi) = (v * PI, u * TAU + PI * 1.5);
        let n = Vec3::new(theta.sin() * phi.cos(), theta.cos(), -theta.sin() * phi.sin());
        (center + n * radius, n, r.map(u, v))
    });
}

/// A box with rounded edges (`bevel` = edge radius; 0 gives a plain cube). Each face is one
/// unbroken square of the texture that runs on over half of each rounding, measured along the
/// arc; the seams lie along the middle of the roundings. Texels are square and the same size on
/// every face.
pub fn rounded_box(half: Vec3, bevel: f32) -> Mesh {
    let mut builder = Builder::default();

    // Keep the sampling budget independent of the model's units
    let step = ROUNDED_BOX_STEP * half.max_element().max(f32::EPSILON);
    rounded_box_into(&mut builder, Vec3::ZERO, half, bevel, box_uv_unit(half, bevel), step);

    builder.finish("Box")
}

/// The cube primitive (sharp edges).
pub fn cube(size: f32) -> Mesh {
    let mut m = rounded_box(Vec3::splat(size * 0.5), 0.0);
    m.materials = vec!["Cube".into()];
    if let Some(s) = m.submeshes.first_mut() {
        s.name = "Cube".into();
    }
    m
}

/// The bevel radius a box of `half` extents can have
fn box_bevel(half: Vec3, bevel: f32) -> f32 {
    bevel.clamp(0.0, half.min_element() * 0.95)
}

/// Surface distance from the middle of a face to the middle of an edge's rounding, along an
/// axis of half extent `half`
fn surface_half(half: f32, bevel: f32) -> f32 {
    half - bevel + bevel * PI * 0.25
}

/// Surface distance per UV unit that keeps a box's UVs inside 0..1: its widest face spans one
/// texture repeat
fn box_uv_unit(half: Vec3, bevel: f32) -> f32 {
    let bevel = box_bevel(half, bevel);
    2.0 * half.to_array().into_iter().map(|side| surface_half(side, bevel)).fold(f32::EPSILON, f32::max)
}

/// `unit` is the surface distance that one UV unit covers.
fn rounded_box_into(builder: &mut Builder, center: Vec3, half: Vec3, bevel: f32, unit: f32, step: f32) {
    let bevel = box_bevel(half, bevel);

    // (normal, U = right, V = down) per face, seen from outside
    let faces = [
        (Vec3::Z, Vec3::X, -Vec3::Y),
        (Vec3::X, -Vec3::Z, -Vec3::Y),
        (-Vec3::Z, -Vec3::X, -Vec3::Y),
        (-Vec3::X, Vec3::Z, -Vec3::Y),
        (Vec3::Y, Vec3::X, Vec3::Z),
        (-Vec3::Y, Vec3::X, -Vec3::Z),
    ];

    let inner = half - Vec3::splat(bevel);
    for (n, u, v) in faces {
        let (half_u, half_v, half_depth) = ((u * half).abs().max_element(), (v * half).abs().max_element(), (n * half).abs().max_element());
        let (u_samples, v_samples) = (box_axis_samples(half_u, bevel, step), box_axis_samples(half_v, bevel, step));
        let (cols, rows) = (u_samples.len() - 1, v_samples.len() - 1);
        builder.grid(rows, cols, |i, j| {
            let ((offset_u, surface_u), (offset_v, surface_v)) = (u_samples[j], v_samples[i]);
            let point = n * half_depth + u * offset_u + v * offset_v;
            let clamped = point.clamp(-inner, inner);
            let direction = (point - clamped).try_normalize().unwrap_or(n);
            let (p, normal) = if bevel > 0.0 { (clamped + direction * bevel, direction) } else { (point, n) };
            (center + p, normal, Vec2::new(0.5 + surface_u / unit, 0.5 + surface_v / unit))
        });
    }
}

/// Squares along each side of a cube face
const CUBE_FACE_STEPS: usize = 12;
/// The rounded cube has 36 flat intervals and six per half bevel. At the default relief
/// budget each interval splits in two, keeping the smoother silhouette and dense flats.
const ROUNDED_BOX_STEP: f32 = 0.048;
const ROUNDING_HALF_STEPS: usize = 6;

/// `steps + 1` even samples from `-half` to `half`. Every sample has an exact mirror image, so two
/// faces that run along a shared edge in opposite directions get bit-identical vertices, which the
/// relief then moves as one.
fn even_samples(half: f32, steps: usize) -> impl Iterator<Item = f32> {
    (0..=steps).map(move |i| half * (((2 * i) as f32 - steps as f32) / steps as f32))
}

/// Samples along one face axis of extent `2 × half`, from one edge to the other, as (offset in the
/// face's plane, surface distance from the middle of the face). Both faces at an edge sample its axis
/// the same way so their vertices meet. The bevels need extra samples for the silhouette
/// even when displacement is off.
fn box_axis_samples(half: f32, bevel: f32, step: f32) -> Vec<(f32, f32)> {
    if bevel <= 0.0 {
        return even_samples(half, CUBE_FACE_STEPS).map(|x| (x, x)).collect();
    }

    let inner = half - bevel;
    let flat_steps = ((inner / step * 2.0).ceil() as usize).max(1);
    let rounding_steps = ((bevel / step * std::f32::consts::FRAC_PI_4).ceil() as usize).max(ROUNDING_HALF_STEPS);

    // Reflect the original bevel profile while measuring UVs along the arc
    let rounding = |i: usize| {
        let offset = if i == rounding_steps { half } else { inner + bevel * i as f32 / rounding_steps as f32 };
        let angle = ((offset - inner) / bevel).atan();
        (offset, inner + bevel * angle)
    };

    let mut samples: Vec<(f32, f32)> = (1..=rounding_steps).rev().map(rounding).map(|(offset, surface)| (-offset, -surface)).collect();
    samples.extend(even_samples(inner, flat_steps).map(|x| (x, x)));
    samples.extend((1..=rounding_steps).map(rounding));
    samples
}

/// The side and both caps must use identical rim positions across their UV seams.
/// The side has one extra sample where the texture wraps to the start
fn rim_direction(column: usize, segments: usize) -> Vec3 {
    let angle = (column % segments) as f32 / segments as f32 * TAU + PI * 1.5;
    Vec3::new(angle.cos(), 0.0, -angle.sin())
}

/// Surface of revolution of a profile `(radius, y)` listed top → bottom, mapped into `uv_rect`
/// (u around, v down the profile by arc length).
fn lathe_into(builder: &mut Builder, center: Vec3, profile: &[(f32, f32)], segments: usize, uv_rect: UvRect) {
    if profile.len() < 2 {
        return;
    }

    let mut distances = vec![0.0f32];
    for pair in profile.windows(2) {
        let distance = Vec2::new(pair[1].0 - pair[0].0, pair[1].1 - pair[0].1).length();
        distances.push(distances.last().copied().unwrap_or(0.0) + distance);
    }

    let total = distances.last().copied().unwrap_or(1.0).max(1e-6);
    let rows = profile.len() - 1;
    builder.grid(rows, segments, |i, j| {
        let (radius, y) = profile[i];

        // Profile tangent (downwards) → outward normal in the (radius, y) plane
        let prev = profile[i.saturating_sub(1)];
        let next = profile[(i + 1).min(rows)];
        let tangent = Vec2::new(next.0 - prev.0, next.1 - prev.1).try_normalize().unwrap_or(Vec2::NEG_Y);
        let profile_normal = Vec2::new(-tangent.y, tangent.x);

        let u = j as f32 / segments as f32;
        let direction = rim_direction(j, segments);
        let position = center + direction * radius + Vec3::Y * y;
        let normal = direction * profile_normal.x + Vec3::Y * profile_normal.y;

        (position, normal, uv_rect.map(u, distances[i] / total))
    });
}

/// Length of a `(radius, y)` profile
fn profile_length(profile: &[(f32, f32)]) -> f32 {
    profile.windows(2).map(|w| Vec2::new(w[1].0 - w[0].0, w[1].1 - w[0].1).length()).sum()
}

/// Gap between UV islands
const ISLAND_GAP: f32 = 0.02;

/// A surface of revolution with its flat caps `(height, radius, facing up)`, all with square
/// texels of one size: the side wraps the texture once around its widest circle without a seam,
/// and the caps sit side by side below it.
fn revolved_into(b: &mut Builder, center: Vec3, profile: &[(f32, f32)], segs: usize, caps: &[(f32, f32, bool)]) {
    let widest = profile.iter().map(|(radius, _)| *radius).fold(f32::EPSILON, f32::max);
    let per_unit = 1.0 / (TAU * widest);
    let side = profile_length(profile) * per_unit;
    lathe_into(b, center, profile, segs, UvRect { o: Vec2::ZERO, s: Vec2::new(1.0, side) });

    let mut left = 0.0;
    for &(height, radius, up) in caps {
        let size = 2.0 * radius * per_unit;
        disk_into(b, center + Vec3::Y * height, radius, up, segs, UvRect { o: Vec2::new(left, side + ISLAND_GAP), s: Vec2::splat(size) });
        left += size + ISLAND_GAP;
    }
}

/// A flat disk facing up (+Y) or down, with planar UVs inside `r`.
fn disk_into(b: &mut Builder, center: Vec3, radius: f32, up: bool, segs: usize, r: UvRect) {
    let n = if up { Vec3::Y } else { Vec3::NEG_Y };
    let c = b.vert(center, n, r.map(0.5, 0.5));
    let first = b.p.len() as u32;
    for j in 0..segs {
        let direction = rim_direction(j, segs);
        let (x, z) = (direction.x, direction.z);

        // Map +X right and +Z down on top, mirroring X on the bottom
        let uv = if up { r.map(0.5 + x * 0.5, 0.5 + z * 0.5) } else { r.map(0.5 + x * 0.5, 0.5 - z * 0.5) };
        b.vert(center + direction * radius, n, uv);
    }
    for j in 0..segs as u32 {
        let (a, bb) = (first + j, first + (j + 1) % segs as u32);
        if up {
            b.idx.extend_from_slice(&[c, a, bb]);
        } else {
            b.idx.extend_from_slice(&[c, bb, a]);
        }
    }
}

/// A capped cylinder along Y.
pub fn cylinder(radius: f32, height: f32, segs: usize) -> Mesh {
    let mut b = Builder::default();
    let h = height * 0.5;
    revolved_into(&mut b, Vec3::ZERO, &[(radius, h), (radius, -h)], segs.max(3), &[(h, radius, true), (-h, radius, false)]);
    b.finish("Cylinder")
}

/// A torus around Y.
pub fn torus(major: f32, minor: f32, segs: usize, sides: usize) -> Mesh {
    let mut b = Builder::default();
    let (segs, sides) = (segs.max(3), sides.max(3));

    // Whole repeats avoid a seam while keeping texels nearly square
    let repeats = (major / minor.max(f32::EPSILON)).round().max(1.0);
    b.grid(sides, segs, |i, j| {
        let (u, v) = (j as f32 / segs as f32, i as f32 / sides as f32);

        // Close both rings at the first sample without wrapping the texture coordinates
        let dir = rim_direction(j, segs);
        let theta = if i == sides { 0.0 } else { v * TAU };
        let n = dir * theta.cos() - Vec3::Y * theta.sin();
        (dir * major + n * minor, n, Vec2::new(u * repeats, v))
    });
    b.finish("Torus")
}

/// A subdivided plane facing +Y.
pub fn plane(size: f32, subdivisions: usize) -> Mesh {
    let mut b = Builder::default();
    let s = subdivisions.max(1);
    b.grid(s, s, |i, j| {
        let (u, v) = (j as f32 / s as f32, i as f32 / s as f32);
        (Vec3::new((u - 0.5) * size, 0.0, (v - 0.5) * size), Vec3::Y, Vec2::new(u, v))
    });
    b.finish("Plane")
}

/// Two planes side by side on UV tiles 1001 and 1002 (UDIM): one material, 4 × 2 units.
pub fn udim_plane() -> Mesh {
    let mut m = plane(2.0, 16);
    let mut right = m.clone();
    for p in &mut m.positions {
        p.x -= 1.0;
    }
    for p in &mut right.positions {
        p.x += 1.0;
    }
    for uv in &mut right.uvs {
        uv.x += 1.0;
    }
    right.materials.clear();
    right.submeshes.clear();
    m.append(&right);
    let count = m.indices.len() as u32;
    if let Some(s) = m.submeshes.first_mut() {
        s.count = count;
    }
    m
}

/// The default project mesh: a ball on a beveled pedestal, two materials ("Ball", "Base").
pub fn material_ball() -> Mesh {
    let mut ball = Builder::default();
    sphere_into(&mut ball, Vec3::new(0.0, 1.32, 0.0), 1.0, 128, 64, UvRect::FULL);
    let mut ball = ball.finish("Ball");

    let mut base = Builder::default();
    let (r, top, bot, bev) = (1.05f32, 0.32f32, 0.0f32, 0.07f32);
    let mut profile = vec![(0.42, top + 0.06), (0.62, top + 0.06)];

    // Collar bevel and the ring the ball sits on, then the beveled drum
    for k in 1..=6 {
        let a = k as f32 / 6.0 * PI * 0.5;
        profile.push((0.62 + 0.06 * a.sin(), top + 0.06 * a.cos()));
    }
    profile.push((r - bev, top));
    for k in 1..=6 {
        let a = k as f32 / 6.0 * PI * 0.5;
        profile.push((r - bev + bev * a.sin(), top - bev + bev * a.cos()));
    }
    profile.push((r, bot + bev));
    for k in 1..=6 {
        let a = k as f32 / 6.0 * PI * 0.5;
        profile.push((r - bev + bev * a.cos(), bot + bev - bev * a.sin()));
    }
    revolved_into(&mut base, Vec3::ZERO, &profile, 128, &[(top + 0.06, 0.42, true), (bot, r - bev, false)]);
    let base = base.finish("Base");
    ball.append(&base);
    ball
}

/// A small showcase scene: a beveled crate with a rounded lid and a cylinder handle, in three
/// materials (used for demo projects and tests of multiple texture sets).
pub fn crate_scene() -> Mesh {
    let mut body = Builder::default();
    let (body_half, lid_half) = (Vec3::new(1.2, 0.8, 0.8), Vec3::new(1.28, 0.12, 0.88));

    // The lid and the body show the material at the same scale
    let unit = box_uv_unit(body_half, 0.12).max(box_uv_unit(lid_half, 0.08));
    rounded_box_into(&mut body, Vec3::new(0.0, 0.8, 0.0), body_half, 0.12, unit, ROUNDED_BOX_STEP);
    let mut m = body.finish("Crate");
    let mut lid = Builder::default();
    rounded_box_into(&mut lid, Vec3::new(0.0, 1.72, 0.0), lid_half, 0.08, unit, ROUNDED_BOX_STEP);
    m.append(&lid.finish("Lid"));
    let mut handle = torus(0.32, 0.07, 64, 24);
    for p in &mut handle.positions {
        *p = Vec3::new(p.x, p.z, -p.y) + Vec3::new(0.0, 1.84, 0.0);
    }
    for n in &mut handle.normals {
        *n = Vec3::new(n.x, n.z, -n.y);
    }
    handle.materials = vec!["Handle".into()];
    if let Some(s) = handle.submeshes.first_mut() {
        s.name = "Handle".into();
    }
    handle.compute_tangents();
    m.append(&handle);
    m
}

/// Squares along each side of the high-resolution plane
const HI_RES_PLANE_SUBDIVISIONS: usize = 256;
/// Squares along each side of the cloth
const CLOTH_SUBDIVISIONS: usize = 160;
/// Folds around the hanging part of the cloth
const CLOTH_FOLDS: f32 = 9.0;
/// Quarter-circle steps of the rounded cylinder's edges
const ROUNDED_EDGE_STEPS: usize = 10;

/// The sphere with its texture wrapped twice around, so texels are square at the equator
pub fn sphere_two_tiles() -> Mesh {
    let mut mesh = sphere(1.0, 128, 64);
    mesh.uvs.iter_mut().for_each(|uv| uv.x *= 2.0);
    mesh.compute_tangents();
    mesh
}

/// A cube seen from the inside: its faces point inward, so a room for a material
pub fn hollow_box(size: f32) -> Mesh {
    let mut mesh = cube(size);

    for triangle in mesh.indices.as_chunks_mut::<3>().0 {
        triangle.swap(1, 2);
    }
    mesh.normals.iter_mut().for_each(|normal| *normal = -*normal);

    // Seen from inside, the texture would read mirrored
    mesh.uvs.iter_mut().for_each(|uv| uv.x = 1.0 - uv.x);
    mesh.compute_tangents();
    rename(&mut mesh, "Hollow box");
    mesh
}

/// The hollow box with a cube half its size standing on its floor
pub fn inner_box(size: f32) -> Mesh {
    let mut mesh = hollow_box(size);
    let mut inner = cube(size * 0.5);

    inner.positions.iter_mut().for_each(|position| position.y -= size * 0.25);
    mesh.append(&inner);
    mesh
}

/// A cylinder along Y whose rims are rounded with radius `bevel`
pub fn rounded_cylinder(radius: f32, height: f32, bevel: f32, segments: usize) -> Mesh {
    let mut builder = Builder::default();
    let segments = segments.max(3);
    let half = height * 0.5;
    let bevel = bevel.clamp(0.0, radius.min(half) * 0.95);
    let quarter = |step: usize| step as f32 / ROUNDED_EDGE_STEPS as f32 * PI * 0.5;

    // Top rim, the straight side, then the bottom rim
    let mut profile: Vec<(f32, f32)> =
        (0..=ROUNDED_EDGE_STEPS).map(|step| (radius - bevel + bevel * quarter(step).sin(), half - bevel + bevel * quarter(step).cos())).collect();
    profile.extend((0..=ROUNDED_EDGE_STEPS).map(|step| (radius - bevel + bevel * quarter(step).cos(), -half + bevel - bevel * quarter(step).sin())));

    revolved_into(&mut builder, Vec3::ZERO, &profile, segments, &[(half, radius - bevel, true), (-half, radius - bevel, false)]);
    builder.finish("Rounded cylinder")
}

/// A square of cloth draped over a dome: flat on top, hanging in folds toward its edges
pub fn cloth(size: f32) -> Mesh {
    let mut builder = Builder::default();
    let half = size * 0.5;

    builder.grid(CLOTH_SUBDIVISIONS, CLOTH_SUBDIVISIONS, |row, column| {
        let (u, v) = (column as f32 / CLOTH_SUBDIVISIONS as f32, row as f32 / CLOTH_SUBDIVISIONS as f32);
        let (x, z) = (u * 2.0 - 1.0, v * 2.0 - 1.0);
        let reach = (x * x + z * z).sqrt();
        let hang = smooth_step(0.25, 1.3, reach);

        // The folds deepen as the cloth leaves the dome and pull the hanging part inward
        let fold = (z.atan2(x) * CLOTH_FOLDS).sin() * hang;
        let gather = 1.0 - 0.28 * hang + 0.07 * fold;
        let drop = 0.45 - 0.95 * hang.powf(1.4) + 0.05 * fold * hang;

        (Vec3::new(x * gather * half, drop * half, z * gather * half), Vec3::Y, Vec2::new(u, v))
    });

    let mut mesh = builder.finish("Cloth");
    mesh.compute_normals();
    mesh.compute_tangents();
    mesh
}

fn smooth_step(from: f32, to: f32, value: f32) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// One material and one part called `name`
fn rename(mesh: &mut Mesh, name: &str) {
    mesh.materials = vec![name.into()];
    for part in &mut mesh.submeshes {
        part.name = name.into();
    }
}

/// Built-in mesh by id (`builtin:<id>` in project files).
pub fn builtin(id: &str) -> Option<Mesh> {
    Some(match id {
        "material_ball" | "materialball" | "ball" => material_ball(),
        "sphere" => sphere(1.0, 128, 64),
        "sphere_2_tiles" => sphere_two_tiles(),
        "cube" => cube(2.0),
        "hollow_box" => hollow_box(2.0),
        "inner_box" => inner_box(2.0),
        "rounded_cube" | "roundedcube" | "box" => rounded_box(Vec3::ONE, 0.15),
        "cylinder" => cylinder(1.0, 2.0, 96),
        "rounded_cylinder" => rounded_cylinder(1.0, 2.0, 0.2, 96),
        "torus" => torus(1.0, 0.35, 128, 48),
        "plane" => plane(2.0, 16),
        "plane_hi_res" => plane(2.0, HI_RES_PLANE_SUBDIVISIONS),
        "cloth" => cloth(2.0),
        "crate" => crate_scene(),
        "udim_plane" | "udimplane" => udim_plane(),
        _ => return None,
    })
}

/// Ids accepted by [`builtin`], in menu order.
pub const BUILTINS: [(&str, &str); 15] = [
    ("material_ball", "Material ball"),
    ("sphere", "Sphere"),
    ("sphere_2_tiles", "Sphere 2 tiles"),
    ("cube", "Cube"),
    ("hollow_box", "Hollow box"),
    ("inner_box", "Inner box"),
    ("rounded_cube", "Rounded cube"),
    ("cylinder", "Cylinder"),
    ("rounded_cylinder", "Rounded cylinder"),
    ("torus", "Torus"),
    ("plane", "Plane"),
    ("plane_hi_res", "Plane (hi-res)"),
    ("cloth", "Cloth"),
    ("crate", "Crate"),
    ("udim_plane", "UDIM plane"),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Every triangle's winding agrees with its vertex normals, UVs stay in 0..1 (u in 0..max_u),
    /// and the UV mapping is not mirrored (tangent handedness +1).
    fn check(m: &Mesh, max_u: f32) {
        m.validate().unwrap();
        let mut bad = 0;
        for t in 0..m.triangle_count() {
            let [a, b, c] = m.tri(t).unwrap();
            let face = (m.positions[b] - m.positions[a]).cross(m.positions[c] - m.positions[a]);
            if face.length() < 1e-9 {
                continue;
            }

            let n = m.normals[a] + m.normals[b] + m.normals[c];
            if face.dot(n) <= 0.0 {
                bad += 1;
            }
        }
        assert_eq!(bad, 0, "{} triangles wound against their normals", bad);
        for uv in &m.uvs {
            assert!((0.0..=max_u).contains(&uv.x) && (0.0..=1.0).contains(&uv.y), "{uv:?}");
        }
        let mirrored = m.tangents.iter().filter(|t| t.w < 0.0).count();
        assert!(mirrored * 50 < m.tangents.len().max(1), "{mirrored} mirrored tangents");
    }

    #[test]
    fn primitives_are_well_formed() {
        for (id, _) in BUILTINS {
            let m = builtin(id).unwrap();
            assert!(m.triangle_count() > 0, "{id}");
            let max_u = match id {
                "udim_plane" | "sphere_2_tiles" => 2.0,
                "torus" => 3.0,
                "crate" => 5.0,
                _ => 1.0,
            };
            check(&m, max_u);
        }
        assert!(builtin("nope").is_none());
        assert_eq!(udim_plane().uv_tiles(0).into_iter().collect::<Vec<_>>(), vec![(0, 0), (1, 0)]);
    }

    #[test]
    fn boxes_and_capped_surfaces_close_across_texture_seams() {
        // The crate body and lid are rounded boxes. The material ball stands on a capped pedestal
        for (id, material) in [
            ("inner_box", 0),
            ("inner_box", 1),
            ("rounded_cube", 0),
            ("crate", 0),
            ("crate", 1),
            ("crate", 2),
            ("torus", 0),
            ("cylinder", 0),
            ("rounded_cylinder", 0),
            ("material_ball", 1),
        ] {
            let mesh = builtin(id).unwrap();
            let point = |i: usize| mesh.positions[i].to_array().map(f32::to_bits);
            let mut boundary = std::collections::HashSet::new();

            // Each edge must meet a reversed edge, even when the faces use different UVs
            for triangle in mesh.triangles_of(material) {
                let [a, b, c] = mesh.tri(triangle).unwrap();
                for (from, to) in [(a, b), (b, c), (c, a)] {
                    if !boundary.remove(&(point(to), point(from))) {
                        assert!(boundary.insert((point(from), point(to))));
                    }
                }
            }

            assert!(boundary.is_empty(), "{id}/{material} has {} unmatched edges", boundary.len());
        }
    }

    #[test]
    fn the_new_scenes_have_the_shapes_their_names_promise() {
        let size = |mesh: &Mesh| {
            let (low, high) = mesh.bounds();
            high - low
        };

        assert_eq!(plane(2.0, HI_RES_PLANE_SUBDIVISIONS).triangle_count(), 131_072);
        assert!(sphere_two_tiles().uvs.iter().any(|uv| uv.x > 1.5), "the texture wraps twice");

        // The hollow box is the cube turned inside out
        let (solid, hollow) = (cube(2.0), hollow_box(2.0));
        assert_eq!(hollow.triangle_count(), solid.triangle_count());
        assert!(hollow.positions.iter().zip(&hollow.normals).all(|(position, normal)| position.dot(*normal) < 0.0), "the faces point inward");
        assert_eq!(inner_box(2.0).triangle_count(), solid.triangle_count() * 2);
        assert!((size(&inner_box(2.0)) - Vec3::splat(2.0)).length() < 1e-5, "the inner cube stays inside");

        let rounded = size(&rounded_cylinder(1.0, 2.0, 0.2, 96));
        assert!((rounded - Vec3::splat(2.0)).length() < 1e-3, "{rounded:?}");

        // The cloth is highest in the middle and hangs lowest at its corners
        let cloth = cloth(2.0);
        let height_at = |row: usize, column: usize| cloth.positions[row * (CLOTH_SUBDIVISIONS + 1) + column].y;
        let middle = CLOTH_SUBDIVISIONS / 2;
        assert!(height_at(middle, middle) > height_at(middle, 0) && height_at(middle, 0) > height_at(0, 0));
    }

    #[test]
    fn rounded_cylinder_caps_meet_the_rim_with_seven_segments() {
        let segments = 7;
        let mesh = rounded_cylinder(1.0, 2.0, 0.2, segments);
        let lathe_vertices = (ROUNDED_EDGE_STEPS * 2 + 2) * (segments + 1);
        let top_cap = lathe_vertices + 1;
        let bottom_cap = top_cap + segments + 1;
        let bottom_rim = lathe_vertices - segments - 1;

        for (cap, rim) in [(top_cap, 0), (bottom_cap, bottom_rim)] {
            for cap_position in &mesh.positions[cap..cap + segments] {
                assert!(mesh.positions[rim..rim + segments].iter().any(|rim_position| (*cap_position - *rim_position).length() < 1e-5));
            }
        }
    }

    /// Per triangle of material `material`: (surface area, stretch = longer over shorter side of a
    /// square texel on the surface, surface length per UV unit)
    fn texels(mesh: &Mesh, material: usize) -> Vec<(f32, f32, f32)> {
        mesh.triangles_of(material)
            .filter_map(|triangle| {
                let [a, b, c] = mesh.tri(triangle)?;
                let (p1, p2) = (mesh.positions[b] - mesh.positions[a], mesh.positions[c] - mesh.positions[a]);
                let (t1, t2) = (mesh.uvs[b] - mesh.uvs[a], mesh.uvs[c] - mesh.uvs[a]);
                let uv_determinant = t1.x * t2.y - t2.x * t1.y;
                let area = p1.cross(p2).length() * 0.5;
                if uv_determinant.abs() < 1e-12 || area < 1e-12 {
                    return None;
                }

                // Surface direction per unit of U and of V, and the singular values of that map
                let (du, dv) = ((p1 * t2.y - p2 * t1.y) / uv_determinant, (p2 * t1.x - p1 * t2.x) / uv_determinant);
                let (u_squared, cross_term, v_squared) = (du.dot(du), du.dot(dv), dv.dot(dv));
                let discriminant = ((u_squared - v_squared) * (u_squared - v_squared) + 4.0 * cross_term * cross_term).sqrt();
                let (long, short) = (((u_squared + v_squared + discriminant) * 0.5).sqrt(), ((u_squared + v_squared - discriminant).max(0.0) * 0.5).sqrt());

                Some((area, long / short.max(1e-12), (long * short).sqrt()))
            })
            .collect()
    }

    /// The value below which `share` of the surface lies
    fn by_area(mut values: Vec<(f32, f32)>, share: f32) -> f32 {
        values.sort_by(|x, y| x.1.total_cmp(&y.1));
        let total: f32 = values.iter().map(|(area, _)| area).sum();
        let mut sum = 0.0;
        for (area, value) in &values {
            sum += area;
            if sum >= total * share {
                return *value;
            }
        }

        values.last().map_or(0.0, |(_, value)| *value)
    }

    #[test]
    fn sample_meshes_show_square_texels_of_one_size() {
        // Allow narrower texels where the rim tapers
        for (id, material) in [("cube", 0), ("rounded_cube", 0), ("cylinder", 0), ("rounded_cylinder", 0), ("crate", 0), ("crate", 1)] {
            let texels = texels(&builtin(id).unwrap(), material);
            let stretch = |share| by_area(texels.iter().map(|(area, stretch, _)| (*area, *stretch)).collect(), share);
            assert!(stretch(0.5) < 1.05 && stretch(0.95) < 1.3, "{id}/{material}: texels stretched {} to {}", stretch(0.5), stretch(0.95));

            let density = texels.iter().map(|(area, _, density)| (*area, *density)).collect::<Vec<_>>();
            let (small, large) = (by_area(density.clone(), 0.05), by_area(density, 0.95));
            assert!(large < small * 1.1, "{id}/{material}: texels {small} to {large} across");
        }

        // Only the middle of the tube can have perfectly square texels
        let torus = texels(&torus(1.0, 0.35, 128, 48), 0);
        let stretch = by_area(torus.iter().map(|(area, stretch, _)| (*area, *stretch)).collect(), 0.5);
        assert!(stretch < 1.3, "torus texels stretched {stretch}");
    }

    #[test]
    fn scaling_a_rounded_box_preserves_its_tessellation() {
        let unit = rounded_box(Vec3::ONE, 0.15);
        let scale = 4.0;

        let larger = rounded_box(Vec3::splat(scale), 0.15 * scale);

        assert_eq!(larger.triangle_count(), unit.triangle_count());
        assert!(larger.positions.iter().zip(&unit.positions).all(|(large, small)| *large == *small * scale));
        assert_eq!(larger.uvs, unit.uvs);
    }

    #[test]
    fn rounded_cube_bevel_stays_within_a_pixel_of_the_arc_at_2k() {
        let radius = 0.15;
        let mesh = rounded_box(Vec3::ONE, radius);
        let inner = 1.0 - radius;
        let on_rim = |p: Vec3| p.x >= inner && p.y >= inner && p.z.abs() < inner;
        let mut worst = 0.0_f32;
        for &[a, b, c] in mesh.indices.as_chunks::<3>().0 {
            for (a, b) in [(a, b), (b, c), (c, a)] {
                let (p, q) = (mesh.positions[a as usize], mesh.positions[b as usize]);
                if on_rim(p) && on_rim(q) {
                    let midpoint = (p + q) * 0.5;
                    let distance = (midpoint.x - inner).hypot(midpoint.y - inner);
                    worst = worst.max(radius - distance);
                }
            }
        }
        let pixel = 2.0 / 2048.0;

        assert!(worst > 0.0 && worst < pixel, "bevel silhouette deviates by {} pixels", worst / pixel);
    }

    /// The relief welds seam copies on a 0.1 mm grid: after subdividing, both faces at an edge of a
    /// box still give their copies the same spot, so no edge stays open
    #[test]
    fn subdivided_box_faces_stay_joined_at_their_edges() {
        for (name, mut mesh, splits) in [("rounded box", rounded_box(Vec3::ONE, 0.15), 2), ("cube", cube(1.0), 3)] {
            for _ in 0..splits {
                mesh = mesh.subdivided();
            }

            let spot = |i: u32| (mesh.positions[i as usize] * 1e4).round().as_ivec3().to_array();
            let mut uses = std::collections::HashMap::new();
            for &[a, b, c] in mesh.indices.as_chunks::<3>().0 {
                for (from, to) in [(a, b), (b, c), (c, a)] {
                    let (from, to) = (spot(from), spot(to));
                    *uses.entry((from.min(to), from.max(to))).or_insert(0usize) += 1;
                }
            }

            assert!(uses.values().all(|&count| count == 2), "{name} has an open seam");
        }
    }

    #[test]
    fn material_ball_has_two_materials() {
        let m = material_ball();
        assert_eq!(m.materials, vec!["Ball".to_string(), "Base".to_string()]);
        assert!(m.triangles_of(0).count() > 0 && m.triangles_of(1).count() > 0);
    }
}

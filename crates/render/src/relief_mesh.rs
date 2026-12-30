//! The subdivided mesh a relief raises, which of its vertices share a spot and the layout of its
//! tree. None of it depends on the height, so a height edit only samples, offsets and sums over
//! kept arrays and refits the kept tree.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use craft_texture::Image;
use materialcraft_geom::bvh::BvhLayout;
use materialcraft_geom::glam::Vec3;
use materialcraft_geom::{Bvh, Mesh};
use rayon::prelude::*;

use crate::{Displacement, MAX_RELIEF_TRIANGLES, RELIEF_HEIGHT_SIDE};

#[cfg(test)]
thread_local! {
    /// Relief meshes built on this thread
    static BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A base mesh subdivided for a relief, with its vertices grouped by spot
pub(crate) struct ReliefMesh {
    /// Parts each edge of the base mesh is split into
    pub(crate) factor: usize,
    /// The subdivided mesh, with a normal per vertex
    pub(crate) mesh: Arc<Mesh>,
    /// Spot of each vertex: vertices at the same spot (to 0.1 mm) are one point of the surface
    pub(crate) spot_of: Vec<u32>,
    /// Where each spot's samplers start in `samplers`, plus the end
    pub(crate) sampler_starts: Vec<u32>,
    /// Vertices that sample the height (those with a normal and a UV) by spot, each spot's in vertex order
    pub(crate) samplers: Vec<u32>,
    /// Unit sum of each spot's sampler normals: the direction the spot moves
    pub(crate) directions: Vec<Vec3>,
    /// Where each spot's corners start in `corners`, plus the end
    pub(crate) corner_starts: Vec<u32>,
    /// Corners of complete triangles (`3 × triangle + corner`) by spot, each spot's in triangle order
    pub(crate) corners: Vec<u32>,
    /// Nodes and triangle order of the tree over `mesh`, built when the first raised mesh needs a tree
    layout: OnceLock<BvhLayout>,
    /// All of the above on the device of the last relief raised there
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) on_device: std::sync::Mutex<Option<Arc<crate::gpu_viewport::relief::ReliefTopology>>>,
}

impl ReliefMesh {
    /// `base` with a normal per vertex, its edges split into `factor` parts, its vertices grouped by spot
    pub(crate) fn new(base: &Mesh, factor: usize) -> ReliefMesh {
        #[cfg(test)]
        BUILDS.with(|builds| builds.set(builds.get() + 1));

        let mut mesh = base.clone();
        if mesh.normals.len() != mesh.positions.len() {
            mesh.compute_normals();
        }

        if factor > 1 {
            mesh = mesh.subdivided_into(factor);
        }

        // Quantize coincident seams to the same 0.1 mm spot
        const SPOTS_PER_UNIT: f32 = 1e4;
        let mut numbers: HashMap<[i32; 3], u32> = HashMap::with_capacity(mesh.positions.len());
        let spot_of: Vec<u32> = mesh
            .positions
            .iter()
            .map(|p| {
                let next = numbers.len() as u32;
                *numbers.entry((*p * SPOTS_PER_UNIT).round().as_ivec3().to_array()).or_insert(next)
            })
            .collect();
        let spots = numbers.len();
        drop(numbers);

        // Only vertices with a normal and a UV sample the height
        let spot = spot_of.as_slice();
        let sampling = mesh.positions.len().min(mesh.normals.len()).min(mesh.uvs.len()) as u32;
        let (sampler_starts, samplers) = grouped(spots, move || (0..sampling).map(move |v| (spot[v as usize], v)));
        let directions: Vec<Vec3> = (0..spots)
            .into_par_iter()
            .map(|s| group(&sampler_starts, &samplers, s).iter().fold(Vec3::ZERO, |sum, &v| sum + mesh.normals[v as usize]).normalize_or_zero())
            .collect();

        // Triangles with a missing corner have no face
        let (vertices, triangles) = (mesh.positions.len(), mesh.indices.as_chunks::<3>().0);
        let (corner_starts, corners) = grouped(spots, move || {
            let complete = triangles.iter().enumerate().filter(move |(_, t)| t.iter().all(|&i| (i as usize) < vertices));
            complete.flat_map(move |(t, corners)| (0..3).map(move |k| (spot[corners[k] as usize], (3 * t + k) as u32)))
        });

        ReliefMesh {
            factor,
            mesh: Arc::new(mesh),
            spot_of,
            sampler_starts,
            samplers,
            directions,
            corner_starts,
            corners,
            layout: OnceLock::new(),
            #[cfg(not(target_arch = "wasm32"))]
            on_device: std::sync::Mutex::default(),
        }
    }

    /// The mesh moved along its spots' normals by `depth × (height − level)`. With `shade_relief`
    /// the normals are those of the moved surface, shared per spot, and the tangents are cleared.
    /// Sums run in the same order as a vertex-by-vertex, triangle-by-triangle pass, so the result
    /// does not depend on the thread count.
    pub(crate) fn raise(&self, height: &Image, displacement: &Displacement) -> Mesh {
        let offsets = self.spot_offsets(height, displacement);
        let mut mesh = Mesh::clone(&self.mesh);
        move_spots(&mut mesh, &self.spot_of, &offsets);
        drop(offsets);

        if displacement.shade_relief {
            shade_spots(&mut mesh, &self.spot_of, &self.corner_starts, &self.corners);
        }

        mesh
    }

    /// [`ReliefMesh::raise`] for a mesh that is not kept: the subdivided mesh is moved instead of
    /// copied and the sampler arrays are released before the face normals, so a one-off relief
    /// holds one mesh at a time.
    pub(crate) fn into_raised(self, height: &Image, displacement: &Displacement) -> Mesh {
        let offsets = self.spot_offsets(height, displacement);
        let ReliefMesh { mesh, spot_of, sampler_starts, samplers, directions, corner_starts, corners, layout, .. } = self;
        drop((sampler_starts, samplers, directions, layout));

        // Only a kept relief shares its mesh, so a one-off one takes it without a copy
        let mut mesh = Arc::unwrap_or_clone(mesh);
        move_spots(&mut mesh, &spot_of, &offsets);
        drop(offsets);

        if displacement.shade_relief {
            shade_spots(&mut mesh, &spot_of, &corner_starts, &corners);
        }

        mesh
    }

    /// How far each spot moves: along its direction by the mean height of its samplers; a spot
    /// without samplers stays
    fn spot_offsets(&self, height: &Image, displacement: &Displacement) -> Vec<Vec3> {
        // Pre-filtered so detail finer than the mesh (left to the normal map) does not spike the silhouette
        let height = height.resize(height.width().min(RELIEF_HEIGHT_SIDE), height.height().min(RELIEF_HEIGHT_SIDE), true);
        let level = if displacement.level.is_finite() { displacement.level.clamp(0.0, 1.0) } else { 0.0 };
        let depth = if displacement.depth.is_finite() { displacement.depth } else { 0.0 };
        let repeats = displacement.repeats.map(|repeats| if repeats.is_finite() { repeats.max(0.01) } else { 1.0 });

        let uvs = &self.mesh.uvs;
        (0..self.directions.len())
            .into_par_iter()
            .map(|s| {
                let samplers = group(&self.sampler_starts, &self.samplers, s);
                if samplers.is_empty() {
                    return Vec3::ZERO;
                }

                let sum = samplers.iter().fold(0.0f32, |sum, &v| {
                    let uv = uvs[v as usize];
                    sum + height.sample_gray(uv.x * repeats[0], uv.y * repeats[1], true)
                });
                self.directions[s] * depth * (sum / samplers.len() as f32 - level)
            })
            .collect()
    }

    /// The tree over `raised`, a mesh [`ReliefMesh::raise`] gave: the tree of the unraised mesh,
    /// built once, with its boxes refitted to the raised positions. Its splits do not depend on
    /// the height, so the same height gives the same tree whichever heights came before.
    pub(crate) fn tree(&self, raised: &Mesh) -> Bvh {
        self.layout().refit(raised).unwrap_or_else(|| Bvh::new(raised))
    }

    /// Nodes and triangle order of the tree over the unraised mesh, built on the first call
    pub(crate) fn layout(&self) -> &BvhLayout {
        self.layout.get_or_init(|| Bvh::new(&self.mesh).into_layout())
    }
}

/// Split each edge into as many parts as both the requested budget and the relief ceiling
/// allow. A factor of one preserves the source mesh even when it already exceeds the budget
pub(crate) fn subdivision_factor(base: &Mesh, max_triangles: usize) -> usize {
    // Only complete triangles are split
    let complete = base.indices.as_chunks::<3>().0.iter().filter(|t| t.iter().all(|&i| (i as usize) < base.positions.len())).count();
    if complete == 0 {
        return 1;
    }

    (max_triangles.min(MAX_RELIEF_TRIANGLES) / complete).isqrt().max(1)
}

/// Move every vertex by its spot's offset
fn move_spots(mesh: &mut Mesh, spot_of: &[u32], offsets: &[Vec3]) {
    mesh.positions.par_iter_mut().zip(spot_of.par_iter()).for_each(|(p, &s)| *p += offsets[s as usize]);
}

/// Give the moved surface its own normals, shared per spot so seams don't show, and clear the tangents
fn shade_spots(mesh: &mut Mesh, spot_of: &[u32], corner_starts: &[u32], corners: &[u32]) {
    let positions = &mesh.positions;
    let faces: Vec<Vec3> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .par_iter()
        .map(|t| match (positions.get(t[0] as usize), positions.get(t[1] as usize), positions.get(t[2] as usize)) {
            (Some(a), Some(b), Some(c)) => (*b - *a).cross(*c - *a),
            _ => Vec3::ZERO,
        })
        .collect();
    let spots = corner_starts.len().saturating_sub(1);
    let normals: Vec<Option<Vec3>> = (0..spots)
        .into_par_iter()
        .map(|s| group(corner_starts, corners, s).iter().fold(Vec3::ZERO, |sum, &corner| sum + faces[corner as usize / 3]).try_normalize())
        .collect();
    drop(faces);

    mesh.normals.par_iter_mut().zip(spot_of.par_iter()).for_each(|(n, &s)| {
        if let Some(normal) = normals[s as usize] {
            *n = normal;
        }
    });
    mesh.tangents.clear();
}

/// A counting sort of `(spot, item)` pairs that keeps each spot's items in the order given: the
/// start of each spot's items (plus the end) and the items
fn grouped<I: Iterator<Item = (u32, u32)>>(spots: usize, pairs: impl Fn() -> I) -> (Vec<u32>, Vec<u32>) {
    let mut starts = vec![0u32; spots + 1];
    for (spot, _) in pairs() {
        starts[spot as usize + 1] += 1;
    }
    let mut sum = 0;
    for start in &mut starts {
        sum += *start;
        *start = sum;
    }

    let mut fill = starts.clone();
    let mut items = vec![0u32; sum as usize];
    for (spot, item) in pairs() {
        let at = &mut fill[spot as usize];
        items[*at as usize] = item;
        *at += 1;
    }

    (starts, items)
}

/// The items of spot `s`
fn group<'a>(starts: &[u32], items: &'a [u32], s: usize) -> &'a [u32] {
    &items[starts[s] as usize..starts[s + 1] as usize]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Relief, Scene, builtin_mesh, relief_triangles};
    use materialcraft_geom::Hit;
    use materialcraft_geom::primitives::BUILTINS;
    use materialcraft_geom::view::View3d;

    /// The relief as it was built before its spots were kept: a subdivision and two hash maps per height edit
    fn raised_with_hash_maps(base: &Mesh, height: &Image, displacement: &Displacement) -> Mesh {
        let mut mesh = base.clone();
        if mesh.normals.len() != mesh.positions.len() {
            mesh.compute_normals();
        }
        let factor = subdivision_factor(base, displacement.max_triangles);
        if factor > 1 {
            mesh = mesh.subdivided_into(factor);
        }

        let height = height.resize(height.width().min(512), height.height().min(512), true);
        let level = if displacement.level.is_finite() { displacement.level.clamp(0.0, 1.0) } else { 0.0 };
        let depth = if displacement.depth.is_finite() { displacement.depth } else { 0.0 };
        let repeats = displacement.repeats.map(|repeats| if repeats.is_finite() { repeats.max(0.01) } else { 1.0 });

        let spots: Vec<[i32; 3]> = mesh.positions.iter().map(|p| (*p * 1e4).round().as_ivec3().to_array()).collect();
        let mut spot_sums: HashMap<[i32; 3], (Vec3, f32, f32)> = HashMap::new();
        for ((spot, n), uv) in spots.iter().zip(&mesh.normals).zip(&mesh.uvs) {
            let (normal_sum, height_sum, count) = spot_sums.entry(*spot).or_default();
            *normal_sum += *n;
            *height_sum += height.sample_gray(uv.x * repeats[0], uv.y * repeats[1], true);
            *count += 1.0;
        }
        let offsets: Vec<Vec3> =
            spots.iter().map(|spot| spot_sums.get(spot).map_or(Vec3::ZERO, |(n, h, count)| n.normalize_or_zero() * depth * (h / count - level))).collect();

        if displacement.shade_relief {
            let moved = |i: u32| mesh.positions.get(i as usize).zip(offsets.get(i as usize)).map(|(p, o)| *p + *o);
            let mut face_sums: HashMap<[i32; 3], Vec3> = HashMap::new();
            for triangle in mesh.indices.as_chunks::<3>().0 {
                let (Some(a), Some(b), Some(c)) = (moved(triangle[0]), moved(triangle[1]), moved(triangle[2])) else { continue };
                let face = (b - a).cross(c - a);
                for spot in triangle.iter().filter_map(|&i| spots.get(i as usize)) {
                    *face_sums.entry(*spot).or_default() += face;
                }
            }
            for (spot, n) in spots.iter().zip(mesh.normals.iter_mut()) {
                if let Some(sum) = face_sums.get(spot).and_then(|s| s.try_normalize()) {
                    *n = sum;
                }
            }
            mesh.tangents.clear();
        }

        for (p, offset) in mesh.positions.iter_mut().zip(&offsets) {
            *p += *offset;
        }

        mesh
    }

    fn height() -> Image {
        Image::gray(96, 64, |x, y| ((x * 7 + y * 13) % 41) as f32 / 40.0)
    }

    #[test]
    fn subdivision_stops_at_the_relief_limit() {
        let base = builtin_mesh("cube");

        let factor = subdivision_factor(&base, usize::MAX);

        let triangles = |factor: usize| base.triangle_count() * factor * factor;
        assert!(triangles(factor) <= materialcraft_geom::MAX_TRIANGLES);
        assert!(triangles(factor) <= MAX_RELIEF_TRIANGLES && triangles(factor + 1) > MAX_RELIEF_TRIANGLES);
        assert_eq!(subdivision_factor(&base, base.triangle_count() - 1), 1);
    }

    /// Each tessellation choice splits every built-in mesh into more triangles than the choice
    /// below it, unless the mesh is already larger than the smallest choice's budget
    #[test]
    fn each_tessellation_choice_splits_finer() {
        let budgets: Vec<usize> =
            View3d::TESSELLATIONS.iter().map(|&choice| relief_triangles(&View3d { tessellation: choice as f32, ..View3d::default() })).collect();

        for (id, _) in BUILTINS {
            let base = builtin_mesh(id);
            if base.triangle_count() > budgets[0] {
                continue;
            }

            let triangles: Vec<usize> = budgets.iter().map(|&budget| base.triangle_count() * subdivision_factor(&base, budget).pow(2)).collect();

            assert!(triangles.windows(2).all(|pair| pair[0] < pair[1]), "{id}: {triangles:?}");
            assert!(triangles.iter().zip(&budgets).all(|(triangles, budget)| triangles <= budget), "{id}: {triangles:?} over {budgets:?}");
        }
    }

    /// Every built-in mesh at the view's default budget, and a mesh with a broken triangle and UVs
    /// on only some vertices, raise to exactly the hash-map result, with the moved surface's
    /// normals and with the original ones
    #[test]
    fn kept_spots_raise_exactly_like_the_hash_map_build() {
        let height = height();
        let budget = relief_triangles(&View3d::default());
        let mut partial = builtin_mesh("cube");
        partial.uvs.truncate(partial.uvs.len() / 2);
        partial.indices.extend([0, 1, 9999]);
        let cases = BUILTINS.iter().map(|(id, _)| (*id, builtin_mesh(id), budget)).chain([("partial", partial.clone(), 0), ("partial", partial, budget)]);

        for (id, base, max_triangles) in cases {
            let kept = ReliefMesh::new(&base, subdivision_factor(&base, max_triangles));
            for shade_relief in [false, true] {
                let displacement = Displacement { depth: 0.07, level: 0.3, repeats: [1.5, 2.0], max_triangles, shade_relief };

                let raised = kept.raise(&height, &displacement);

                assert!(raised == raised_with_hash_maps(&base, &height, &displacement), "{id} at {max_triangles} triangles, shade_relief {shade_relief}");
            }

            // The one-off relief, which consumes the subdivided mesh, raises the same
            let displacement = Displacement { depth: 0.07, level: 0.3, repeats: [1.5, 2.0], max_triangles, shade_relief: true };
            let shaded = kept.raise(&height, &displacement);

            assert!(kept.into_raised(&height, &displacement) == shaded, "{id} at {max_triangles} triangles: the consumed mesh raised differently");
        }
    }

    /// At the view's default budget the rounded cube's flat faces are tessellated at least as
    /// finely as the sphere, whose height map texels are about as large
    #[test]
    fn rounded_cube_flats_are_tessellated_like_the_sphere() {
        let budget = relief_triangles(&View3d::default());
        let longest_edge = |id: &str, flats_only: bool| {
            let base = builtin_mesh(id);
            let relief = ReliefMesh::new(&base, subdivision_factor(&base, budget));
            let mesh = &relief.mesh;
            let flat = |corners: &&[u32; 3]| corners.iter().all(|&i| mesh.normals[i as usize].abs().max_element() > 0.9999);
            mesh.indices
                .as_chunks::<3>()
                .0
                .iter()
                .filter(|corners| !flats_only || flat(corners))
                .flat_map(|&[a, b, c]| [(a, b), (b, c), (c, a)])
                .map(|(a, b)| mesh.positions[a as usize].distance(mesh.positions[b as usize]))
                .fold(0.0f32, f32::max)
        };

        let (flats, sphere) = (longest_edge("rounded_cube", true), longest_edge("sphere", false));

        assert!(flats > 0.0 && flats <= sphere, "rounded cube flats {flats} against sphere {sphere}");
    }

    /// A second height edit on the same scene and budget does not subdivide again and gives the fresh result
    #[test]
    fn a_second_height_edit_reuses_the_subdivided_mesh() {
        let scene = Scene::builtin("sphere");
        let relief = Relief { depth: 0.05, level: 0.5 };
        let budget = relief_triangles(&View3d::default());
        let second = Image::gray(32, 32, |x, _| x as f32 / 31.0);
        let before = BUILDS.with(std::cell::Cell::get);

        scene.with_changing_height(&height(), true, relief, [1.0; 2], budget).unwrap();
        let raised = scene.with_changing_height(&second, true, relief, [1.0; 2], budget).unwrap();

        assert_eq!(BUILDS.with(std::cell::Cell::get) - before, 1, "the second edit subdivided again");
        let displacement =
            Displacement { depth: relief.depth * scene.radius, level: relief.level, repeats: [1.0; 2], max_triangles: budget, shade_relief: false };
        assert!(raised.mesh.positions == raised_with_hash_maps(&scene.mesh, &second, &displacement).positions);
    }

    /// A number in [0, 1) from `seed`: an integer hash, so rays can be made in any order
    fn unit(seed: u32) -> f32 {
        let mut x = seed.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
        x ^= x >> 16;
        x = x.wrapping_mul(0x7FEB_352D);
        x ^= x >> 15;
        x = x.wrapping_mul(0x846C_A68B);
        x ^= x >> 16;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Every built-in mesh's relief, raised by the largest height scale the view allows, from the
    /// unraised mesh its tree layout was built on: on 100k rays from all sides into the bounds
    /// (a quarter beyond them on each side, so rays also miss), the refitted tree gives the closest
    /// hit and the occlusion of a tree built fresh on the raised mesh. Closest hits match bit for
    /// bit, except that next to a shared edge either triangle may be reported at nearly the same
    /// distance (a hit in the edge slack can lie just outside its leaf's box, as in the tree's own
    /// brute-force test); exact ties fall under that too
    #[test]
    fn refitted_tree_hits_like_a_fresh_build() {
        const RAYS: u32 = 100_000;
        let height = height();
        let budget = relief_triangles(&View3d::default());

        for (id, _) in BUILTINS {
            let base = builtin_mesh(id);
            let (lo, hi) = base.bounds();
            let depth = *View3d::HEIGHT_SCALE.end() * (hi - lo).length() * 0.5;
            let kept = ReliefMesh::new(&base, subdivision_factor(&base, budget));
            let raised = kept.raise(&height, &Displacement { depth, level: 0.0, repeats: [1.0; 2], max_triangles: budget, shade_relief: false });

            let (refitted, fresh) = (kept.tree(&raised), Bvh::new(&raised));

            assert_eq!(refitted.triangle_order(), Bvh::new(&kept.mesh).triangle_order(), "{id}: the tree was not refitted from the unraised one");

            let (lo, hi) = raised.bounds();
            let (center, size) = ((lo + hi) * 0.5, hi - lo);
            let outcomes: Vec<(bool, bool, Option<String>)> = (0..RAYS)
                .into_par_iter()
                .map(|i| {
                    let r = |k: u32| unit(6 * i + k);
                    let (z, angle) = (2.0 * r(0) - 1.0, std::f32::consts::TAU * r(1));
                    let around = Vec3::new((1.0 - z * z).sqrt() * angle.cos(), (1.0 - z * z).sqrt() * angle.sin(), z);
                    let origin = center + around * size.length();
                    let target = center + (Vec3::new(r(2), r(3), r(4)) - 0.5) * size * 1.5;
                    let direction = (target - origin).normalize();
                    let reach = (target - origin).length() * (0.5 + r(5));

                    let closest = (refitted.closest(origin, direction, f32::MAX), fresh.closest(origin, direction, f32::MAX));
                    let occluded = (refitted.occluded(origin, direction, reach), fresh.occluded(origin, direction, reach));

                    let bits = |hit: Option<Hit>| hit.map(|h| (h.t.to_bits(), h.tri, h.u.to_bits(), h.v.to_bits()));
                    let same = match closest {
                        (Some(a), Some(b)) if a.tri != b.tri => (a.t - b.t).abs() < 1e-4,
                        (a, b) => bits(a) == bits(b),
                    };
                    let mismatch =
                        (!same || occluded.0 != occluded.1).then(|| format!("ray {i} from {origin} along {direction}: {closest:?}, occluded {occluded:?}"));
                    (closest.1.is_some(), occluded.1, mismatch)
                })
                .collect();

            let mismatches: Vec<&String> = outcomes.iter().filter_map(|(_, _, mismatch)| mismatch.as_ref()).collect();
            assert!(mismatches.is_empty(), "{id}: {} of {RAYS} rays differ, first {:?}", mismatches.len(), &mismatches[..mismatches.len().min(5)]);

            let (hits, occluded) = (outcomes.iter().filter(|o| o.0).count(), outcomes.iter().filter(|o| o.1).count());
            assert!(0 < hits && hits < RAYS as usize && 0 < occluded && occluded < RAYS as usize, "{id}: {hits} hits, {occluded} occluded");
        }
    }
}

//! The internal triangle mesh.

use std::cmp::Ordering;

use glam::{Vec2, Vec3, Vec4};
use rayon::prelude::*;

use crate::{GeomError, Result};

mod edge_split;
use edge_split::EdgeSplit;

/// A contiguous index range drawn with one material.
#[derive(Clone, Debug, PartialEq)]
pub struct SubMesh {
    pub name: String,
    pub material: usize,
    /// First index (into [`Mesh::indices`]) and index count.
    pub start: u32,
    pub count: u32,
}

/// A material's base color (what a color-map bake transfers): `factor` (linear RGBA) times an
/// optional texture sampled at the mesh UVs.
#[derive(Clone, Debug, PartialEq)]
pub struct BaseColor {
    pub factor: Vec4,
    pub width: u32,
    pub height: u32,
    /// `width × height` RGBA8 texels (color sRGB-encoded, alpha linear), rows top → bottom like
    /// the UVs' v; empty without a texture.
    pub texels: Vec<[u8; 4]>,
}

/// Triangle mesh in world space. UVs use the glTF convention (origin top-left, v down).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    /// xyz tangent, w bitangent sign.
    pub tangents: Vec<Vec4>,
    pub uvs: Vec<Vec2>,
    /// RGBA vertex colors in 0..1 (glTF: linear; OBJ, PLY: as stored): one per vertex, or empty.
    pub colors: Vec<Vec4>,
    pub indices: Vec<u32>,
    /// Index ranges per material and part (node / object); `name` is the part name.
    pub submeshes: Vec<SubMesh>,
    pub materials: Vec<String>,
}

/// Hard cap on mesh size accepted from files (triangles).
pub const MAX_TRIANGLES: usize = 20_000_000;

impl Mesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// Axis-aligned bounds (zero box for an empty mesh).
    pub fn bounds(&self) -> (Vec3, Vec3) {
        if self.positions.is_empty() {
            return (Vec3::ZERO, Vec3::ZERO);
        }

        self.positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
    }

    /// Bounding-sphere radius around the bounds center (at least a small epsilon).
    pub fn radius(&self) -> f32 {
        let (lo, hi) = self.bounds();
        ((hi - lo).length() * 0.5).max(1e-4)
    }

    /// Vertex indices of triangle `t`.
    pub fn tri(&self, t: usize) -> Option<[usize; 3]> {
        let i = self.indices.get(t * 3..t * 3 + 3)?;
        Some([i[0] as usize, i[1] as usize, i[2] as usize])
    }

    /// Material of triangle `t`.
    pub fn material_of(&self, t: usize) -> Option<usize> {
        let idx = (t * 3) as u32;
        self.submeshes.iter().find(|s| idx >= s.start && idx < s.start.saturating_add(s.count)).map(|s| s.material)
    }

    /// Triangle index range belonging to material `m` (all submeshes of that material).
    pub fn triangles_of(&self, m: usize) -> impl Iterator<Item = usize> + '_ {
        self.submeshes.iter().filter(move |s| s.material == m).flat_map(|s| (s.start / 3) as usize..((s.start + s.count) / 3) as usize)
    }

    /// Check that attribute arrays agree and every index is in range.
    pub fn validate(&self) -> Result<()> {
        let n = self.positions.len();
        if self.normals.len() != n || self.uvs.len() != n || self.tangents.len() != n {
            return Err(GeomError::Invalid(format!(
                "attribute counts differ: {} positions, {} normals, {} uvs, {} tangents",
                n,
                self.normals.len(),
                self.uvs.len(),
                self.tangents.len()
            )));
        }

        if !self.colors.is_empty() && self.colors.len() != n {
            return Err(GeomError::Invalid(format!("{} vertex colors for {n} vertices", self.colors.len())));
        }

        if !self.indices.len().is_multiple_of(3) {
            return Err(GeomError::Invalid("index count is not a multiple of 3".into()));
        }

        if self.triangle_count() > MAX_TRIANGLES {
            return Err(GeomError::Invalid(format!("mesh has more than {MAX_TRIANGLES} triangles")));
        }

        if let Some(bad) = self.indices.iter().find(|i| **i as usize >= n) {
            return Err(GeomError::Invalid(format!("index {bad} out of range ({n} vertices)")));
        }

        if self.positions.iter().any(|p| !p.is_finite()) {
            return Err(GeomError::Invalid("mesh has non-finite positions".into()));
        }

        for s in &self.submeshes {
            if s.start as usize + s.count as usize > self.indices.len() || s.material >= self.materials.len().max(1) {
                return Err(GeomError::Invalid(format!("submesh {} is out of range", s.name)));
            }
        }

        Ok(())
    }

    /// Area-weighted smooth normals over the index buffer.
    pub fn compute_normals(&mut self) {
        let mut n = vec![Vec3::ZERO; self.positions.len()];
        for t in self.indices.as_chunks::<3>().0 {
            let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
            let (Some(pa), Some(pb), Some(pc)) = (self.positions.get(a), self.positions.get(b), self.positions.get(c)) else { continue };
            let face = (*pb - *pa).cross(*pc - *pa);
            for v in [a, b, c] {
                if let Some(x) = n.get_mut(v) {
                    *x += face;
                }
            }
        }

        self.normals = n.into_iter().map(|v| v.try_normalize().unwrap_or(Vec3::Y)).collect();
    }

    /// MikkTSpace tangents (falls back to per-triangle tangents if generation fails).
    pub fn compute_tangents(&mut self) {
        self.tangents = vec![Vec4::new(1.0, 0.0, 0.0, 1.0); self.positions.len()];
        if self.normals.len() != self.positions.len() {
            self.compute_normals();
        }
        if self.uvs.len() != self.positions.len() {
            self.uvs = vec![Vec2::ZERO; self.positions.len()];
        }

        // mikktspace crashes (out-of-bounds) when every triangle is degenerate; skip it then
        let usable = !crate::unwrap::all_triangles_degenerate(self);
        let mut g = Mikk { mesh: self };
        if !usable || !mikktspace::generate_tangents(&mut g) {
            self.simple_tangents();
        }

        for (t, n) in self.tangents.iter_mut().zip(&self.normals) {
            // Orthonormalize against the normal; repair degenerate results
            let v = t.truncate();
            let o = (v - *n * n.dot(v)).try_normalize().unwrap_or_else(|| n.any_orthonormal_vector());
            *t = o.extend(if t.w < 0.0 { -1.0 } else { 1.0 });
        }
    }

    fn simple_tangents(&mut self) {
        let mut acc = vec![Vec3::ZERO; self.positions.len()];
        for t in self.indices.as_chunks::<3>().0 {
            let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
            let (Some(pa), Some(pb), Some(pc)) = (self.positions.get(a), self.positions.get(b), self.positions.get(c)) else { continue };
            let (Some(ua), Some(ub), Some(uc)) = (self.uvs.get(a), self.uvs.get(b), self.uvs.get(c)) else { continue };
            let (e1, e2) = (*pb - *pa, *pc - *pa);
            let (d1, d2) = (*ub - *ua, *uc - *ua);
            let r = d1.x * d2.y - d2.x * d1.y;
            if r.abs() < 1e-12 {
                continue;
            }

            let tan = (e1 * d2.y - e2 * d1.y) / r;
            for v in [a, b, c] {
                if let Some(x) = acc.get_mut(v) {
                    *x += tan;
                }
            }
        }

        self.tangents = acc.into_iter().map(|t| t.try_normalize().unwrap_or(Vec3::X).extend(1.0)).collect();
    }

    /// The UV tiles material `m` covers: integer parts of its triangles' UV centroids (v down),
    /// ascending. Non-finite UVs are skipped.
    pub fn uv_tiles(&self, m: usize) -> std::collections::BTreeSet<(i32, i32)> {
        self.triangles_of(m)
            .filter_map(|t| {
                let [a, b, c] = self.tri(t)?;
                let uv = (*self.uvs.get(a)? + *self.uvs.get(b)? + *self.uvs.get(c)?) / 3.0;
                uv.is_finite().then(|| (uv.x.floor() as i32, uv.y.floor() as i32))
            })
            .collect()
    }

    /// Remap the UVs of material `m`'s triangles with `f`. Vertices they share with other
    /// materials are duplicated first, so the other triangles keep their UVs.
    pub fn map_material_uvs(&mut self, m: usize, f: impl Fn(Vec2) -> Vec2) {
        self.map_material_uvs_with(m, |_, uv| f(uv));
    }

    /// [`Mesh::map_material_uvs`] where `f` also gets the UV centroid of the first of the
    /// material's triangles using the vertex: piecewise maps (UV tiles of different sizes) then
    /// place a vertex on a tile border with its own triangle's tile.
    pub fn map_material_uvs_with(&mut self, m: usize, f: impl Fn(Vec2, Vec2) -> Vec2) {
        let mine: Vec<usize> = self.triangles_of(m).collect();
        let mut is_mine = vec![false; self.triangle_count()];
        for t in &mine {
            if let Some(x) = is_mine.get_mut(*t) {
                *x = true;
            }
        }

        let mut shared = vec![false; self.positions.len()];
        for (_, tri) in self.indices.as_chunks::<3>().0.iter().enumerate().filter(|(t, _)| !is_mine.get(*t).copied().unwrap_or(false)) {
            for v in tri {
                if let Some(s) = shared.get_mut(*v as usize) {
                    *s = true;
                }
            }
        }

        let mut copies = std::collections::HashMap::new();
        for k in mine.iter().flat_map(|t| t * 3..t * 3 + 3) {
            let Some(&v) = self.indices.get(k) else { continue };
            let v = if shared.get(v as usize).copied().unwrap_or(false) { *copies.entry(v).or_insert_with(|| self.duplicate_vertex(v as usize)) } else { v };
            if let Some(i) = self.indices.get_mut(k) {
                *i = v;
            }
        }

        // (vertex, centroid of its first triangle), each vertex once
        let mut verts = Vec::with_capacity(mine.len() * 3);
        for t in &mine {
            let Some(tri) = self.tri(*t) else { continue };
            let centroid = tri.iter().map(|v| self.uvs.get(*v).copied().unwrap_or_default()).sum::<Vec2>() / 3.0;
            verts.extend(tri.map(|v| (v, centroid)));
        }

        verts.sort_by_key(|(v, _)| *v);
        verts.dedup_by_key(|(v, _)| *v);
        for (v, centroid) in verts {
            if let Some(uv) = self.uvs.get_mut(v) {
                *uv = f(centroid, *uv);
            }
        }
    }

    /// Append a copy of vertex `v`; returns its index.
    fn duplicate_vertex(&mut self, v: usize) -> u32 {
        let i = self.positions.len() as u32;
        self.positions.push(self.positions.get(v).copied().unwrap_or_default());
        self.normals.push(self.normals.get(v).copied().unwrap_or(Vec3::Y));
        self.tangents.push(self.tangents.get(v).copied().unwrap_or(Vec4::new(1.0, 0.0, 0.0, 1.0)));
        self.uvs.push(self.uvs.get(v).copied().unwrap_or_default());
        if !self.colors.is_empty() {
            self.colors.push(self.colors.get(v).copied().unwrap_or(Vec4::ONE));
        }
        i
    }

    /// Append `other`, offsetting indices; its submeshes keep their material indices shifted by
    /// this mesh's material count.
    pub fn append(&mut self, other: &Mesh) {
        let base = self.positions.len() as u32;
        let ibase = self.indices.len() as u32;
        let mbase = self.materials.len();
        self.positions.extend_from_slice(&other.positions);
        self.normals.extend_from_slice(&other.normals);
        self.tangents.extend_from_slice(&other.tangents);
        self.uvs.extend_from_slice(&other.uvs);
        if !(self.colors.is_empty() && other.colors.is_empty()) {
            // Vertices of the side without colors become white
            self.colors.resize(base as usize, Vec4::ONE);
            self.colors.extend(other.colors.iter().copied().chain(std::iter::repeat(Vec4::ONE)).take(other.positions.len()));
        }
        self.indices.extend(other.indices.iter().map(|i| i + base));
        self.materials.extend(other.materials.iter().cloned());
        self.submeshes.extend(other.submeshes.iter().map(|s| SubMesh {
            name: s.name.clone(),
            material: s.material + mbase,
            start: s.start + ibase,
            count: s.count,
        }));
    }

    /// Each triangle split into four at its edge midpoints (shared edges share their midpoint);
    /// attributes are interpolated and submesh ranges keep their triangles.
    pub fn subdivided(&self) -> Mesh {
        let vertex_count = self.positions.len();
        let triangles = self.complete_triangles();

        // New vertices in the order their edge is first named, after the old ones
        let (unique_edges, mut midpoint) = shared_edges(&triangles, vertex_count);
        midpoint.iter_mut().for_each(|edge| *edge += vertex_count as u32);

        // Only complete per-vertex attributes can be interpolated
        fn with_midpoints<T: Copy + Send + Sync>(
            old: &[T],
            vertex_count: usize,
            unique_edges: &[(u32, u32)],
            midpoint: impl Fn(T, T) -> T + Sync + Send,
        ) -> Vec<T> {
            if old.len() != vertex_count {
                return old.to_vec();
            }

            let mut out = Vec::with_capacity(vertex_count + unique_edges.len());
            out.extend_from_slice(old);
            out.par_extend(unique_edges.par_iter().map(|&(a, b)| midpoint(old[a as usize], old[b as usize])));
            out
        }

        let positions = with_midpoints(&self.positions, vertex_count, &unique_edges, |a, b| (a + b) * 0.5);
        let normals = with_midpoints(&self.normals, vertex_count, &unique_edges, |a, b| (a + b).normalize_or_zero());
        let tangents = with_midpoints(&self.tangents, vertex_count, &unique_edges, |a, b| (a.truncate() + b.truncate()).normalize_or_zero().extend(a.w));
        let uvs = with_midpoints(&self.uvs, vertex_count, &unique_edges, |a, b| (a + b) * 0.5);
        let colors = with_midpoints(&self.colors, vertex_count, &unique_edges, |a, b| (a + b) * 0.5);
        drop(unique_edges);

        let mut indices = vec![0u32; triangles.len() * 12];
        indices.par_chunks_mut(12).zip(triangles.par_iter().zip(midpoint.par_chunks(3))).for_each(|(out, (&[a, b, c], m))| {
            let (ab, bc, ca) = (m[0], m[1], m[2]);
            out.copy_from_slice(&[a, ab, ca, ab, b, bc, ca, bc, c, ab, bc, ca]);
        });

        let submeshes = self.submeshes.iter().map(|s| SubMesh { start: s.start * 4, count: s.count * 4, ..s.clone() }).collect();
        Mesh { positions, normals, tangents, uvs, colors, indices, submeshes, materials: self.materials.clone() }
    }

    /// Each triangle split into `factor` × `factor` triangles at the points that divide its edges
    /// into `factor` equal parts (shared edges share their points); attributes are interpolated
    /// and submesh ranges keep their triangles. An edge's points do not depend on which way a
    /// triangle runs along it, so copies of one edge along a seam get the very same points.
    pub fn subdivided_into(&self, factor: usize) -> Mesh {
        let vertex_count = self.positions.len();
        let triangles = self.complete_triangles();
        let (edges, edge_of_slot) = shared_edges(&triangles, vertex_count);

        // Each edge's points run from its end that comes first by position
        let positions = &self.positions;
        let from_first =
            edges.par_iter().map(|&(a, b)| positions[b as usize].to_array().partial_cmp(&positions[a as usize].to_array()) != Some(Ordering::Less)).collect();
        let split = EdgeSplit::new(factor, vertex_count, &triangles, &edges, from_first, &edge_of_slot);

        let positions = split.interpolated(&self.positions, |p, w| p[0] * w[0] + p[1] * w[1] + p[2] * w[2]);
        let normals = split.interpolated(&self.normals, |n, w| (n[0] * w[0] + n[1] * w[1] + n[2] * w[2]).normalize_or_zero());
        let tangents = split
            .interpolated(&self.tangents, |t, w| (t[0].truncate() * w[0] + t[1].truncate() * w[1] + t[2].truncate() * w[2]).normalize_or_zero().extend(t[0].w));
        let uvs = split.interpolated(&self.uvs, |uv, w| uv[0] * w[0] + uv[1] * w[1] + uv[2] * w[2]);
        let colors = split.interpolated(&self.colors, |color, w| color[0] * w[0] + color[1] * w[1] + color[2] * w[2]);
        let indices = split.indices();

        let squared = split.triangles_per_triangle() as u32;
        let submeshes = self.submeshes.iter().map(|s| SubMesh { start: s.start * squared, count: s.count * squared, ..s.clone() }).collect();
        Mesh { positions, normals, tangents, uvs, colors, indices, submeshes, materials: self.materials.clone() }
    }

    /// The triangles whose three corners are vertices
    fn complete_triangles(&self) -> Vec<[u32; 3]> {
        let vertex_count = self.positions.len();
        self.indices.as_chunks::<3>().0.iter().filter(|t| t.iter().all(|&i| (i as usize) < vertex_count)).copied().collect()
    }

    /// Uniformly scale and translate so the mesh is centered with the given bounding radius.
    pub fn normalize_to(&mut self, radius: f32) {
        let (lo, hi) = self.bounds();
        let c = (lo + hi) * 0.5;
        let s = radius / self.radius();
        for p in &mut self.positions {
            *p = (*p - c) * s;
        }
    }

    /// A single-material mesh from raw attributes; computes missing normals and tangents.
    pub fn from_parts(positions: Vec<Vec3>, normals: Option<Vec<Vec3>>, uvs: Vec<Vec2>, indices: Vec<u32>, material: &str) -> Result<Mesh> {
        let count = indices.len() as u32;
        let mut m = Mesh {
            normals: normals.unwrap_or_default(),
            uvs,
            positions,
            indices,
            tangents: Vec::new(),
            colors: Vec::new(),
            submeshes: vec![SubMesh { name: material.into(), material: 0, start: 0, count }],
            materials: vec![material.into()],
        };
        if m.normals.len() != m.positions.len() {
            m.compute_normals();
        }
        m.compute_tangents();
        m.validate()?;
        Ok(m)
    }
}

/// The edges of `triangles`, each once as the first slot that names it, in that order, and the
/// number of each slot's edge in that list. Slot 3t + k is (a, b), (b, c), (c, a) of triangle t,
/// as the triangle names it.
fn shared_edges(triangles: &[[u32; 3]], vertex_count: usize) -> (Vec<(u32, u32)>, Vec<u32>) {
    let edge = |slot: usize| {
        let t = triangles[slot / 3];
        (t[slot % 3], t[(slot + 1) % 3])
    };
    let slots = triangles.len() * 3;

    // Counting sort of the slots by their lower vertex, each bucket in slot order
    let mut starts = vec![0u32; vertex_count + 1];
    for slot in 0..slots {
        let (a, b) = edge(slot);
        starts[a.min(b) as usize + 1] += 1;
    }

    let mut sum = 0;
    for start in &mut starts {
        sum += *start;
        *start = sum;
    }

    let mut fill = starts.clone();
    let mut sorted = vec![(0u32, 0u32); slots];
    for slot in 0..slots {
        let (a, b) = edge(slot);
        let at = &mut fill[a.min(b) as usize];
        sorted[*at as usize] = (a.max(b), slot as u32);
        *at += 1;
    }

    // Within each lower-vertex bucket, reuse `fill` to look up the first slot by upper vertex
    // Scan in reverse so the first slot wins, then read only entries just filled
    let mut numbers = vec![0u32; slots];
    for range in starts.windows(2) {
        let bucket = &sorted[range[0] as usize..range[1] as usize];
        for &(hi, slot) in bucket.iter().rev() {
            fill[hi as usize] = slot;
        }
        for &(hi, slot) in bucket {
            numbers[slot as usize] = fill[hi as usize];
        }
    }
    drop((sorted, starts, fill));

    // Number the edges in the order their first slot names them
    let mut unique_edges = Vec::with_capacity(slots / 2);
    for slot in 0..slots {
        let first = numbers[slot] as usize;
        numbers[slot] = if first == slot {
            unique_edges.push(edge(slot));
            (unique_edges.len() - 1) as u32
        } else {
            numbers[first]
        };
    }

    (unique_edges, numbers)
}

struct Mikk<'a> {
    mesh: &'a mut Mesh,
}

impl Mikk<'_> {
    fn vi(&self, face: usize, vert: usize) -> usize {
        self.mesh.indices.get(face * 3 + vert).copied().unwrap_or(0) as usize
    }
}

impl mikktspace::Geometry for Mikk<'_> {
    fn num_faces(&self) -> usize {
        self.mesh.indices.len() / 3
    }

    fn num_vertices_of_face(&self, _face: usize) -> usize {
        3
    }

    fn position(&self, face: usize, vert: usize) -> [f32; 3] {
        self.mesh.positions.get(self.vi(face, vert)).copied().unwrap_or_default().to_array()
    }

    fn normal(&self, face: usize, vert: usize) -> [f32; 3] {
        self.mesh.normals.get(self.vi(face, vert)).copied().unwrap_or(Vec3::Y).to_array()
    }

    fn tex_coord(&self, face: usize, vert: usize) -> [f32; 2] {
        // Flip glTF V coordinates for MikkTSpace so the bitangent points up
        let uv = self.mesh.uvs.get(self.vi(face, vert)).copied().unwrap_or_default();
        [uv.x, 1.0 - uv.y]
    }

    fn set_tangent_encoded(&mut self, tangent: [f32; 4], face: usize, vert: usize) {
        let i = self.vi(face, vert);
        if let Some(t) = self.mesh.tangents.get_mut(i) {
            *t = Vec4::from_array(tangent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad() -> Mesh {
        Mesh::from_parts(
            vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)],
            None,
            vec![Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 0.0)],
            vec![0, 1, 2, 0, 2, 3],
            "Default",
        )
        .unwrap()
    }

    #[test]
    fn normals_and_tangents_of_a_quad() {
        let m = quad();
        for n in &m.normals {
            assert!((*n - Vec3::Z).length() < 1e-5);
        }
        for t in &m.tangents {
            assert!((t.truncate() - Vec3::X).length() < 1e-4, "{t:?}");
        }
        assert_eq!(m.material_of(1), Some(0));
        assert_eq!(m.triangles_of(0).collect::<Vec<_>>(), vec![0, 1]);
    }

    #[test]
    fn subdivision_shares_edge_midpoints() {
        let m = quad().subdivided();

        // 4 corners + 5 edge midpoints (the diagonal is shared), 8 triangles
        assert_eq!((m.positions.len(), m.triangle_count()), (9, 8));
        assert_eq!(m.uvs.len(), 9);
        assert_eq!((m.submeshes[0].start, m.submeshes[0].count), (0, 24));

        m.validate().unwrap();
    }

    /// Subdivision with a hash map from edge to midpoint, numbered at first use: the reference
    /// for the vertex order and attributes.
    fn subdivided_by_hash_map(mesh: &Mesh) -> Mesh {
        let mut m = Mesh { indices: Vec::new(), ..mesh.clone() };
        let has = |len: usize| len == mesh.positions.len();
        let mut mids = std::collections::HashMap::new();
        for t in mesh.indices.as_chunks::<3>().0.iter().filter(|t| t.iter().all(|&i| (i as usize) < mesh.positions.len())) {
            let mut mid = |a: u32, b: u32| {
                *mids.entry((a.min(b), a.max(b))).or_insert_with(|| {
                    let (i, j) = (a as usize, b as usize);
                    m.positions.push((mesh.positions[i] + mesh.positions[j]) * 0.5);
                    if has(mesh.normals.len()) {
                        m.normals.push((mesh.normals[i] + mesh.normals[j]).normalize_or_zero());
                    }
                    if has(mesh.tangents.len()) {
                        let (ti, tj) = (mesh.tangents[i], mesh.tangents[j]);
                        m.tangents.push((ti.truncate() + tj.truncate()).normalize_or_zero().extend(ti.w));
                    }
                    if has(mesh.uvs.len()) {
                        m.uvs.push((mesh.uvs[i] + mesh.uvs[j]) * 0.5);
                    }
                    if has(mesh.colors.len()) {
                        m.colors.push((mesh.colors[i] + mesh.colors[j]) * 0.5);
                    }
                    (m.positions.len() - 1) as u32
                })
            };
            let [a, b, c] = *t;
            let (ab, bc, ca) = (mid(a, b), mid(b, c), mid(c, a));
            m.indices.extend_from_slice(&[a, ab, ca, ab, b, bc, ca, bc, c, ab, bc, ca]);
        }
        for s in &mut m.submeshes {
            s.start *= 4;
            s.count *= 4;
        }
        m
    }

    #[test]
    fn subdivision_matches_first_use_reference() {
        let mut colored = quad();
        colored.colors = (0..4).map(|i| Vec4::splat(i as f32 / 3.0)).collect();

        // A mirrored tangent shows which end of an edge the midpoint takes its sign from
        colored.tangents[2].w = -1.0;

        // Normals not one per vertex are kept as they are
        colored.normals.pop();
        colored.indices.extend_from_slice(&[0, 2, 99]);
        let meshes = crate::primitives::BUILTINS.iter().map(|(id, _)| crate::primitives::builtin(id).unwrap()).chain([colored]);

        for mut m in meshes {
            // Avoid a second subdivision of the high-resolution plane
            for _ in 0..2 {
                if m.triangle_count() > 200_000 {
                    break;
                }

                let expected = subdivided_by_hash_map(&m);
                m = m.subdivided();

                assert_eq!(m, expected);
            }
        }
    }

    /// Each triangle as its corners' position bits, turned to start at its smallest corner so the
    /// winding is kept, all sorted: the surface regardless of vertex and triangle order
    fn triangle_set(mesh: &Mesh) -> Vec<[[u32; 3]; 3]> {
        let mut triangles: Vec<[[u32; 3]; 3]> = (0..mesh.triangle_count())
            .filter_map(|t| mesh.tri(t))
            .map(|corners| {
                let mut bits = corners.map(|corner| mesh.positions[corner].to_array().map(|x| (x + 0.0).to_bits()));
                let smallest = (0..3).min_by_key(|&k| bits[k]).unwrap_or(0);
                bits.rotate_left(smallest);
                bits
            })
            .collect();
        triangles.sort_unstable();
        triangles
    }

    /// The meshes the edge split is checked on: the built-in meshes small enough to split several times
    fn split_meshes() -> impl Iterator<Item = (&'static str, Mesh)> {
        let built_in = crate::primitives::BUILTINS.iter().map(|(id, _)| (*id, crate::primitives::builtin(id).unwrap_or_default()));
        built_in.filter(|(_, mesh)| mesh.triangle_count() < 60_000)
    }

    #[test]
    fn splitting_edges_in_two_gives_the_midpoint_subdivision() {
        let mut colored = quad();
        colored.colors = (0..4).map(|i| Vec4::splat(i as f32 / 3.0)).collect();
        colored.normals.pop();
        colored.indices.extend_from_slice(&[0, 2, 99]);

        for (id, mesh) in split_meshes().chain([("colored", colored)]) {
            let (split, midpoints) = (mesh.subdivided_into(2), mesh.subdivided());

            assert_eq!(triangle_set(&split), triangle_set(&midpoints), "{id}");
            assert_eq!(
                (split.normals.len(), split.colors.len(), &split.submeshes),
                (midpoints.normals.len(), midpoints.colors.len(), &midpoints.submeshes),
                "{id}"
            );
        }
    }

    /// Faces that meet along a seam have their own copies of its vertices and run along it in
    /// opposite directions; split, the copies' points land on the same bits, so a relief moves
    /// them together and opens no crack
    #[test]
    fn split_seam_copies_get_the_same_points() {
        let (start, end) = (Vec3::new(0.1, 0.7, 0.3), Vec3::new(1.3, 0.2, 0.9));
        let positions = vec![start, end, Vec3::new(0.4, 1.9, 0.2), end, start, Vec3::new(1.1, -0.8, 0.6)];
        let mesh = Mesh { positions, indices: vec![0, 1, 2, 3, 4, 5], ..Mesh::default() };
        let factor = 7;

        let split = mesh.subdivided_into(factor);

        let distinct: std::collections::HashSet<[u32; 3]> = split.positions.iter().map(|p| p.to_array().map(|x| (x + 0.0).to_bits())).collect();
        let per_triangle = (factor + 1) * (factor + 2) / 2;

        assert_eq!(distinct.len(), 2 * per_triangle - (factor + 1), "the seam's points differ between its copies");
    }

    #[test]
    fn subdivision_keeps_first_use_order_and_orientation_around_a_fan() {
        let rim = 2048;
        let mut mesh = Mesh { positions: vec![Vec3::ZERO], tangents: vec![Vec3::X.extend(1.0)], ..Mesh::default() };
        for i in 0..rim {
            let (y, x) = (std::f32::consts::TAU * i as f32 / rim as f32).sin_cos();
            mesh.positions.push(Vec3::new(x, y, 0.0));
            mesh.tangents.push(Vec3::X.extend(-1.0));
            mesh.indices.extend([0, i + 1, (i + 1) % rim + 1]);
        }

        assert_eq!(mesh.subdivided(), subdivided_by_hash_map(&mesh));
    }

    #[test]
    fn validate_catches_bad_indices() {
        let mut m = quad();
        m.indices[0] = 99;
        assert!(m.validate().is_err());
        let mut m = quad();
        m.uvs.pop();
        assert!(m.validate().is_err());
    }

    #[test]
    fn append_offsets_indices_and_materials() {
        let mut a = quad();
        let b = quad();
        a.append(&b);

        assert_eq!(a.indices[6], 4);
        assert_eq!(a.submeshes[1].material, 1);
        assert_eq!(a.submeshes[1].start, 6);

        a.validate().unwrap();

        // Colors on one side only: the other side's vertices become white
        let mut red = quad();
        red.colors = vec![Vec4::new(1.0, 0.0, 0.0, 1.0); 4];
        a.append(&red);

        assert_eq!(a.colors.len(), 12);
        assert_eq!((a.colors[0], a.colors[8]), (Vec4::ONE, Vec4::new(1.0, 0.0, 0.0, 1.0)));

        a.append(&quad());

        assert_eq!(a.colors[15], Vec4::ONE);

        a.validate().unwrap();
        a.colors.pop();

        assert!(a.validate().is_err());
    }

    #[test]
    fn material_uvs_remap_and_split_shared_vertices() {
        // quad(): two triangles sharing an edge; put the second in its own material
        let mut m = quad();
        m.materials = vec!["a".into(), "b".into()];
        m.submeshes = vec![SubMesh { name: "a".into(), material: 0, start: 0, count: 3 }, SubMesh { name: "b".into(), material: 1, start: 3, count: 3 }];
        let before = m.clone();
        m.map_material_uvs(1, |uv| uv + Vec2::X);
        m.validate().unwrap();

        assert_eq!(m.vertex_count(), 6, "the two shared vertices are split");
        assert_eq!(&m.indices[..3], &before.indices[..3]);

        for k in 0..3 {
            let (old, new) = (before.indices[k] as usize, m.indices[k] as usize);

            assert_eq!(m.uvs[new], before.uvs[old], "material a keeps its UVs");

            let (old, new) = (before.indices[3 + k] as usize, m.indices[3 + k] as usize);

            assert_eq!((m.uvs[new], m.positions[new]), (before.uvs[old] + Vec2::X, before.positions[old]));
        }

        assert_eq!(m.uv_tiles(1).into_iter().collect::<Vec<_>>(), vec![(1, 0)]);
        assert_eq!(m.uv_tiles(0).into_iter().collect::<Vec<_>>(), vec![(0, 0)]);
    }
}

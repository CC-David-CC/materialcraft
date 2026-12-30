//! Bounding volume hierarchy over a mesh's triangles: closest-hit and any-hit ray casts, and
//! box queries (used by picking, baking and brush stamps).

use glam::{Vec3, Vec3A};
use rayon::prelude::*;

use crate::Mesh;

mod bvh_bounds;
mod bvh_builder;
mod bvh_descendants;
mod bvh_layout;

use bvh_bounds::BvhBounds;
use bvh_builder::BvhBuilder;

pub use bvh_layout::BvhLayout;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Node {
    lo: Vec3,
    hi: Vec3,
    /// Leaf: first triangle in `order`; inner: index of the left child (right = left + 1).
    first: u32,
    /// Triangles in a leaf; 0 for inner nodes.
    count: u32,
}

impl Node {
    fn is_leaf(&self) -> bool {
        self.count > 0
    }
}

/// A ray hit: distance, triangle and barycentrics (weights of vertices 1 and 2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub t: f32,
    pub tri: u32,
    pub u: f32,
    pub v: f32,
}

#[derive(Clone, Debug)]
pub struct Bvh {
    nodes: Vec<Node>,
    /// Triangle vertices in BVH order.
    tris: Vec<[Vec3; 3]>,
    /// Each entry of `tris` as vertex 0 and the edges to vertices 1 and 2: all the ray test reads.
    edges: Vec<[Vec3; 3]>,
    /// Original triangle index of each entry in `tris`.
    order: Vec<u32>,
}

const LEAF: usize = 4;

/// Subtrees with at least this many triangles build their two halves in parallel.
const PARALLEL_MIN_TRIANGLES: usize = 4096;

/// Traversal stack of (node, entry distance): inline for typical depths (no allocation per
/// ray), spilling to the heap for degenerate trees.
struct Stack {
    inline: [(u32, f32); 64],
    len: usize,
    spill: Vec<(u32, f32)>,
}

impl Default for Stack {
    fn default() -> Self {
        Stack { inline: [(0, 0.0); 64], len: 0, spill: Vec::new() }
    }
}

impl Stack {
    fn push(&mut self, v: (u32, f32)) {
        match self.inline.get_mut(self.len) {
            Some(slot) if self.spill.is_empty() => {
                *slot = v;
                self.len += 1;
            }
            _ => self.spill.push(v),
        }
    }

    fn pop(&mut self) -> Option<(u32, f32)> {
        self.spill.pop().or_else(|| {
            self.len = self.len.checked_sub(1)?;
            self.inline.get(self.len).copied()
        })
    }
}
const BINS: usize = 12;

fn grow(lo: &mut Vec3, hi: &mut Vec3, p: Vec3) {
    *lo = lo.min(p);
    *hi = hi.max(p);
}

/// A triangle's corners; a missing vertex counts as the origin.
fn corners(mesh: &Mesh, t: &[u32; 3]) -> [Vec3; 3] {
    t.map(|i| mesh.positions.get(i as usize).copied().unwrap_or(Vec3::ZERO))
}

/// Vertex 0 and the edges to vertices 1 and 2: what the ray test reads.
fn edges_of(t: &[Vec3; 3]) -> [Vec3; 3] {
    [t[0], t[1] - t[0], t[2] - t[0]]
}

fn area(lo: Vec3, hi: Vec3) -> f32 {
    let d = (hi - lo).max(Vec3::ZERO);
    d.x * d.y + d.y * d.z + d.z * d.x
}

impl Bvh {
    /// Nodes in depth-first order with the index after each subtree. A renderer can
    /// traverse these without a per-ray stack. Leaf ranges index `triangle_order`.
    pub fn depth_first_nodes(&self) -> Vec<(Vec3, Vec3, std::ops::Range<u32>, u32)> {
        let mut nodes = Vec::with_capacity(self.nodes.len());
        let mut stack = vec![(0, None)];
        while let Some((index, parent)) = stack.pop() {
            if let Some(parent) = parent {
                let next = nodes.len() as u32;
                let node: &mut (Vec3, Vec3, std::ops::Range<u32>, u32) = &mut nodes[parent];
                node.3 = next;
                continue;
            }

            let node = self.nodes[index];
            let next = nodes.len();
            nodes.push((node.lo, node.hi, node.first..node.first + node.count, (next + 1) as u32));
            if node.count == 0 && !self.order.is_empty() {
                stack.extend([(index, Some(next)), (node.first as usize + 1, None), (node.first as usize, None)]);
            }
        }

        nodes
    }

    pub fn triangle_order(&self) -> &[u32] {
        &self.order
    }

    pub fn new(mesh: &Mesh) -> Bvh {
        Bvh::build(mesh, PARALLEL_MIN_TRIANGLES)
    }

    /// The tree is the same for every `parallel_min`: only how much of it is built in parallel
    /// changes.
    fn build(mesh: &Mesh, parallel_min: usize) -> Bvh {
        let tris: Vec<[Vec3; 3]> = mesh.indices.as_chunks::<3>().0.par_iter().map(|t| corners(mesh, t)).collect();
        let bounds = tris
            .par_iter()
            .map(|t| {
                let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                for p in t {
                    grow(&mut lo, &mut hi, *p);
                }
                [lo, hi]
            })
            .collect();
        let centroids = tris.par_iter().map(|t| (t[0] + t[1] + t[2]) / 3.0).collect();
        let builder = BvhBuilder { bounds, centroids, parallel_min };

        let mut order: Vec<u32> = (0..tris.len() as u32).collect();
        let root = order.iter().fold(BvhBounds::EMPTY, |b, &t| b.merge(builder.of(t)));
        let below = builder.below(&mut order, 0, root);
        let mut nodes = vec![Node::default(); 1 + below.len()];
        nodes[0] = if below.len() == 0 {
            Node { lo: root.lo, hi: root.hi, first: 0, count: tris.len() as u32 }
        } else {
            Node { lo: root.lo, hi: root.hi, first: 1, count: 0 }
        };
        below.write(&mut nodes[1..], 1);
        drop(builder);

        let tris: Vec<[Vec3; 3]> = order.par_iter().map(|t| tris[*t as usize]).collect();
        let edges = tris.par_iter().map(edges_of).collect();

        Bvh { nodes, tris, edges, order }
    }

    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    /// The flattened tree (for GPU traversal), root first: bounds, then for a leaf the range
    /// `first..first + count` of [`Bvh::triangles`], for an inner node (`count` 0) the children
    /// `first` and `first + 1`.
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = (Vec3, Vec3, u32, u32)> + '_ {
        self.nodes.iter().map(|n| (n.lo, n.hi, n.first, n.count))
    }

    /// Triangle vertices in BVH order, and the original triangle index of each.
    pub fn triangles(&self) -> (&[[Vec3; 3]], &[u32]) {
        (&self.tris, &self.order)
    }

    fn slab(node: &Node, origin: Vec3A, inverse_direction: Vec3A, tmax: f32) -> Option<f32> {
        let t0 = (Vec3A::from(node.lo) - origin) * inverse_direction;
        let t1 = (Vec3A::from(node.hi) - origin) * inverse_direction;

        // A ray on the slab plane gives 0 × infinity, so that axis imposes no bound
        let open = t0.is_nan_mask() | t1.is_nan_mask();
        let entry = Vec3A::select(open, Vec3A::NEG_INFINITY, t0.min(t1)).max_element().max(0.0);
        let exit = Vec3A::select(open, Vec3A::INFINITY, t0.max(t1)).min_element().min(tmax);
        (entry <= exit).then_some(entry)
    }

    /// Möller–Trumbore, double sided, on vertex 0 and the edges to vertices 1 and 2.
    fn hit_tri(&[t0, e1, e2]: &[Vec3; 3], origin: Vec3, direction: Vec3) -> Option<(f32, f32, f32)> {
        let p = direction.cross(e2);
        let det = e1.dot(p);

        // Nearly parallel rays make the barycentric division unstable
        const MIN_DETERMINANT: f32 = 1e-12;
        if det.abs() < MIN_DETERMINANT {
            return None;
        }

        let inv = 1.0 / det;
        let s = origin - t0;

        // Allow rounding at shared edges so rays cannot slip through both triangles
        const EDGE_SLACK: f32 = 1e-5;
        let u = s.dot(p) * inv;
        if !(-EDGE_SLACK..=1.0 + EDGE_SLACK).contains(&u) {
            return None;
        }

        let q = s.cross(e1);
        let v = direction.dot(q) * inv;
        if v < -EDGE_SLACK || u + v > 1.0 + EDGE_SLACK {
            return None;
        }

        let distance = e2.dot(q) * inv;
        (distance > 0.0).then_some((distance, u, v))
    }

    fn traverse(&self, origin: Vec3, direction: Vec3, mut tmax: f32, any: bool, filter: &dyn Fn(u32) -> bool) -> Option<Hit> {
        let root = self.nodes.first().filter(|_| !self.tris.is_empty())?;
        let (ray_origin, inverse_direction) = (Vec3A::from(origin), Vec3A::ONE / Vec3A::from(direction));
        let mut best = None;
        let mut stack = Stack::default();
        stack.push((0, Self::slab(root, ray_origin, inverse_direction, tmax)?));

        // Skip unopened nodes beyond the closest hit
        while let Some((node_index, entry)) = stack.pop() {
            let Some(node) = self.nodes.get(node_index as usize).filter(|_| entry <= tmax) else { continue };
            if node.is_leaf() {
                let (first, count) = (node.first as usize, node.count as usize);
                for i in first..(first + count).min(self.edges.len()) {
                    let (Some(tri), Some(&original)) = (self.edges.get(i), self.order.get(i)) else { continue };
                    if let Some((t, u, v)) = Self::hit_tri(tri, origin, direction)
                        && t < tmax
                        && filter(original)
                    {
                        tmax = t;
                        best = Some(Hit { t, tri: original, u, v });
                        if any {
                            return best;
                        }
                    }
                }
            } else {
                let (left, right) = (node.first, node.first + 1);
                let left_entry = self.nodes.get(left as usize).and_then(|child| Self::slab(child, ray_origin, inverse_direction, tmax));
                let right_entry = self.nodes.get(right as usize).and_then(|child| Self::slab(child, ray_origin, inverse_direction, tmax));
                match (left_entry, right_entry) {
                    (Some(a), Some(b)) if a <= b => {
                        stack.push((right, b));
                        stack.push((left, a));
                    }
                    (Some(a), Some(b)) => {
                        stack.push((left, a));
                        stack.push((right, b));
                    }
                    (Some(a), None) => stack.push((left, a)),
                    (None, Some(b)) => stack.push((right, b)),
                    (None, None) => {}
                }
            }
        }

        best
    }

    /// Closest hit along `o + t·d` for `t` in (0, tmax).
    pub fn closest(&self, o: Vec3, d: Vec3, tmax: f32) -> Option<Hit> {
        self.traverse(o, d, tmax, false, &|_| true)
    }

    /// Closest hit on triangles accepted by `filter` (original triangle index).
    pub fn closest_filtered(&self, o: Vec3, d: Vec3, tmax: f32, filter: &dyn Fn(u32) -> bool) -> Option<Hit> {
        self.traverse(o, d, tmax, false, filter)
    }

    /// Whether anything is hit before `tmax` (occlusion rays).
    pub fn occluded(&self, o: Vec3, d: Vec3, tmax: f32) -> bool {
        self.traverse(o, d, tmax, true, &|_| true).is_some()
    }

    /// The point nearest to `p` within `max_dist` on a triangle accepted by `filter` (original
    /// index): a [`Hit`] with the distance in `t` and the barycentrics of vertices 1 and 2.
    pub fn nearest(&self, p: Vec3, max_dist: f32, filter: &dyn Fn(u32) -> bool) -> Option<Hit> {
        let root = self.nodes.first().filter(|_| !self.tris.is_empty() && p.is_finite())?;
        let point = Vec3A::from(p);
        let box_distance_squared = |node: &Node| (Vec3A::from(node.lo) - point).max(point - Vec3A::from(node.hi)).max(Vec3A::ZERO).length_squared();
        let (mut best_distance_squared, mut best) = (max_dist * max_dist, None);
        let mut stack = Stack::default();
        stack.push((0, box_distance_squared(root)));
        while let Some((node_index, d2)) = stack.pop() {
            let Some(node) = self.nodes.get(node_index as usize).filter(|_| d2 <= best_distance_squared) else { continue };
            if node.count > 0 {
                for i in node.first as usize..(node.first as usize + node.count as usize).min(self.tris.len()) {
                    let (Some(tri), Some(&original)) = (self.tris.get(i), self.order.get(i)) else { continue };
                    if !filter(original) {
                        continue;
                    }

                    let (q, u, v) = closest_on_triangle(p, tri);
                    let distance_squared = (q - p).length_squared();
                    if distance_squared < best_distance_squared {
                        best_distance_squared = distance_squared;
                        best = Some(Hit { t: distance_squared.sqrt(), tri: original, u, v });
                    }
                }
            } else {
                // Push the farther child first to tighten the search radius sooner
                let child = |c: u32| self.nodes.get(c as usize).map(|node| (c, box_distance_squared(node)));
                let (Some(l), Some(r)) = (child(node.first), child(node.first + 1)) else { continue };
                let (near, far) = if l.1 <= r.1 { (l, r) } else { (r, l) };
                stack.push(far);
                stack.push(near);
            }
        }

        best
    }

    /// Call `f` with every triangle (original index) whose bounds overlap the box.
    pub fn query_box(&self, lo: Vec3, hi: Vec3, mut f: impl FnMut(u32)) {
        let mut stack = vec![0u32];
        while let Some(i) = stack.pop() {
            let Some(node) = self.nodes.get(i as usize) else { continue };
            if self.tris.is_empty() || node.hi.cmplt(lo).any() || node.lo.cmpgt(hi).any() {
                continue;
            }

            if node.count > 0 {
                for k in node.first as usize..(node.first + node.count) as usize {
                    let (Some(t), Some(original)) = (self.tris.get(k), self.order.get(k)) else { continue };
                    let triangle_low = t[0].min(t[1]).min(t[2]);
                    let triangle_high = t[0].max(t[1]).max(t[2]);
                    if !(triangle_high.cmplt(lo).any() || triangle_low.cmpgt(hi).any()) {
                        f(*original);
                    }
                }
            } else {
                stack.push(node.first);
                stack.push(node.first + 1);
            }
        }
    }
}

/// The point of triangle `t` nearest to `p` and its barycentrics (weights of vertices 1 and 2),
/// by Voronoi region (Ericson, Real-Time Collision Detection, 5.1.5). Degenerate triangles give
/// a non-finite distance and are never nearest.
fn closest_on_triangle(p: Vec3, t: &[Vec3; 3]) -> (Vec3, f32, f32) {
    let [a, b, c] = *t;
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, 0.0, 0.0);
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (b, 1.0, 0.0);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return (a + ab * v, v, 0.0);
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (c, 0.0, 1.0);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (a + ac * w, 0.0, w);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (b + (c - b) * w, 1.0 - w, w);
    }
    let denom = 1.0 / (va + vb + vc);
    let (v, w) = (vb * denom, vc * denom);
    (a + ab * v + ac * w, v, w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives;

    #[test]
    fn nearest_point_matches_brute_force() {
        let m = primitives::builtin("torus").unwrap();
        let bvh = Bvh::new(&m);
        let mut seed = 7u32;
        let mut rnd = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 4.0 - 2.0
        };
        for _ in 0..200 {
            let p = Vec3::new(rnd(), rnd(), rnd());
            let hit = bvh.nearest(p, f32::MAX, &|_| true).unwrap();
            let brute = (0..m.triangle_count())
                .map(|t| {
                    let [a, b, c] = m.tri(t).unwrap().map(|i| m.positions[i]);
                    (closest_on_triangle(p, &[a, b, c]).0 - p).length()
                })
                .fold(f32::MAX, f32::min);
            assert!((hit.t - brute).abs() < 1e-5, "{} vs {brute}", hit.t);
            let [a, b, c] = m.tri(hit.tri as usize).unwrap().map(|i| m.positions[i]);
            let q = a * (1.0 - hit.u - hit.v) + b * hit.u + c * hit.v;
            assert!(((q - p).length() - hit.t).abs() < 1e-4);
        }
        assert!(bvh.nearest(Vec3::splat(100.0), 1.0, &|_| true).is_none(), "out of range");
        assert!(bvh.nearest(Vec3::ZERO, f32::MAX, &|_| false).is_none(), "filtered out");
    }

    #[test]
    fn traversal_stack_spills_in_lifo_order() {
        let mut st = Stack::default();
        for v in 0..200 {
            st.push((v, v as f32));
        }
        assert!((0..200).rev().all(|v| st.pop() == Some((v, v as f32))));
        assert_eq!(st.pop(), None);
    }

    #[test]
    fn ray_hits_sphere_at_expected_distance() {
        let m = primitives::sphere(1.0, 64, 32);
        let bvh = Bvh::new(&m);
        let h = bvh.closest(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, 100.0).unwrap();
        assert!((h.t - 4.0).abs() < 0.01, "{}", h.t);
        assert!(bvh.closest(Vec3::new(0.0, 3.0, 5.0), Vec3::NEG_Z, 100.0).is_none());
        // Rays lying exactly in a node's bounding plane (y = 0 is the equator) hit the front.
        // Axis-aligned rays lying in a node's bounding plane (y = 0) still find the front.
        for x in [-0.5f32, -0.4, 0.3] {
            let h = bvh.closest(Vec3::new(x, 0.0, 5.0), Vec3::NEG_Z, 100.0).unwrap();
            assert!(h.t < 5.0, "x {x}: hit the back at t {}", h.t);
        }
        // Rays through shared edges (the equator) hit the front, never slip through to the back.
        let m = primitives::sphere(1.0, 48, 24);
        let bvh = Bvh::new(&m);
        for i in 0..200 {
            let x = i as f32 / 100.0 - 1.0;
            let o = Vec3::new(0.0, 0.0, 5.0);
            let d = (Vec3::new(x * 0.9, 0.0, 0.0) - o).normalize();
            let h = bvh.closest(o, d, 100.0).unwrap();
            assert!(h.t < 5.0, "x {x}: hit the back at t {}", h.t);
        }
        assert!(bvh.occluded(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, 10.0));
        assert!(!bvh.occluded(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, 3.0));
    }

    /// Hits (t, triangle, u, v) on the material ball and a subdivided sphere against the closest
    /// triangle by brute force over the mesh.
    #[test]
    fn matches_brute_force() {
        for m in [primitives::material_ball(), primitives::sphere(1.0, 64, 32).subdivided().subdivided()] {
            let bvh = Bvh::new(&m);
            let brute_tris: Vec<[Vec3; 3]> = (0..m.triangle_count()).map(|t| m.tri(t).unwrap().map(|i| m.positions[i])).collect();
            for i in 0..200 {
                let a = i as f32 * 0.731;
                let o = Vec3::new(a.cos() * 6.0, (i as f32 * 0.37).sin() * 3.0 + 1.0, a.sin() * 6.0);
                let d = (Vec3::new(0.0, 1.0, 0.0) + Vec3::new((a * 3.1).sin(), (a * 1.7).cos(), (a * 2.3).sin()) * 0.6 - o).normalize();
                let fast = bvh.closest(o, d, 1e9);
                let mut slow: Option<Hit> = None;
                for (t, [x, y, z]) in brute_tris.iter().enumerate() {
                    if let Some((tt, u, v)) = Bvh::hit_tri(&[*x, *y - *x, *z - *x], o, d)
                        && slow.is_none_or(|s| tt < s.t)
                    {
                        slow = Some(Hit { t: tt, tri: t as u32, u, v });
                    }
                }

                // Edge slack can accept a hit just outside its triangle's leaf box
                // Hits on the same triangle must match bit for bit
                match (fast, slow) {
                    (Some(f), Some(s)) if f.tri != s.tri => assert!((f.t - s.t).abs() < 1e-4, "ray {i}: {f:?} {s:?}"),
                    (f, s) => assert_eq!(
                        f.map(|h| (h.t.to_bits(), h.tri, h.u.to_bits(), h.v.to_bits())),
                        s.map(|h| (h.t.to_bits(), h.tri, h.u.to_bits(), h.v.to_bits())),
                        "ray {i}"
                    ),
                }
            }
        }
    }

    #[test]
    fn closest_keeps_the_first_hit_when_overlapping_triangles_tie() {
        let mesh = Mesh {
            positions: vec![
                Vec3::new(-1.0, 0.0, 0.0),
                Vec3::new(3.0, 0.0, 0.0),
                Vec3::new(-1.0, 4.0, 0.0),
                Vec3::new(-3.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(-3.0, 4.0, 0.0),
            ],
            indices: vec![0, 1, 2, 0, 1, 2, 0, 1, 2, 3, 4, 5, 3, 4, 5, 3, 4, 5],
            ..Mesh::default()
        };
        let bvh = Bvh::new(&mesh);
        let hit = bvh.closest(Vec3::new(-0.5, 0.5, 2.0), Vec3::NEG_Z, 8.0).unwrap();

        // Both children tie, so traversal must visit the original tree's left child first
        // Its first triangle has t = 2, u = 5/8 and v = 1/8
        assert_eq!((hit.tri, hit.t.to_bits(), hit.u.to_bits(), hit.v.to_bits()), (3, 2.0_f32.to_bits(), 0.625_f32.to_bits(), 0.125_f32.to_bits()));
    }

    /// The tree as one serial loop builds it, growing bounds vertex by vertex on every level:
    /// the reference for the node numbering, bounds and triangle order.
    fn serial_reference(mesh: &Mesh) -> (Vec<Node>, Vec<u32>) {
        let tris: Vec<[Vec3; 3]> = (0..mesh.triangle_count()).map(|t| mesh.tri(t).unwrap().map(|i| mesh.positions[i])).collect();
        let centroids: Vec<Vec3> = tris.iter().map(|t| (t[0] + t[1] + t[2]) / 3.0).collect();
        let mut order: Vec<u32> = (0..tris.len() as u32).collect();
        let mut nodes = vec![Node { count: tris.len() as u32, ..Node::default() }];
        let mut stack = vec![0usize];
        while let Some(node_index) = stack.pop() {
            let (first, count) = (nodes[node_index].first as usize, nodes[node_index].count as usize);
            let empty = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            let ((mut lo, mut hi), (mut centroid_low, mut centroid_high)) = (empty, empty);
            for &t in &order[first..first + count] {
                for p in tris[t as usize] {
                    grow(&mut lo, &mut hi, p);
                }
                grow(&mut centroid_low, &mut centroid_high, centroids[t as usize]);
            }
            (nodes[node_index].lo, nodes[node_index].hi) = (lo, hi);

            let extent = centroid_high - centroid_low;
            let axis = if extent.x >= extent.y && extent.x >= extent.z {
                0
            } else if extent.y >= extent.z {
                1
            } else {
                2
            };
            if count <= LEAF || extent[axis] <= 1e-12 {
                continue;
            }

            let bin_of = |t: u32| (((centroids[t as usize][axis] - centroid_low[axis]) / extent[axis] * BINS as f32) as usize).min(BINS - 1);
            let mut bins = [(0u32, empty.0, empty.1); BINS];
            for &t in &order[first..first + count] {
                let b = &mut bins[bin_of(t)];
                b.0 += 1;
                for p in tris[t as usize] {
                    grow(&mut b.1, &mut b.2, p);
                }
            }
            let side = |r: std::ops::Range<usize>| bins[r].iter().fold((0u32, empty.0, empty.1), |(n, l, h), b| (n + b.0, l.min(b.1), h.max(b.2)));
            let (mut best, mut best_cost) = (0usize, f32::MAX);
            for split in 1..BINS {
                let ((left_count, left_low, left_high), (right_count, right_low, right_high)) = (side(0..split), side(split..BINS));
                let cost = left_count as f32 * area(left_low, left_high) + right_count as f32 * area(right_low, right_high);
                if left_count > 0 && right_count > 0 && cost < best_cost {
                    (best, best_cost) = (split, cost);
                }
            }
            if best == 0 || best_cost >= count as f32 * area(lo, hi) {
                continue;
            }

            let slice = &mut order[first..first + count];
            let mut i = 0;
            for j in 0..count {
                if bin_of(slice[j]) < best {
                    slice.swap(i, j);
                    i += 1;
                }
            }

            let left = nodes.len();
            nodes.push(Node { first: first as u32, count: i as u32, ..Node::default() });
            nodes.push(Node { first: (first + i) as u32, count: (count - i) as u32, ..Node::default() });
            (nodes[node_index].first, nodes[node_index].count) = (left as u32, 0);
            stack.extend([left, left + 1]);
        }

        (nodes, order)
    }

    #[test]
    fn parallel_build_gives_the_serial_tree() {
        let m = primitives::material_ball();
        let (nodes, order) = serial_reference(&m);

        assert!(nodes.len() > 1000);
        for parallel_min in [16, usize::MAX] {
            let bvh = Bvh::build(&m, parallel_min);

            assert_eq!(bvh.nodes, nodes);
            assert_eq!(bvh.order, order);
        }
    }

    #[test]
    fn child_bounds_keep_signed_zeros_from_partition_order() {
        let mut mesh = Mesh::default();
        for (x, z) in [(20.0, 0.0), (20.0, -0.0), (20.0, 0.0), (2.0, -0.0), (0.0, 0.0)] {
            let start = mesh.positions.len() as u32;
            mesh.positions.extend([Vec3::new(x, 0.0, z), Vec3::new(x + 0.5, 0.0, z), Vec3::new(x, 1.0, z)]);
            mesh.indices.extend(start..start + 3);
        }
        let (nodes, order) = serial_reference(&mesh);
        for parallel_min in [1, usize::MAX] {
            let bvh = Bvh::build(&mesh, parallel_min);
            assert_eq!(bvh.order, order);
            assert_eq!(bvh.nodes.len(), 3);
            for (actual, expected) in bvh.nodes.iter().zip(&nodes) {
                assert_eq!(actual.lo.to_array().map(f32::to_bits), expected.lo.to_array().map(f32::to_bits));
                assert_eq!(actual.hi.to_array().map(f32::to_bits), expected.hi.to_array().map(f32::to_bits));
            }
        }
    }

    #[test]
    fn box_query_finds_overlapping_triangles() {
        let m = primitives::plane(2.0, 4);
        let bvh = Bvh::new(&m);
        let mut found = Vec::new();
        bvh.query_box(Vec3::new(-0.1, -0.1, -0.1), Vec3::new(0.1, 0.1, 0.1), |t| found.push(t));
        assert!(!found.is_empty() && found.len() <= 8, "{found:?}");
        let empty = Bvh::new(&Mesh::default());
        assert!(empty.closest(Vec3::ZERO, Vec3::X, 1.0).is_none());
    }
}

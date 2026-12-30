//! The vertex layout of a mesh whose edges are each split into equal parts: the old vertices,
//! then the points inside each shared edge, then the points inside each triangle.

use rayon::prelude::*;

/// Splits each edge of a mesh into `factor` equal parts and each triangle into `factor²`
pub(super) struct EdgeSplit<'a> {
    factor: usize,
    vertex_count: usize,
    triangles: &'a [[u32; 3]],
    /// Each shared edge as the first slot names it
    edges: &'a [(u32, u32)],
    /// Whether an edge's points are measured from its first end (otherwise from its second)
    from_first: Vec<bool>,
    /// The shared edge of each slot: 3t + k is (a, b), (b, c), (c, a) of triangle t
    edge_of_slot: &'a [u32],
}

impl<'a> EdgeSplit<'a> {
    pub(super) fn new(
        factor: usize,
        vertex_count: usize,
        triangles: &'a [[u32; 3]],
        edges: &'a [(u32, u32)],
        from_first: Vec<bool>,
        edge_of_slot: &'a [u32],
    ) -> EdgeSplit<'a> {
        EdgeSplit { factor: factor.max(1), vertex_count, triangles, edges, from_first, edge_of_slot }
    }

    /// Triangles each old triangle becomes
    pub(super) fn triangles_per_triangle(&self) -> usize {
        self.factor * self.factor
    }

    /// Points inside one edge
    fn per_edge(&self) -> usize {
        self.factor - 1
    }

    /// Points inside one triangle, off its edges
    fn per_triangle(&self) -> usize {
        (self.factor - 1) * self.factor.saturating_sub(2) / 2
    }

    /// Where the points inside the triangles start
    fn interior_start(&self) -> usize {
        self.vertex_count + self.edges.len() * self.per_edge()
    }

    /// Weights of a triangle's corners at grid point (i, j): i parts toward the second corner and j toward the third
    fn weights(&self, i: usize, j: usize) -> [f32; 3] {
        let n = self.factor as f32;
        [(self.factor - i - j) as f32 / n, i as f32 / n, j as f32 / n]
    }

    /// `old` with a value for every new point, mixed from up to three old values by weight; an
    /// attribute without one value per vertex is kept as it is
    pub(super) fn interpolated<T: Copy + Send + Sync>(&self, old: &[T], mix: impl Fn([T; 3], [f32; 3]) -> T + Sync + Send) -> Vec<T> {
        if old.len() != self.vertex_count {
            return old.to_vec();
        }

        let Some(&first) = old.first() else { return Vec::new() };

        let (per_edge, per_triangle, interior_start) = (self.per_edge(), self.per_triangle(), self.interior_start());
        let mut values = vec![first; interior_start + self.triangles.len() * per_triangle];
        values[..self.vertex_count].copy_from_slice(old);
        let (edge_points, interior_points) = values[self.vertex_count..].split_at_mut(interior_start - self.vertex_count);

        // Measured from one fixed end, so an edge's points come out the same for every copy of it
        if per_edge > 0 {
            edge_points.par_chunks_mut(per_edge).zip(self.edges.par_iter().zip(self.from_first.par_iter())).for_each(|(points, (&(a, b), &from_first))| {
                let (start, end) = if from_first { (a, b) } else { (b, a) };
                let ends = [old[start as usize], old[end as usize], old[start as usize]];
                for (index, point) in points.iter_mut().enumerate() {
                    let parts = if from_first { index + 1 } else { self.factor - index - 1 };
                    let along = parts as f32 / self.factor as f32;
                    *point = mix(ends, [1.0 - along, along, 0.0]);
                }
            });
        }

        if per_triangle > 0 {
            interior_points.par_chunks_mut(per_triangle).zip(self.triangles.par_iter()).for_each(|(points, &[a, b, c])| {
                let corners = [old[a as usize], old[b as usize], old[c as usize]];
                let grid = (1..self.factor - 1).flat_map(|i| (1..self.factor - i).map(move |j| (i, j)));
                for (point, (i, j)) in points.iter_mut().zip(grid) {
                    *point = mix(corners, self.weights(i, j));
                }
            });
        }

        values
    }

    /// The vertex at grid point (i, j) of triangle `t`
    fn point(&self, t: usize, i: usize, j: usize) -> u32 {
        let n = self.factor;
        let [a, b, c] = self.triangles[t];

        // The point `parts` along slot `slot` of the triangle, counted from its end `from`
        let on_edge = |slot: usize, from: u32, parts: usize| {
            let edge = self.edge_of_slot[3 * t + slot] as usize;
            let parts = if self.edges[edge].0 == from { parts } else { n - parts };
            (self.vertex_count + edge * self.per_edge() + parts - 1) as u32
        };

        if i == 0 && j == 0 {
            a
        } else if i == n {
            b
        } else if j == n {
            c
        } else if j == 0 {
            on_edge(0, a, i)
        } else if i + j == n {
            on_edge(1, b, j)
        } else if i == 0 {
            on_edge(2, c, n - j)
        } else {
            // Rows of the interior grid shrink by one point each
            let row_start = (i - 1) * (n - 1) - (i - 1) * i / 2;
            (self.interior_start() + t * self.per_triangle() + row_start + j - 1) as u32
        }
    }

    /// The new triangles, each old triangle's in turn, wound like it
    pub(super) fn indices(&self) -> Vec<u32> {
        let n = self.factor;
        let per_triangle = 3 * self.triangles_per_triangle();
        let mut indices = vec![0u32; self.triangles.len() * per_triangle];
        indices.par_chunks_mut(per_triangle).enumerate().for_each(|(t, out)| {
            let point = |i, j| self.point(t, i, j);
            let mut triangles = out.as_chunks_mut::<3>().0.iter_mut();
            for i in 0..n {
                for j in 0..n - i {
                    // The triangle pointing like the old one, then the one pointing back, wound the same way
                    if let Some(triangle) = triangles.next() {
                        *triangle = [point(i, j), point(i + 1, j), point(i, j + 1)];
                    }
                    if i + j + 2 <= n
                        && let Some(triangle) = triangles.next()
                    {
                        *triangle = [point(i + 1, j), point(i + 1, j + 1), point(i, j + 1)];
                    }
                }
            }
        });
        indices
    }
}

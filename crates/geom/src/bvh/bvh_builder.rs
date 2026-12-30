use glam::Vec3;

use super::{BINS, LEAF, Node, area, bvh_bounds::BvhBounds, bvh_descendants::BvhDescendants};

/// What the build reads per triangle, computed once: its bounds and its centroid.
pub(super) struct BvhBuilder {
    pub(super) bounds: Vec<[Vec3; 2]>,
    pub(super) centroids: Vec<Vec3>,
    pub(super) parallel_min: usize,
}

impl BvhBuilder {
    pub(super) fn of(&self, triangle: u32) -> BvhBounds {
        let ([lo, hi], centroid) = (self.bounds[triangle as usize], self.centroids[triangle as usize]);
        BvhBounds { lo, hi, centroid_lo: centroid, centroid_hi: centroid }
    }

    /// The bin bounds give the same extrema, but ties between signed zeros must use the
    /// last triangle in partition order, as in the serial builder's min/max fold.
    fn child_bounds(&self, order: &[u32], mut bounds: BvhBounds) -> BvhBounds {
        let mut lo_zero = bounds.lo.cmpeq(Vec3::ZERO);
        let mut hi_zero = bounds.hi.cmpeq(Vec3::ZERO);
        for &triangle in order.iter().rev() {
            if !(lo_zero | hi_zero).any() {
                break;
            }

            let [lo, hi] = self.bounds[triangle as usize];
            let take_lo = lo_zero & lo.cmpeq(Vec3::ZERO);
            let take_hi = hi_zero & hi.cmpeq(Vec3::ZERO);
            bounds.lo = Vec3::select(take_lo, lo, bounds.lo);
            bounds.hi = Vec3::select(take_hi, hi, bounds.hi);
            lo_zero &= !take_lo;
            hi_zero &= !take_hi;
        }

        bounds
    }

    /// Binned SAH split along the widest centroid axis, partitioning `order` in place: the left
    /// count and the bounds of both sides, or `None` for a leaf.
    fn split(&self, order: &mut [u32], bounds: &BvhBounds) -> Option<(usize, BvhBounds, BvhBounds)> {
        let count = order.len();
        if count <= LEAF {
            return None;
        }

        let extent = bounds.centroid_hi - bounds.centroid_lo;
        let axis = if extent.x >= extent.y && extent.x >= extent.z {
            0
        } else if extent.y >= extent.z {
            1
        } else {
            2
        };

        // Avoid splitting an effectively coincident set of centroids
        const MIN_CENTROID_EXTENT: f32 = 1e-12;
        if extent[axis] <= MIN_CENTROID_EXTENT {
            return None;
        }

        let bin_of =
            |triangle: u32| (((self.centroids[triangle as usize][axis] - bounds.centroid_lo[axis]) / extent[axis] * BINS as f32) as usize).min(BINS - 1);
        let mut bins = [(0u32, BvhBounds::EMPTY); BINS];
        for &triangle in order.iter() {
            let bin = &mut bins[bin_of(triangle)];
            bin.0 += 1;
            bin.1 = bin.1.merge(self.of(triangle));
        }

        let side = |right: std::ops::Range<usize>| {
            bins[right].iter().fold((0u32, BvhBounds::EMPTY), |(n, acc), (bin_count, bin_bounds)| (n + bin_count, acc.merge(*bin_bounds)))
        };
        let (mut best, mut best_cost) = (0usize, f32::MAX);
        for split in 1..BINS {
            let (left_count, left) = side(0..split);
            let (right_count, right) = side(split..BINS);
            if left_count == 0 || right_count == 0 {
                continue;
            }

            let cost = left_count as f32 * area(left.lo, left.hi) + right_count as f32 * area(right.lo, right.hi);
            if cost < best_cost {
                best_cost = cost;
                best = split;
            }
        }

        if best == 0 || best_cost >= count as f32 * area(bounds.lo, bounds.hi) {
            return None;
        }

        let mut partition = 0;
        for j in 0..count {
            if bin_of(order[j]) < best {
                order.swap(partition, j);
                partition += 1;
            }
        }

        if partition == 0 || partition == count {
            return None;
        }

        Some((partition, self.child_bounds(&order[..partition], side(0..best).1), self.child_bounds(&order[partition..], side(best..BINS).1)))
    }

    /// [`BvhDescendants`] for the node over `order`, whose first entry is triangle `first` of the tree.
    pub(super) fn below(&self, order: &mut [u32], first: u32, bounds: BvhBounds) -> BvhDescendants {
        let count = order.len();
        if count < self.parallel_min {
            return BvhDescendants::Nodes(self.below_serial(order, first, bounds));
        }

        let Some((split, left_bounds, right_bounds)) = self.split(order, &bounds) else { return BvhDescendants::Nodes(Vec::new()) };
        let (left_order, right_order) = order.split_at_mut(split);
        let (left, right) = rayon::join(|| self.below(left_order, first, left_bounds), || self.below(right_order, first + split as u32, right_bounds));

        // Each inner child points to the start of its own block
        let child = |bounds: BvhBounds, first: u32, count: usize, below: &BvhDescendants, block: usize| {
            if below.len() == 0 {
                Node { lo: bounds.lo, hi: bounds.hi, first, count: count as u32 }
            } else {
                Node { lo: bounds.lo, hi: bounds.hi, first: block as u32, count: 0 }
            }
        };
        let children = [child(left_bounds, first, split, &left, 2 + right.len()), child(right_bounds, first + split as u32, count - split, &right, 2)];
        let len = 2 + left.len() + right.len();

        BvhDescendants::Split { children, right: Box::new(right), left: Box::new(left), len }
    }

    /// [`BvhDescendants`] built one node at a time: pops the right child before the left, so the right
    /// child's descendants come first.
    fn below_serial(&self, order: &mut [u32], first: u32, bounds: BvhBounds) -> Vec<Node> {
        let mut nodes: Vec<Node> = Vec::new();
        let mut stack = vec![(None, first, order.len() as u32, bounds)];
        while let Some((parent, offset, count, bounds)) = stack.pop() {
            let start = (offset - first) as usize;
            let Some((split, left_bounds, right_bounds)) = self.split(&mut order[start..start + count as usize], &bounds) else { continue };
            let (split, left) = (split as u32, nodes.len());
            nodes.push(Node { lo: left_bounds.lo, hi: left_bounds.hi, first: offset, count: split });
            nodes.push(Node { lo: right_bounds.lo, hi: right_bounds.hi, first: offset + split, count: count - split });
            if let Some(parent) = parent {
                nodes[parent] = Node { first: left as u32, count: 0, ..nodes[parent] };
            }
            stack.push((Some(left), offset, split, left_bounds));
            stack.push((Some(left + 1), offset + split, count - split, right_bounds));
        }

        nodes
    }
}

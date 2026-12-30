use glam::Vec3;

/// Bounds of a set of triangles and of their centroids.
#[derive(Clone, Copy)]
pub(super) struct BvhBounds {
    pub(super) lo: Vec3,
    pub(super) hi: Vec3,
    pub(super) centroid_lo: Vec3,
    pub(super) centroid_hi: Vec3,
}

impl BvhBounds {
    pub(super) const EMPTY: BvhBounds =
        BvhBounds { lo: Vec3::splat(f32::MAX), hi: Vec3::splat(f32::MIN), centroid_lo: Vec3::splat(f32::MAX), centroid_hi: Vec3::splat(f32::MIN) };

    pub(super) fn merge(self, other: BvhBounds) -> BvhBounds {
        BvhBounds {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
            centroid_lo: self.centroid_lo.min(other.centroid_lo),
            centroid_hi: self.centroid_hi.max(other.centroid_hi),
        }
    }
}

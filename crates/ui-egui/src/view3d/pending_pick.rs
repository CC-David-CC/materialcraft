use std::sync::Arc;

use materialcraft_engine::geom::Ray;
use materialcraft_render::Scene;

/// A selecting click whose ray met the raised bounds of a relief raised on the device before the
/// relief worker built its host copy: the bounds only rule a ray out, so the click is tested on
/// the host copy once it is built
pub(super) struct PendingPick {
    /// The relief on screen when the click came
    pub(super) scene: Arc<Scene>,
    pub(super) ray: Ray,
}

impl PendingPick {
    /// Whether the ray meets the relief's surface; `None` while its host copy is not built
    pub(super) fn hit(&self) -> Option<bool> {
        let host = self.scene.on_host_if_built()?;
        Some(host.bvh.closest(self.ray.origin, self.ray.dir, f32::MAX).is_some())
    }
}

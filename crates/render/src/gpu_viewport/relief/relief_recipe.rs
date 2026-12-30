use std::sync::Arc;

use crate::{Relief, Scene};

/// What [`Scene::with_changing_height`] raises a host copy of the relief from
pub(crate) struct ReliefRecipe {
    pub base: Arc<Scene>,
    pub uses_normal_map: bool,
    pub relief: Relief,
    pub repeats: [f32; 2],
    pub max_triangles: usize,
}

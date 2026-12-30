use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use materialcraft_core::Package;
use materialcraft_eval::{Cache, Cooked, Options, PreviewSampling};

/// One background result for the editor and the assigned material sources
#[derive(Default)]
pub struct PreviewCook {
    pub graph: usize,
    pub cooked: Cooked,
    pub materials: BTreeMap<usize, Cooked>,
}

impl PreviewCook {
    pub fn run(package: &Package, graph: usize, materials: &BTreeSet<usize>, options: &Options<'_>, cache: &Arc<Mutex<Cache>>) -> Self {
        Self::with_previous(package, graph, materials, options, cache, &BTreeMap::new())
    }

    pub fn with_previous(
        package: &Package,
        graph: usize,
        materials: &BTreeSet<usize>,
        options: &Options<'_>,
        cache: &Arc<Mutex<Cache>>,
        previous: &BTreeMap<usize, Arc<PreviewSampling>>,
    ) -> Self {
        pollster::block_on(Self::with_slices(package, graph, materials, options, cache, previous, None))
    }

    /// The browser polls this cook across animation frames; its retained state also covers nested material calls.
    pub async fn with_slices(
        package: &Package,
        graph: usize,
        materials: &BTreeSet<usize>,
        options: &Options<'_>,
        cache: &Arc<Mutex<Cache>>,
        previous: &BTreeMap<usize, Arc<PreviewSampling>>,
        slice_ms: Option<f64>,
    ) -> Self {
        crate::PreviewTargets { graph, materials, previews: &[], image: None }.cook_with_slices(package, options, cache, previous, slice_ms).await
    }

    pub fn cancelled(&self) -> bool {
        self.cooked.cancelled || self.materials.values().any(|cooked| cooked.cancelled)
    }

    pub fn material_warnings(&self) -> impl Iterator<Item = String> + '_ {
        std::iter::once((&self.graph, &self.cooked)).chain(&self.materials).flat_map(|(graph, cooked)| {
            cooked.material_planes.iter().filter_map(move |((node, mask), result)| {
                result.as_ref().err().map(|error| format!("3D preview, graph {graph}, output {} ({mask}): {error}", node.0))
            })
        })
    }
}

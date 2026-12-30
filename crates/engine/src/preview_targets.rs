use crate::PreviewCook;
use materialcraft_core::{NodeId, Package};
use materialcraft_eval::{Cache, Options, PreviewSampling};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// The editing graph, other whole graphs and an optional pinned 2D source in the same package.
pub struct PreviewTargets<'a> {
    pub graph: usize,
    pub materials: &'a BTreeSet<usize>,
    /// Active and pinned assignments. Without an explicit view use each graph's automatic channels.
    pub previews: &'a [crate::MaterialPreview],
    pub image: Option<(usize, NodeId)>,
}

impl PreviewTargets<'_> {
    pub fn cook(&self, package: &Package, options: &Options<'_>, cache: &Arc<Mutex<Cache>>, previous: &BTreeMap<usize, Arc<PreviewSampling>>) -> PreviewCook {
        pollster::block_on(self.cook_with_slices(package, options, cache, previous, None))
    }

    /// Preserve sampling history and the browser's time budget across all requested graphs.
    pub async fn cook_with_slices(
        &self,
        package: &Package,
        options: &Options<'_>,
        cache: &Arc<Mutex<Cache>>,
        previous: &BTreeMap<usize, Arc<PreviewSampling>>,
        slice_ms: Option<f64>,
    ) -> PreviewCook {
        let graph = self.graph;
        let image = self.image.filter(|(source, _)| *source != graph && !self.materials.contains(source));
        let empty = PreviewSampling::default();
        let mut remaining = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).material_budget();
        let mut cook = async |index| {
            let mut options = options.clone();
            if index != graph {
                options.disable_editor_preview();
                options.observer = None;
                options.gpu_progress = None;

                // Only an isolated 2D pin can skip unrelated branches
                if let Some((source, node)) = image
                    && index == source
                {
                    options.only = Some(vec![node]);
                }
            }

            options.previous_sampling = Some(previous.get(&index).map_or(&empty, Arc::as_ref));
            let mut cooked = materialcraft_eval::cook_with_slices(package, index, &options, cache, slice_ms).await;
            if self.materials.contains(&index) {
                crate::material_preview::prepare_planes(package, index, &mut cooked, self.previews, &mut remaining, options.cancel);
            }
            if cooked.nodes.values().any(|node| node.error.is_some()) {
                cooked.preview_sampling = previous.get(&index).cloned();
            }

            cooked
        };

        let mut result = PreviewCook { graph, cooked: cook(graph).await, materials: BTreeMap::new() };

        // Preserve graph order to avoid retaining later images during earlier cooks
        let mut graphs = std::borrow::Cow::Borrowed(self.materials);
        if let Some((source, _)) = image {
            graphs.to_mut().insert(source);
        }

        for &index in graphs.iter() {
            if result.cancelled() {
                break;
            }

            if index != graph && package.graphs.get(index).is_some() {
                result.materials.insert(index, cook(index).await);
            }
        }

        result
    }
}

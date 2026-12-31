use super::{Decoder, NODE_FACE_SIDE, NodePicture};
use crate::{Cache, Cooked, NodeOutput, NodeResult, Options, PreviewSampling};
use craft_texture::Image;
use materialcraft_core::{EvaluationEnvironment, NodeId, Package};
use materialcraft_nodes::atomic::BlurExecutor;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

/// Retain the immutable replay inputs without keeping earlier cooks alive.
#[derive(Clone)]
pub struct PreviewSource {
    pub(super) package: Package,
    pub(super) inputs: BTreeMap<String, Image>,
    pub(super) overrides: BTreeMap<String, materialcraft_core::Value>,
    pub(super) graph: usize,
    pub(super) environment: EvaluationEnvironment,
    pub(super) pattern_budget: materialcraft_nodes::pattern::PatternBudget,
    pub(super) decoder: Arc<Decoder>,
    pub(crate) executor: Option<Arc<dyn BlurExecutor>>,
    pub(super) cache: Weak<Mutex<Cache>>,
    pub(super) generation: u64,
    pub(super) sampling: Option<Arc<PreviewSampling>>,
}

impl std::fmt::Debug for PreviewSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewSource").field("graph", &self.graph).finish_non_exhaustive()
    }
}

impl PreviewSource {
    pub(super) fn same_executor(&self, current: &Option<Arc<dyn BlurExecutor>>) -> bool {
        match (&self.executor, current) {
            (None, None) => true,
            (Some(previous), Some(current)) => Arc::ptr_eq(previous, current),
            _ => false,
        }
    }

    pub(crate) fn compact(self: &Arc<Self>, id: NodeId, port: usize, result: &mut NodeResult) -> bool {
        let Some(output @ NodeOutput::Device(image)) = result.outputs.get(port) else { return false };
        if output.is_thumbnail() {
            return false;
        }

        // Small images also need a card so they cannot be reused outside the full-image budget
        let Some(icon) = image.plane.compact_thumbnail(NODE_FACE_SIDE) else { return false };
        let picture = NodePicture { icon, source: self.clone(), id, port, key: result.key, mean: Arc::default() };
        let replacement = NodeOutput::Device(picture.image(image));
        Arc::make_mut(&mut result.outputs)[port] = replacement;
        true
    }

    pub(crate) fn compact_host(self: &Arc<Self>, id: NodeId, port: usize, result: &mut NodeResult, cancel: Option<&std::sync::atomic::AtomicBool>) -> bool {
        let Some(output) = result.outputs.get(port) else { return false };
        if matches!(output, NodeOutput::Device(_)) {
            return false;
        }

        let Some(image) = output.ready_image() else { return false };
        let size = [image.width(), image.height()];
        let reduced = size.map(|side| side.min(NODE_FACE_SIDE));
        let cancelled = || cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed));
        let Some(bytes) = materialcraft_nodes::thumbnail::rgba8(image, reduced, &cancelled) else { return false };
        let icon = Arc::new(super::host_thumbnail::HostThumbnail(bytes));
        let picture = NodePicture { icon, source: self.clone(), id, port, key: result.key, mean: Arc::default() };
        let format = result.output_base(port).map_or(result.base.format, |base| base.format);
        let preview = materialcraft_nodes::atomic::MaterialImage::new(size, image.kind(), format, Arc::new(picture), || None);
        Arc::make_mut(&mut result.outputs)[port] = NodeOutput::Device(Arc::new(preview));
        true
    }

    pub(super) fn replay(&self, roots: Vec<NodeId>, observer: Option<&crate::CookObserver<'_>>) -> Cooked {
        let cache = self.cache.upgrade().unwrap_or_else(|| Arc::new(Mutex::new(Cache::new(0))));
        let mut options = Options::new(self.decoder.as_ref());
        options.blur_executor = self.executor.as_deref();
        options.keep_device_outputs = self.executor.is_some();
        options.environment = self.environment;
        options.pattern_budget = self.pattern_budget;
        options.inputs.clone_from(&self.inputs);
        options.overrides.clone_from(&self.overrides);
        options.previous_sampling = self.sampling.as_deref();
        options.only = Some(roots);
        options.observer = observer;
        options.replay = true;

        crate::cook(&self.package, self.graph, &options, &cache)
    }
}

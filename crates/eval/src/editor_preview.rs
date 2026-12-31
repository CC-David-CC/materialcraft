//! Only editor cooks can trade full intermediates for small node pictures. A compact
//! picture is never a kernel input or a cache hit for a full-resolution request.
use crate::{Cache, Cooked, NodeOutput, NodeResult, Options, PreviewSampling};
use craft_texture::Image;
use materialcraft_core::{NodeId, Package};
use materialcraft_nodes::atomic::BlurExecutor;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

mod host_thumbnail;
mod node_picture;
mod preview_source;
use node_picture::NodePicture;
pub use preview_source::PreviewSource;

pub const NODE_FACE_SIDE: u32 = 96;
type Decoder = dyn Fn(&str) -> Option<Image> + Send + Sync;

#[derive(Clone)]
pub(crate) struct EditorPreview {
    pub source: Arc<PreviewSource>,
    previous: Option<Arc<Cooked>>,
    reuse: BTreeSet<NodeId>,
    pub pinned: BTreeSet<NodeId>,
    pub candidates: BTreeMap<NodeId, f64>,

    // Inputs to the last filter on each output path, and whether the result is shared
    pub spare_inputs: BTreeMap<NodeId, bool>,
    pub budget: crate::preview_cache::Budget,
}

impl Options<'_> {
    pub(crate) fn snapshot_inputs(&self) -> bool {
        !(self.parent_base.is_some()
            || self.parent_tiling.is_some()
            || self.parent_pixel_ratio.is_some()
            || !self.input_formats.is_empty()
            || !self.input_bases.is_empty()
            || !self.base_level_inputs.is_empty()
            || !self.device_inputs.is_empty()
            || !self.preview_input_keys.is_empty()
            || !self.bitmap_formats.is_empty()
            || !self.literal_inputs.is_empty()
            || self.registry.is_some()
            || self.resource_root.is_some()
            || self.resource_package.is_some()
            || !self.graph_stack.is_empty()
            || self.depth != 0)
    }

    pub fn disable_editor_preview(&mut self) {
        self.editor = None;
    }

    /// Enable selective retention for a native editor with an owned, replayable document.
    pub fn enable_editor_preview(
        &mut self,
        package: &Package,
        graph: usize,
        decoder: Arc<Decoder>,
        executor: Option<Arc<dyn BlurExecutor>>,
        cache: &Arc<Mutex<Cache>>,
        previous: Option<Cooked>,
        mut pinned: BTreeSet<NodeId>,
    ) {
        self.disable_editor_preview();
        let Some(document) = package.graphs.get(graph) else { return };

        // Retain nested results when borrowed inputs prevent exact replay
        if !self.snapshot_inputs() {
            return;
        }

        // A CPU-only worker can replay without a presentation device
        if self.max_size.is_some()
            || self.only.is_some()
            || (executor.is_some() && !self.keep_device_outputs)
            || (executor.is_none() && self.blur_executor.is_some())
        {
            return;
        }

        let (enabled, generation) = {
            let history = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            (history.enabled(), history.generation)
        };
        let mut clean = BTreeSet::new();
        if enabled
            && let Some(old) = &previous
            && !old.cancelled
            && let Some(source) = &old.preview_source
            && source.graph == graph
            && source.pattern_budget == self.pattern_budget
            && source.generation == generation
            && source.cache.ptr_eq(&Arc::downgrade(cache))
            && source.same_executor(&executor)
            && old.nodes.values().all(|result| result.error.is_none() && !result.outputs.is_empty())
        {
            let mut changed = crate::preview_delta::changed_values(&source.overrides, &self.overrides);
            let old = source.environment;
            if old.time_seconds.to_bits() != self.environment.time_seconds.to_bits() {
                changed.insert("$time".into());
            }
            if old.uv_tile != self.environment.uv_tile {
                changed.insert("$uvtile".into());
            }
            if old.normal_format != self.environment.normal_format {
                changed.insert("$normalformat".into());
            }
            let images = crate::preview_delta::changed_names(&source.inputs, &self.inputs, |a, b| {
                a.width() == b.width()
                    && a.height() == b.height()
                    && a.kind() == b.kind()
                    && a.integer_sampling() == b.integer_sampling()
                    && a.backing().matches(b)
            });
            clean = crate::preview_delta::unchanged_with_inputs(&source.package, package, graph, changed, images);
        }

        let index = materialcraft_core::GraphIndex::new(document);
        let mut readers = BTreeMap::<NodeId, BTreeSet<NodeId>>::new();
        let measured_before = previous.as_ref().is_some_and(|old| {
            let same_executor = old.preview_source.as_ref().is_some_and(|source| source.same_executor(&executor));
            !old.cancelled && same_executor && old.preview_cache.had_measurement()
        });
        let budget = executor
            .as_deref()
            .map(|device| crate::preview_cache::Budget::new(device, document.parent_size_px(), enabled, measured_before))
            .unwrap_or_default();
        let mut candidates = BTreeMap::<NodeId, f64>::new();
        for edge in &document.connections {
            readers.entry(edge.from).or_default().insert(edge.to);
        }

        let mut active = BTreeSet::new();
        for node in &document.nodes {
            let id = node.id;
            let fanout = readers.get(&id).map_or(0, BTreeSet::len);
            if node.def == "output" {
                pinned.insert(id);
            } else if fanout >= 2 || matches!(node.def.as_str(), "graph_instance" | "input_color" | "input_grayscale" | "bitmap") {
                // Multiple readers increase the value of retaining a branch
                candidates.insert(id, 1.0 + (fanout as f64).ln_1p());
            }
            let incoming = index.incoming(id);
            if pinned.contains(&id) || (!clean.contains(&id) && incoming.iter().all(|e| clean.contains(&e.from))) {
                active.extend(incoming.iter().map(|e| e.from));
            }
        }

        // Prioritize slider inputs without pinning them
        const EDIT_INPUT_WEIGHT: f64 = 8.0;
        for id in active {
            *candidates.entry(id).or_insert(1.0) *= EDIT_INPUT_WEIGHT;
        }

        // Outputs and reroutes share their producer's plane
        // Use spare space for the first edit without changing the rank of any existing candidate
        let order = index.topo_order();
        let mut spare_inputs = BTreeMap::new();
        let mut shared_output_paths = BTreeMap::<NodeId, bool>::new();
        for &id in order.iter().rev() {
            let Some(node) = index.node(id) else { continue };
            let Some(branched) = shared_output_paths.remove(&id).or((node.def == "output").then_some(false)) else { continue };
            let shared = branched || readers.get(&id).is_some_and(|consumers| consumers.len() > 1);
            if matches!(node.def.as_str(), "output" | "dot") {
                for edge in index.incoming(id) {
                    *shared_output_paths.entry(edge.from).or_default() |= shared;
                }
            } else {
                for edge in index.incoming(id) {
                    if !candidates.contains_key(&edge.from) && !pinned.contains(&edge.from) {
                        *spare_inputs.entry(edge.from).or_default() |= shared;
                    }
                }
            }
        }

        // Stop at reusable full images and leave unrelated thumbnails untouched
        let mut need = pinned.clone();
        let mut reuse = BTreeSet::new();
        for id in order.into_iter().rev() {
            if clean.contains(&id)
                && let Some(result) = previous.as_ref().and_then(|c| c.nodes.get(&id))
                && (!need.contains(&id) || !result.outputs.iter().any(NodeOutput::is_thumbnail))
            {
                reuse.insert(id);
            } else {
                need.extend(index.incoming(id).iter().map(|edge| edge.from));
            }
        }

        let source = Arc::new(PreviewSource {
            package: package.clone(),
            inputs: self.inputs.clone(),
            overrides: self.overrides.clone(),
            graph,
            environment: self.environment,
            pattern_budget: self.pattern_budget,
            decoder,
            executor,
            cache: Arc::downgrade(cache),
            generation,

            // Preserve the distinction between disabled sampling and an empty sampler history
            sampling: previous
                .as_ref()
                .and_then(|old| old.preview_sampling.clone().or_else(|| old.preview_source.as_ref()?.sampling.as_ref().map(|_| Arc::default()))),
        });
        self.editor = Some(Arc::new(EditorPreview { source, previous: previous.map(Arc::new), reuse, pinned, candidates, spare_inputs, budget }));
    }

    /// PreviewCook supplies the history after editor setup. Bind the actual
    /// history to this cook only, preserving the distinction between disabled
    /// sampling and a first preview with an empty history.
    pub(crate) fn bind_preview_sampling(&mut self) {
        let Some(editor) = &mut self.editor else { return };
        let history = self.previous_sampling;
        let same_sampling = match (editor.source.sampling.as_deref(), history) {
            (None, None) => true,
            (Some(old), Some(current)) => std::ptr::eq(old, current) || (old.is_empty() && current.is_empty()),
            _ => false,
        };

        if !same_sampling || editor.source.pattern_budget != self.pattern_budget {
            let editor = Arc::make_mut(editor);
            editor.reuse.clear();
            let source = Arc::make_mut(&mut editor.source);
            source.pattern_budget = self.pattern_budget;
            if !same_sampling {
                source.sampling = history.map(|state| Arc::new(state.clone()));
            }
        }
    }
}

impl EditorPreview {
    pub(crate) fn previous_cache(&self) -> Option<&crate::PreviewCache> {
        if self.reuse.is_empty() {
            return None;
        }

        Some(&self.previous.as_ref()?.preview_cache)
    }

    pub(crate) fn reuses(&self, id: NodeId) -> bool {
        self.reuse.contains(&id)
    }

    pub fn reused(&self, id: NodeId, sampling: &mut PreviewSampling) -> Option<NodeResult> {
        if !self.reuse.contains(&id) {
            return None;
        }

        let previous = self.previous.as_ref()?;
        let mut result = previous.nodes.get(&id)?.clone();
        if let Some(state) = &previous.preview_sampling {
            sampling.copy_node(id, state);
        }

        if result.outputs.iter().any(NodeOutput::is_thumbnail) {
            for port in Arc::make_mut(&mut result.outputs) {
                if let NodeOutput::Device(image) = port
                    && let Some(old) = image.plane.as_any().downcast_ref::<NodePicture>()
                {
                    *image = NodePicture { source: self.source.clone(), ..old.clone() }.image(image);
                }
            }
        }

        result.cached = true;
        result.gpu = None;
        result.ms = 0.0;
        Some(result)
    }
}

impl NodeOutput {
    fn picture(&self) -> Option<&NodePicture> {
        let Self::Device(image) = self else { return None };
        image.plane.as_any().downcast_ref()
    }
    pub fn is_thumbnail(&self) -> bool {
        self.picture().is_some()
    }
    pub fn preview_mean(&self) -> Option<[f32; 4]> {
        if let Some(picture) = self.picture() {
            return picture.mean.get().copied();
        }

        let Self::Device(image) = self else { return None };
        if !image.can_reduce_on_device() {
            return None;
        }

        image.plane.mean()
    }
}

impl Cooked {
    /// Exact inspection is opt-in. Recover missing means together in one traversal,
    /// releasing each replayed plane as soon as its last consumer has run.
    pub fn prepare_preview_means(&self) {
        let planes: Vec<_> = self
            .nodes
            .values()
            .filter_map(|result| {
                let output = result.outputs.first()?;
                let NodeOutput::Device(image) = output else { return None };
                (!output.is_thumbnail() && image.can_reduce_on_device()).then_some(image.plane.as_ref())
            })
            .collect();
        if let Some(first) = planes.first() {
            first.prepare_means(&planes);
        }

        let Some(source) = &self.preview_source else { return };
        let missing: BTreeMap<_, _> = self
            .nodes
            .iter()
            .filter_map(|(&id, result)| {
                let picture = result.outputs.first()?.picture()?;
                picture.mean.get().is_none().then_some((id, picture))
            })
            .collect();
        if missing.is_empty() {
            return;
        }
        let finished = |id: NodeId, result: &NodeResult| {
            if let Some(picture) = missing.get(&id)
                && picture.key == result.key
                && let Some(output) = result.outputs.first()
                && let Some(mean) = output.preview_mean().or_else(|| output.as_image().map(Image::mean))
            {
                let _ = picture.mean.set(mean);
            }
        };
        let observer = crate::CookObserver { focus: None, previous_ms: Default::default(), finished: &finished };
        source.replay(missing.keys().copied().collect(), Some(&observer));
    }
}

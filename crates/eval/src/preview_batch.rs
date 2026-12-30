//! Keep the inputs of the next editor operation together on the device. Between
//! batches, move the most distant readers to full-precision host storage first.
use crate::{Cooked, NodeOutput, Options, cook_reuse::CookReuse, node_execution::materialize, prepared_graph::PreparedGraph};
use craft_texture::ImageBacking;
use materialcraft_core::NodeId;
use materialcraft_nodes::atomic::MaterialImage;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, atomic::Ordering},
};

type Port = (NodeId, usize);

pub(crate) struct PreviewBatch {
    working: u64,
    packed_plane: u64,
    consumers: BTreeMap<NodeId, Vec<usize>>,
    large: BTreeSet<Port>,
    saved: BTreeMap<Port, Arc<MaterialImage>>,
    storage: Vec<(ImageBacking, u64)>,
}

impl PreviewBatch {
    // A full 4K gray plane fits the ordinary device path without a checkpoint
    const ORDINARY_PIXELS: u64 = 4096 * 4096;
    const MIN_PLANE: u64 = Self::ORDINARY_PIXELS * size_of::<f32>() as u64;

    pub fn oversized(graph: &PreparedGraph<'_>, options: &Options<'_>) -> bool {
        let [w, h] = graph.parent_base.size;
        options.blur_executor.is_some() && options.max_size.is_none() && u64::from(w) * u64::from(h) > Self::ORDINARY_PIXELS
    }

    pub fn new(graph: &PreparedGraph<'_>, options: &Options<'_>) -> Option<Self> {
        options.editor.as_ref()?;
        if !Self::oversized(graph, options) {
            return None;
        }

        // Leave room for float color scratch and its destination before keeping distant inputs
        let [w, h] = graph.parent_base.size;
        let pixels = u64::from(w) * u64::from(h);
        let working = pixels.saturating_mul(2 * size_of::<[f32; 4]>() as u64);
        let packed_plane = pixels.saturating_mul(size_of::<[u16; 4]>() as u64);
        let mut consumers = BTreeMap::<_, Vec<_>>::new();
        for (position, &id) in graph.order.iter().enumerate() {
            for edge in graph.dependencies(id) {
                consumers.entry(edge.from).or_default().push(position);
            }
        }
        Some(Self { working, packed_plane, consumers, large: BTreeSet::new(), saved: BTreeMap::new(), storage: Vec::new() })
    }

    pub fn observe(&mut self, id: NodeId, cooked: &Cooked) {
        let Some(result) = cooked.nodes.get(&id) else { return };
        for (port, output) in result.outputs.iter().enumerate() {
            if let NodeOutput::Device(image) = output
                && !output.is_thumbnail()
                && image.plane.bytes() >= Self::MIN_PLANE
            {
                self.large.insert((id, port));
            }
        }
    }

    pub fn prepare(&mut self, position: usize, options: &Options<'_>, cooked: &mut Cooked, reuse: &CookReuse, definition: &str) {
        if self.large.is_empty() {
            return;
        }

        // A reference keeps its arguments alive until its last output has been collected
        let working = if definition == "graph_instance" { self.working.saturating_add(self.packed_plane) } else { self.working };
        let memory = options.blur_executor.and_then(|executor| executor.preview_memory());
        let limit = memory.map_or(0, |(total, free)| (total / 2).saturating_sub(working).min(free / 2));
        let cancelled = || options.cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));
        let mut planes = BTreeMap::new();
        let mut inputs = Vec::new();
        let mut live = 0_u64;
        self.large.retain(|&(id, port)| {
            let Some(output) = cooked.nodes.get(&id).and_then(|node| node.outputs.get(port)) else { return false };
            let readers = self.consumers.get(&id).map_or(&[][..], Vec::as_slice);
            let next = readers.get(readers.partition_point(|&reader| reader < position)).copied().unwrap_or(usize::MAX);
            if let Some(image) = self.saved.get(&(id, port)) {
                if next == usize::MAX {
                    self.saved.remove(&(id, port));
                    return false;
                }
                if next == position && definition != "output" {
                    inputs.push((id, port));
                    live = live.saturating_add(image.ready_host().map_or(0, |host| host.storage_bytes() as u64));
                }
                return true;
            }

            let NodeOutput::Device(image) = output else { return false };
            if output.is_thumbnail() {
                return false;
            }

            // An output or a reroute may share its producer's storage
            let key = Arc::as_ptr(&image.plane).cast::<()>() as usize;
            let entry = planes.entry(key).or_insert_with(|| {
                live = live.saturating_add(image.plane.bytes());
                (next, image.plane.bytes(), Vec::new())
            });
            entry.0 = entry.0.min(next);
            entry.2.push((id, port));
            true
        });

        if live > limit {
            let mut candidates = planes.into_iter().collect::<Vec<_>>();
            candidates.sort_unstable_by_key(|(_, (next, bytes, owners))| (*next, *bytes, owners.first().copied()));
            for (plane, (next, bytes, owners)) in candidates.into_iter().rev() {
                if live <= limit || next == position || cancelled() {
                    break;
                }

                if self.save(options, cooked, reuse, &owners, bytes) {
                    cooked.preview_cache.release_plane(plane);
                    live = live.saturating_sub(bytes);
                }
            }
        }

        for port in inputs {
            if cancelled() {
                break;
            }
            if let Some(image) = self.saved.get(&port)
                && Self::restore(options, cooked, port, image).is_some()
            {
                self.saved.remove(&port);
            }
        }
    }

    fn save(&mut self, options: &Options<'_>, cooked: &mut Cooked, reuse: &CookReuse, owners: &[Port], bytes: u64) -> bool {
        // Include checkpoints still held by a shared output or a deferred host reader
        const MAX_HOST_BYTES: u64 = 8 << 30;
        self.storage.retain(|(backing, _)| backing.is_live());
        let mut used = self.storage.iter().map(|(_, bytes)| bytes).sum::<u64>();

        // Validate all aliases before replacing any of them or releasing their shared cache entry
        let mut replacements = Vec::with_capacity(owners.len());
        for &(id, port) in owners {
            let Some(result) = cooked.nodes.get(&id) else { return false };
            let Some(NodeOutput::Device(image)) = result.outputs.get(port) else { return false };
            if used.saturating_add(bytes) > MAX_HOST_BYTES && image.ready_host().is_none() {
                return false;
            }

            let Some(host) = materialize(image, options) else { return false };
            if !image.can_reduce_on_device() || !host.integer_sampling() {
                return false;
            }

            if !self.storage.iter().any(|(backing, _)| backing.matches(host)) {
                used += bytes;
                self.storage.push((host.backing(), bytes));
            }
            replacements.push(((id, port), image.retry_input(), NodeOutput::Image(host.clone())));
        }

        for ((id, port), image, replacement) in replacements {
            let Some(result) = cooked.nodes.get_mut(&id) else { return false };
            self.saved.insert((id, port), image);
            Arc::make_mut(&mut result.outputs)[port] = replacement;
            reuse.release(result.key);
        }
        true
    }

    fn restore(options: &Options<'_>, cooked: &mut Cooked, (id, port): Port, image: &MaterialImage) -> Option<()> {
        let node = cooked.nodes.get_mut(&id)?;
        let (plane, stats) = options.blur_executor?.restore_preview(image.ready_host()?, options.cancel)?;
        let restored = image.restored(plane)?;
        *Arc::make_mut(&mut node.outputs).get_mut(port)? = NodeOutput::Device(Arc::new(restored));
        if let Some(work) = options.device_work {
            work.lock().unwrap_or_else(std::sync::PoisonError::into_inner).record_submission(&stats);
        }
        Some(())
    }
}

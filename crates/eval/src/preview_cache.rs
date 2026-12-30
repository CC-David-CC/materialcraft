//! Optional editor images compete for a byte budget. Required images, transient
//! kernel inputs and the small node cards are outside this budget.
use crate::{Cooked, NodeOutput, NodeResult, PreviewSource, cook_reuse::CookReuse, editor_preview::EditorPreview};
use materialcraft_core::NodeId;
use std::{collections::BTreeMap, sync::Arc};

mod budget;
mod entry;
pub(crate) use budget::Budget;
use budget::allowance;
use entry::Entry;

/// Ranking of the optional full-size planes in one published preview.
/// No strong buffer references: a dropped result can be recycled immediately.
#[derive(Clone, Debug, Default)]
pub struct PreviewCache {
    budget: u64,
    admission: Option<u64>,
    last_measured: Option<u64>,
    had_measurement: bool,
    missing_samples: usize,
    bytes: u64,
    planes: BTreeMap<usize, Entry>,
    required: std::collections::BTreeSet<usize>,
}

impl PreviewCache {
    pub fn budget(&self) -> u64 {
        self.budget
    }
    pub(crate) fn had_measurement(&self) -> bool {
        self.had_measurement
    }

    /// Number of retirement decisions made without a current adapter reading
    pub fn missing_samples(&self) -> usize {
        self.missing_samples
    }

    /// Maximum optional storage eligible for new planes at the last decision
    pub fn admission(&self) -> u64 {
        self.admission.unwrap_or_default()
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }
    pub fn len(&self) -> usize {
        self.planes.len()
    }
    pub fn is_empty(&self) -> bool {
        self.planes.is_empty()
    }

    fn admit(&mut self, plane: usize, bytes: u64, benefit: f64, owner: (NodeId, usize), regular: bool) {
        let entry = self.planes.entry(plane).or_insert_with(|| {
            self.bytes = self.bytes.saturating_add(bytes);
            Entry { owners: Vec::new(), bytes, score: 0.0, regular, compaction_failed: false }
        });
        entry.regular |= regular;
        entry.owners.push(owner);
        entry.score = entry.score.max(benefit / bytes.max(1) as f64);
    }

    fn remove(&mut self, plane: usize) -> Option<Entry> {
        let entry = self.planes.remove(&plane)?;
        self.bytes = self.bytes.saturating_sub(entry.bytes);
        Some(entry)
    }

    pub(crate) fn release_plane(&mut self, plane: usize) {
        self.required.remove(&plane);
        self.remove(plane);
    }

    fn victim(&self) -> Option<usize> {
        self.planes
            .iter()
            .filter(|(_, entry)| !entry.compaction_failed)
            .min_by(|(_, a), (_, b)| a.regular.cmp(&b.regular).then_with(|| a.score.total_cmp(&b.score)).then_with(|| a.owners.cmp(&b.owners)))
            .map(|(&key, _)| key)
    }

    fn trim(&mut self, nodes: &mut BTreeMap<NodeId, NodeResult>, source: &Arc<PreviewSource>, reuse: Option<&CookReuse>) {
        while self.bytes > self.budget {
            let Some(plane) = self.victim() else { break };
            let Some(entry) = self.planes.get_mut(&plane) else { break };
            entry.owners.retain(|&(id, port)| {
                let Some(result) = nodes.get_mut(&id) else { return false };
                if !source.compact(id, port, result) {
                    return true;
                }
                if let Some(reuse) = reuse {
                    reuse.release(result.key);
                }
                false
            });
            if entry.owners.is_empty() {
                self.remove(plane);
            } else {
                // Skip failed compactions so other planes can still retire
                entry.compaction_failed = true;
            }
        }
    }

    fn refresh(&mut self, editor: &EditorPreview) {
        let Some(executor) = editor.source.executor.as_deref() else { return };
        self.had_measurement |= editor.budget.had_measurement;
        let admission = if let Some(measured) = editor.budget.measured(executor) {
            self.had_measurement = true;
            self.last_measured = Some(measured);
            self.budget = measured;
            measured
        } else {
            // A missing reading cannot grant new allocations against stale free VRAM
            // Preserve only previously charged storage, subject to any pressure already seen
            self.missing_samples += 1;
            let previous = editor.previous_cache().map_or(0, |cache| cache.bytes.min(cache.budget));
            let limit = self.last_measured.or(editor.budget.initial).unwrap_or(editor.budget.ceiling);
            let fallback = if self.had_measurement { 0 } else { editor.budget.fallback };
            self.budget = self.bytes.max(previous).max(fallback).min(limit);
            fallback.min(limit)
        };
        if self.admission != Some(admission) {
            executor.set_preview_storage_limit(admission / 8);
        }
        self.admission = Some(admission);
    }

    fn eligible(&self, editor: &EditorPreview, id: NodeId, plane: usize, bytes: u64) -> bool {
        if bytes == 0 || bytes > self.budget {
            return false;
        }
        if self.admission() == self.budget || self.planes.contains_key(&plane) {
            return true;
        }

        // The previous cook still owns these planes, so pointer identity cannot be recycled
        bytes <= self.admission().saturating_sub(self.bytes)
            || (editor.reuses(id) && editor.previous_cache().is_some_and(|cache| cache.planes.contains_key(&plane)))
    }

    pub(crate) fn retire(cooked: &mut Cooked, editor: &EditorPreview, id: NodeId, cost: f64, reuse: &CookReuse) {
        let Some(result) = cooked.nodes.get_mut(&id) else { return };
        let cache = &mut cooked.preview_cache;
        cache.refresh(editor);
        for port in 0..result.outputs.len() {
            let output = &result.outputs[port];
            let NodeOutput::Device(image) = output else { continue };
            if output.is_thumbnail() {
                continue;
            }
            let plane = Arc::as_ptr(&image.plane).cast::<()>() as usize;
            if editor.pinned.contains(&id) {
                // A material output can alias its producer at no extra cost
                cache.required.insert(plane);
                cache.remove(plane);
                continue;
            }
            if cache.required.contains(&plane) {
                continue;
            }
            let bytes = image.plane.bytes();
            let eligible = cache.eligible(editor, id, plane, bytes);
            if let Some(weight) = editor.candidates.get(&id)
                && eligible
            {
                cache.admit(plane, bytes, cost * weight, (id, port), true);
            } else if eligible
                && let Some(&shared) = editor.spare_inputs.get(&id)
                && (shared
                    || result.gpu.as_ref().is_some_and(|work| work.dispatches > 1)
                    || editor.reuses(id) && editor.previous_cache().is_some_and(|previous| previous.planes.contains_key(&plane)))
            {
                // Rank single-reader inputs by rebuild cost per byte after regular candidates
                cache.admit(plane, bytes, cost, (id, port), false);
            } else if editor.source.compact(id, port, result) {
                reuse.release(result.key);
            } else {
                cache.admit(plane, bytes, 0.0, (id, port), false);
                if let Some(entry) = cache.planes.get_mut(&plane) {
                    entry.compaction_failed = true;
                }
            }
        }
        cache.trim(&mut cooked.nodes, &editor.source, Some(reuse));
    }
}

impl Cooked {
    /// Reclaim expendable planes before cloning an old preview for another
    /// cook. Never wait for a driver query or re-evaluate the graph here.
    pub fn trim_preview_cache(&mut self) {
        let Some(source) = &self.preview_source else { return };
        if self.preview_cache.is_empty() {
            return;
        }
        let Some(executor) = source.executor.as_deref() else { return };
        let Some((total, free)) = executor.preview_memory() else { return };
        let Some(size) = self.parent_size else { return };
        self.preview_cache.had_measurement = true;
        let budget = allowance(total, free, size);
        if budget < self.preview_cache.budget || self.preview_cache.bytes > self.preview_cache.budget {
            let budget = budget.min(self.preview_cache.budget);
            for entry in self.preview_cache.planes.values_mut() {
                entry.compaction_failed = false;
            }
            let admission = self.preview_cache.admission().min(budget);
            self.preview_cache.admission = Some(admission);
            executor.set_preview_storage_limit(admission / 8);
            self.preview_cache.budget = budget;
            self.preview_cache.trim(&mut self.nodes, source, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::budget::{GIB, MIB};
    use super::*;

    #[test]
    fn headroom_controls_optional_retention_even_on_large_adapters() {
        let normal = allowance(4 * GIB, 3 * GIB, [2048; 2]);
        assert!(normal > 0);
        assert!(normal < allowance(16 * GIB, 10 * GIB, [2048; 2]));
        assert!(normal > allowance(4 * GIB, 1200 * MIB, [2048; 2]));
        assert_eq!(allowance(32 * GIB, 512 * MIB, [2048; 2]), 0);
        assert!(allowance(8 * GIB, 2 * GIB, [1024; 2]) > allowance(8 * GIB, 2 * GIB, [4096; 2]));
    }

    #[test]
    fn higher_rebuild_cost_per_byte_survives_and_aliases_count_once() {
        let mut cache = PreviewCache::default();
        cache.admit(1, 64, 10.0, (NodeId(1), 0), true);
        cache.admit(2, 256, 20.0, (NodeId(2), 0), true);
        assert_eq!(cache.victim(), Some(2));
        let before = cache.bytes();
        cache.admit(2, 256, 80.0, (NodeId(3), 0), true);
        assert_eq!(cache.bytes(), before);
        assert_eq!(cache.victim(), Some(1));
    }
}

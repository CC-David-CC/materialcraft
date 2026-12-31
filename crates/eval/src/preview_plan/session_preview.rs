use super::{PreviewPlan, Step};
use crate::{Cache, Cooked, Options, PreviewSampling, prepared_graph::PreparedGraph, preview_delta};
use materialcraft_core::{EvaluationEnvironment, Graph, NodeId, Package};
use materialcraft_nodes::atomic::BlurExecutor;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};

#[derive(Clone)]
pub(crate) struct SessionPreview<'a> {
    graph: usize,
    cache: Weak<Mutex<Cache>>,
    executor: Option<Weak<dyn BlurExecutor>>,
    previous: Option<&'a Cooked>,
}

impl<'a> Options<'a> {
    /// Session decoders read exclusively from the supplied package and its dependencies.
    pub fn session_preview(
        decoder: &'a crate::ResourceDecoder<'a>,
        environment: EvaluationEnvironment,
        graph: usize,
        cache: &Arc<Mutex<Cache>>,
        executor: Option<&'a Arc<dyn BlurExecutor>>,
        previous: Option<&'a Cooked>,
    ) -> Self {
        let mut options = Self::new(decoder);
        options.environment = environment;
        options.blur_executor = executor.map(Arc::as_ref);
        options.session = Some(SessionPreview { graph, cache: Arc::downgrade(cache), executor: executor.map(Arc::downgrade), previous });
        options
    }
}

impl SessionPreview<'_> {
    pub(crate) fn matches(&self, index: usize, cache: &Mutex<Cache>, options: &Options<'_>) -> bool {
        index == self.graph
            && std::ptr::eq(self.cache.as_ptr(), cache)
            && options.snapshot_inputs()
            && options.only.is_none()
            && options.max_size.is_none()
            && options.cancel.is_none()
            && options.editor.is_none()
            && !options.replay
            && !options.keep_device_outputs
            && options.inputs.is_empty()
            && options.overrides.is_empty()
            && options.previous_sampling.is_some()
            && match (&self.executor, options.blur_executor) {
                (None, None) => true,
                (Some(saved), Some(current)) => std::ptr::addr_eq(saved.as_ptr(), current),
                _ => false,
            }
    }

    pub(crate) fn record(
        &self,
        package: &Package,
        graph: &Graph,
        prepared: &PreparedGraph<'_>,
        options: &Options<'_>,
        generation: u64,
    ) -> Option<Arc<PreviewPlan>> {
        if graph.nodes.len() != prepared.order.len() {
            return None;
        }

        let positions: BTreeMap<_, _> = graph.nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
        let mut inputs = BTreeSet::new();
        if graph
            .connections
            .iter()
            .any(|edge| !positions.contains_key(&edge.from) || !positions.contains_key(&edge.to) || !inputs.insert((edge.to, &edge.to_port)))
        {
            return None;
        }

        let steps = prepared
            .order
            .iter()
            .map(|&id| Some(Step { position: *positions.get(&id)?, parents: prepared.dependencies(id).map(|edge| edge.from).collect() }))
            .collect::<Option<Vec<_>>>()?;
        Some(self.snapshot(package, options, generation, steps.into()))
    }

    fn snapshot(&self, package: &Package, options: &Options<'_>, generation: u64, steps: Arc<[Step]>) -> Arc<PreviewPlan> {
        Arc::new(PreviewPlan {
            package: package.clone(),
            graph: self.graph,
            environment: options.environment,
            pattern_budget: options.pattern_budget,
            generation,
            cache: self.cache.clone(),
            executor: self.executor.clone(),
            steps,
        })
    }

    pub(crate) fn resume(
        &self,
        package: &Package,
        options: &Options<'_>,
        generation: u64,
        cooked: &mut Cooked,
        sampling: &mut PreviewSampling,
    ) -> Option<Vec<NodeId>> {
        let old = self.previous?;
        let plan = old.preview_plan.as_ref()?;
        let before = plan.package.graphs.get(self.graph)?;
        let after = package.graphs.get(self.graph)?;
        let same_graph = std::ptr::eq(&**before, &**after);
        if old.cancelled
            || self.graph != plan.graph
            || generation != plan.generation
            || !self.cache.ptr_eq(&plan.cache)
            || !match (&self.executor, &plan.executor) {
                (None, None) => true,
                (Some(a), Some(b)) => a.ptr_eq(b),
                _ => false,
            }
            || options.pattern_budget != plan.pattern_budget
            || options.environment != plan.environment
            || options.environment.time_seconds.to_bits() != plan.environment.time_seconds.to_bits()
            || !old.preview_sampling.as_deref().map_or_else(
                || options.previous_sampling.is_some_and(PreviewSampling::is_empty),
                |previous| options.previous_sampling.is_some_and(|current| std::ptr::eq(previous, current)),
            )
            || old.nodes.len() != plan.steps.len()
            || old.nodes.values().any(|r| r.error.is_some() || r.outputs.is_empty())
            || !plan.same_sources(package)
            || !same_graph
                && (before.connections != after.connections
                    || before.nodes.len() != after.nodes.len()
                    || !before.nodes.iter().zip(&after.nodes).all(|(a, b)| a.id == b.id && a.def == b.def)
                    || !preview_delta::same_settings(before, after))
        {
            return None;
        }

        if same_graph {
            cooked.nodes.clone_from(&old.nodes);
            for (&id, result) in &mut cooked.nodes {
                result.cached = true;
                result.gpu = None;
                result.ms = 0.0;
                if let Some(observer) = options.observer {
                    (observer.finished)(id, result);
                }
            }
            cooked.preview_plan = Some(plan.clone());
            cooked.preview_sampling.clone_from(&old.preview_sampling);
            return Some(Vec::new());
        }

        let changed = preview_delta::changed_values(&before.inputs, &after.inputs);
        if !changed.is_empty() && (after.output_size_function.is_some() || after.seed_function.is_some()) {
            return None;
        }

        // Only clean nodes enter the result here, so a missing parent propagates the edit
        let mut dirty = Vec::new();
        for step in plan.steps.iter() {
            let node = &after.nodes[step.position];
            let id = node.id;
            if !step.parents.iter().all(|p| cooked.nodes.contains_key(p))
                || preview_delta::affected(node, &changed, false)
                || !preview_delta::same_node(&before.nodes[step.position], node)
            {
                dirty.push(id);
                continue;
            }

            let Some(mut result) = old.nodes.get(&id).cloned() else {
                dirty.push(id);
                continue;
            };

            result.cached = true;
            result.gpu = None;
            result.ms = 0.0;
            if let Some(state) = &old.preview_sampling {
                sampling.copy_node(id, state);
            }
            if let Some(observer) = options.observer {
                (observer.finished)(id, &result);
            }
            cooked.nodes.insert(id, result);
        }
        if dirty.is_empty() {
            cooked.preview_sampling.clone_from(&old.preview_sampling);
        }
        cooked.preview_plan = Some(self.snapshot(package, options, generation, plan.steps.clone()));
        Some(dirty)
    }
}

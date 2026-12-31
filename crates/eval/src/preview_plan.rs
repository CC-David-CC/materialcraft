//! Reuse the last published session preview. A plan owns document snapshots and indices,
//! never pixels or a chain of older cooks. Rewiring falls back to normal graph preparation.
mod session_preview;
mod step;

use crate::Cache;
use materialcraft_core::{EvaluationEnvironment, Package};
use materialcraft_nodes::atomic::BlurExecutor;
pub(crate) use session_preview::SessionPreview;
use std::sync::{Arc, Mutex, Weak};
use step::Step;

pub struct PreviewPlan {
    package: Package,
    graph: usize,
    environment: EvaluationEnvironment,
    pattern_budget: materialcraft_nodes::pattern::PatternBudget,
    cache: Weak<Mutex<Cache>>,
    generation: u64,
    executor: Option<Weak<dyn BlurExecutor>>,
    steps: Arc<[Step]>,
}

impl std::fmt::Debug for PreviewPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewPlan").field("graph", &self.graph).field("steps", &self.steps.len()).finish_non_exhaustive()
    }
}

impl PreviewPlan {
    fn same_sources(&self, new: &Package) -> bool {
        let old = &self.package;
        old.version == new.version
            && old.format_version == new.format_version
            && old.name == new.name
            && old.resources == new.resources
            && old.graphs.len() == new.graphs.len()
            && old.graphs.iter().zip(&new.graphs).enumerate().all(|(i, (a, b))| i == self.graph || std::ptr::eq(&**a, &**b))
            && old.dependencies.len() == new.dependencies.len()
            && old.dependencies.iter().all(|(path, source)| new.dependencies.get(path).is_some_and(|other| Arc::ptr_eq(source, other)))
    }
}

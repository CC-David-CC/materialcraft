//! Run independent root nodes concurrently. A nested graph keeps its heap-driven evaluator;
//! pixel kernels in either branch continue to use the shared Rayon pool.
use crate::{Cooked, NodeResult, Options, PreviewSampling, prepared_graph::PreparedGraph};
use materialcraft_core::NodeId;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap},
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::{Condvar, Mutex, PoisonError, atomic::Ordering},
};

// Small previews cost less than creating workers for parallel branches
const PARALLEL_PIXELS: u64 = 1024 * 1024;
const MIN_BRANCH_NODES: usize = 8;

pub(crate) fn workers(graph: &PreparedGraph<'_>, options: &Options<'_>) -> usize {
    let (w, h) = crate::node_size::limit(graph.parent_base.size, options.max_size);
    if options.depth != 0 || options.max_size.is_some() || graph.order.len() < MIN_BRANCH_NODES || u64::from(w) * u64::from(h) < PARALLEL_PIXELS {
        return 1;
    }
    let available = std::thread::available_parallelism().map_or(1, |n| n.get());
    // Independent branches can perform serial work outside the pixel pool.
    #[cfg(not(target_arch = "wasm32"))]
    let available = available.min(rayon::current_num_threads());
    let requested = std::env::var("MATERIALCRAFT_BRANCH_WORKERS").ok().and_then(|s| s.parse::<std::num::NonZeroUsize>().ok());
    if let Some(requested) = requested {
        return requested.get().min(available).min(graph.order.len());
    }

    // Independent kernels also share the pixel worker pool and hold their intermediate images
    const CONCURRENT_PIXELS: u64 = 3 * 2048 * 2048;
    let image_lanes = (CONCURRENT_PIXELS / (u64::from(w) * u64::from(h))).max(1) as usize;
    let capacity = available.min(available.div_ceil(2).max(2)).min(image_lanes);
    if capacity == 1 {
        return 1;
    }

    let mut finish = BTreeMap::new();
    let mut work = 0u64;
    let mut critical = 1u64;
    for &id in &graph.order {
        let before = graph.dependencies(id).filter_map(|edge| finish.get(&edge.from)).copied().max().unwrap_or(0u64);
        let cost = estimated_cost(options, id);
        let end = before.saturating_add(cost);
        work = work.saturating_add(cost);
        critical = critical.max(end);
        finish.insert(id, end);
    }
    work.div_ceil(critical).max(1).min(capacity as u64) as usize
}

fn estimated_cost(options: &Options<'_>, id: NodeId) -> u64 {
    options.observer.and_then(|obs| obs.previous_ms.get(&id)).map_or(1, |ms| (ms * 1000.0) as u64).max(1)
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
struct Rank {
    focused: bool,
    downstream_cost: u64,
    position: Reverse<usize>,
}

struct Schedule {
    remaining: BTreeMap<NodeId, usize>,
    consumers: BTreeMap<NodeId, Vec<NodeId>>,
    rank: BTreeMap<NodeId, Rank>,
    ready: BinaryHeap<(Rank, NodeId)>,
    readers: crate::readers::Readers,
    active: usize,
    cooked: Cooked,
    sampling: PreviewSampling,
}

impl Schedule {
    fn new(graph: &PreparedGraph<'_>, options: &Options<'_>) -> Self {
        let mut remaining: BTreeMap<_, _> = graph.order.iter().map(|&id| (id, 0)).collect();
        let mut consumers: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for &id in &graph.order {
            let mut count = 0;
            for edge in graph.dependencies(id) {
                if remaining.contains_key(&edge.from) {
                    consumers.entry(edge.from).or_default().push(id);
                    count += 1;
                }
            }
            remaining.insert(id, count);
        }
        let focused = options.observer.and_then(|o| o.focus).map(|id| graph.required_nodes(&[id])).unwrap_or_default();
        let mut rank: BTreeMap<_, Rank> = BTreeMap::new();
        for (position, &id) in graph.order.iter().enumerate().rev() {
            let longest = consumers.get(&id).into_iter().flatten().filter_map(|next| rank.get(next)).map(|r| r.downstream_cost).max().unwrap_or(0);
            let cost = estimated_cost(options, id);
            rank.insert(id, Rank { focused: focused.contains(&id), downstream_cost: longest.saturating_add(cost), position: Reverse(position) });
        }
        let ready = remaining.iter().filter(|(_, count)| **count == 0).map(|(&id, _)| (rank[&id], id)).collect();
        Self {
            remaining,
            consumers,
            rank,
            ready,
            readers: crate::readers::Readers::new(graph, options),
            active: 0,
            cooked: Cooked::default(),
            sampling: PreviewSampling::default(),
        }
    }

    fn finish(&mut self, id: NodeId, result: NodeResult, mut sampling: PreviewSampling) {
        self.cooked.nodes.insert(id, result);
        self.sampling.append(&mut sampling);
        self.active -= 1;
        for next in self.consumers.get(&id).into_iter().flatten() {
            if let Some(count) = self.remaining.get_mut(next) {
                *count -= 1;
                if *count == 0 {
                    self.ready.push((self.rank[next], *next));
                }
            }
        }
    }
}

pub(crate) fn run(
    graph: &PreparedGraph<'_>,
    options: &Options<'_>,
    workers: usize,
    reuse: &crate::cook_reuse::CookReuse,
    execute: impl Fn(NodeId, &Cooked) -> Option<(NodeResult, PreviewSampling)> + Sync,
    sampling: &mut PreviewSampling,
    cooked: Cooked,
) -> Cooked {
    let schedule = Mutex::new(Schedule { cooked, ..Schedule::new(graph, options) });
    let available = Condvar::new();
    let worker = || {
        loop {
            let mut state = schedule.lock().unwrap_or_else(PoisonError::into_inner);
            let id = loop {
                if options.cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                    state.cooked.cancelled = true;
                }
                if state.cooked.cancelled {
                    available.notify_all();
                    return;
                }
                if let Some((_, id)) = state.ready.pop() {
                    break id;
                }
                if state.active == 0 {
                    return;
                }
                state = available.wait(state).unwrap_or_else(PoisonError::into_inner);
            };
            state.active += 1;
            let mut parents = Cooked::default();
            for edge in graph.dependencies(id) {
                if let Some(result) = state.cooked.nodes.get(&edge.from) {
                    parents.nodes.entry(edge.from).or_insert_with(|| result.clone());
                }
            }
            drop(state);

            let result = execute(id, &parents);
            if let (Some(observer), Some((result, _))) = (options.observer, &result) {
                (observer.finished)(id, result);
            }
            let mut state = schedule.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((result, sampling)) = result {
                state.finish(id, result, sampling);
                let Schedule { readers, cooked, .. } = &mut *state;
                readers.finish(graph, options, id, cooked, reuse);
            } else {
                state.cooked.cancelled = true;
            }
            available.notify_all();
        }
    };
    // Wake a sleeping sibling even when a kernel unwinds, then let the caller report the failure.
    let guarded = || {
        if let Err(error) = catch_unwind(AssertUnwindSafe(worker)) {
            schedule.lock().unwrap_or_else(PoisonError::into_inner).cooked.cancelled = true;
            available.notify_all();
            resume_unwind(error);
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..workers {
            if std::thread::Builder::new().name("materialcraft-branch".into()).spawn_scoped(scope, guarded).is_err() {
                break;
            }
        }
        guarded();
    });
    let mut state = schedule.into_inner().unwrap_or_else(PoisonError::into_inner);
    sampling.append(&mut state.sampling);
    state.cooked
}

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_core::{Graph, Package};

    #[test]
    fn independent_nodes_with_identical_content_share_one_evaluation() {
        let mut graph = Graph::new("Repeated source");
        graph.size = [10; 2];
        for _ in 0..8 {
            graph.add_node("uniform", [0.0; 2]);
        }
        let mut package = Package::new("Repeated source");
        package.graphs.push(graph);
        let options = Options::new(&|_| None);
        let cache = Mutex::new(crate::Cache::default());
        let cold = crate::cook(&package, 0, &options, &cache);
        assert_eq!(cold.nodes.values().filter(|node| !node.cached).count(), 1);
        let warm = crate::cook(&package, 0, &options, &cache);
        assert!(warm.nodes.values().all(|node| node.cached && node.error.is_none()));
    }
}

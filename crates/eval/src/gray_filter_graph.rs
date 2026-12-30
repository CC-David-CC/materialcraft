use crate::{Cache, Cooked, NodeOutput, NodeResult, Options, prepared_graph::PreparedGraph};
use materialcraft_core::{NodeId, OutputFormat, Value};
use materialcraft_nodes::atomic::{GrayFilter, WarpSampling};
use materialcraft_nodes::ops::SWITCH_BLEND_MODE;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, PoisonError},
};

// Finish the longer input chain before its sibling. A running blend then consumes each warp
// as it is produced, instead of holding every directional sample until the first blend
fn filter_order(graph: &PreparedGraph<'_>, output: NodeId) -> Vec<NodeId> {
    let mut depths = BTreeMap::new();
    for &id in &graph.order {
        let upstream = graph.dependencies(id).filter_map(|edge| depths.get(&edge.from)).max().copied().unwrap_or(0usize);
        depths.insert(id, upstream + 1);
    }
    let mut seen = BTreeSet::new();
    let mut pending = vec![(output, false)];
    let mut order = Vec::with_capacity(graph.order.len());
    while let Some((id, expanded)) = pending.pop() {
        if expanded {
            order.push(id);
        } else if seen.insert(id) {
            pending.push((id, true));
            let start = pending.len();
            pending.extend(graph.dependencies(id).map(|edge| (edge.from, false)));
            pending[start..].sort_unstable_by_key(|(id, _)| depths.get(id).copied());
        }
    }
    order
}

/// An output-only instance whose intermediate grayscale pictures have no host consumers
pub(crate) struct GrayFilterGraph {
    inputs: Vec<NodeId>,
    filters: Vec<GrayFilter>,
    output: NodeId,
    result: NodeResult,
    size: (u32, u32),
}

impl GrayFilterGraph {
    pub fn new(graph: &PreparedGraph<'_>, properties: &Cooked, options: &Options<'_>) -> Option<Self> {
        let [output] = options.only.as_deref()? else { return None };
        if options.depth == 0 || options.observer.is_some() || options.blur_executor.is_none() || graph.index.node(*output)?.def != "output" {
            return None;
        }

        let result = properties.nodes.get(output)?;
        let size = crate::node_size::limit(result.base.size, options.max_size);
        let inputs: Vec<_> = graph.order.iter().copied().filter(|&id| graph.index.node(id).is_some_and(|n| n.def == "input_grayscale")).collect();
        let mut slots: BTreeMap<_, _> = inputs.iter().enumerate().map(|(slot, &id)| (id, slot)).collect();
        let mut filters = Vec::new();
        let mut formats = Vec::new();
        for &id in &inputs {
            formats.push(properties.nodes.get(&id)?.base.format);
        }
        for id in filter_order(graph, *output) {
            let node = graph.index.node(id)?;
            let properties = properties.nodes.get(&id)?;
            let base = properties.base;
            if !matches!(base.format, OutputFormat::Inherit | OutputFormat::U8 | OutputFormat::U16)
                || crate::node_size::limit(base.size, options.max_size) != size
            {
                return None;
            }

            let input = |port| {
                let edge = graph.image_edge(id, port)?;
                (graph.ports(edge.from).1.first()?.id == edge.from_port).then(|| slots.get(&edge.from).copied()).flatten()
            };
            let scalar = |name: &str| properties.parameters.get(name)?.as_f32().filter(|v| v.is_finite());
            let step = match node.def.as_str() {
                "input_grayscale" => continue,
                // The chained warp samples bilinearly without a map offset
                "directional_warp"
                    if !properties.parameters.get("nearest").and_then(Value::as_bool).unwrap_or(false)
                        && properties.parameters.get("map_offset").and_then(Value::as_f32).unwrap_or(0.0) == 0.0 =>
                {
                    GrayFilter::DirectionalWarp {
                        source: input("input")?,
                        map: input("intensity_input")?,
                        sampling: WarpSampling::new(size.0, size.1, scalar("intensity")?, scalar("angle")?, base.tiling, base.format),
                    }
                }
                "blend"
                    if properties.parameters.get("mode").and_then(Value::as_i32) == Some(SWITCH_BLEND_MODE)
                        && graph.index.input_of(id, "mask").is_none()
                        && materialcraft_nodes::atomic::blend_crop(&properties.parameters).is_none() =>
                {
                    let opacity = scalar("opacity")?.clamp(0.0, 1.0);
                    let fg = input("foreground");
                    let bg = input("background");

                    // Only an already stored intermediate can pass an endpoint without another conversion
                    let selected = if opacity == 1.0 {
                        fg
                    } else if opacity == 0.0 {
                        bg
                    } else {
                        None
                    };
                    if let Some(slot) = selected.filter(|&slot| slot >= inputs.len() && formats.get(slot) == Some(&base.format)) {
                        slots.insert(id, slot);
                        continue;
                    }

                    GrayFilter::Switch { foreground: fg.or(selected)?, background: bg.or(selected)?, opacity, destination: base.format }
                }
                "output" if id == *output => {
                    let source = input("input")?;
                    if filters.is_empty() || source + 1 != inputs.len() + filters.len() {
                        return None;
                    }

                    continue;
                }

                _ => return None,
            };

            slots.insert(id, inputs.len() + filters.len());
            filters.push(step);
            formats.push(base.format);
        }
        (filters.len() >= 2
            && filters.iter().any(|f| matches!(f, GrayFilter::DirectionalWarp { .. }))
            && filters.iter().any(|f| matches!(f, GrayFilter::Switch { .. })))
        .then(|| Self { inputs, filters, output: *output, result: result.clone(), size })
    }

    pub fn run(mut self, cooked: &Cooked, options: &Options<'_>, cache: &Mutex<Cache>, generation: u64) -> Option<(NodeId, NodeResult)> {
        let mut inputs = Vec::with_capacity(self.inputs.len());
        let mut keys = Vec::with_capacity(self.inputs.len());
        for id in &self.inputs {
            let result = cooked.nodes.get(id)?;
            let NodeOutput::Image(image) = result.outputs.first()? else { return None };
            if !image.is_gray() || !image.integer_sampling() || (image.width(), image.height()) != self.size || result.error.is_some() {
                return None;
            }
            inputs.push(image);
            keys.push(result.key);
        }
        self.result.key = crate::cache_key::hash_of(&("resident grayscale filters", &self.filters, keys, self.size));
        let hit = {
            let mut history = cache.lock().unwrap_or_else(PoisonError::into_inner);
            (history.generation == generation && history.enabled()).then(|| history.get(self.result.key)).flatten()
        };
        if let Some(hit) = hit {
            self.result.outputs = hit.values;
            self.result.cached = true;
            self.result.ms = 0.0;
            return Some((self.output, self.result));
        }

        let start = crate::now_ms();
        let (image, stats) = options.blur_executor?.gray_filters(&inputs, &self.filters, options.cancel)?;
        if let Some(work) = options.device_work {
            work.lock().unwrap_or_else(std::sync::PoisonError::into_inner).record_filters(self.inputs.len(), &self.filters, &stats);
        }
        if let Some(progress) = options.gpu_progress {
            progress.fetch_add(stats.dispatches as usize, std::sync::atomic::Ordering::Relaxed);
        }
        self.result.outputs = Arc::new(vec![NodeOutput::Image(image)]);
        self.result.cached = false;
        self.result.ms = (crate::now_ms() - start) as f32;
        self.result.gpu = Some(Arc::new(stats));
        Some((self.output, self.result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_core::{Graph, Package};

    #[test]
    fn four_directional_samples_fit_in_fewer_working_planes_than_eager_warps() {
        let mut graph = Graph::new("Accumulation");
        let input = graph.add_node("input_grayscale", [0.0; 2]);
        let warps: Vec<_> = (0..4).map(|_| graph.add_node("directional_warp", [0.0; 2])).collect();
        let mut accumulated = input;
        for warp in warps {
            graph.connect(input, "output", warp, "input").unwrap();
            let blend = graph.add_node("blend", [0.0; 2]);
            graph.connect(warp, "output", blend, "foreground").unwrap();
            graph.connect(accumulated, "output", blend, "background").unwrap();
            accumulated = blend;
        }
        let output = graph.add_node("output", [0.0; 2]);
        graph.connect(accumulated, "output", output, "input").unwrap();
        let package = Package::default();
        let options = Options::new(&|_| None);
        let prepared = PreparedGraph::new(&package, &graph, &options, &BTreeMap::new());
        let order = filter_order(&prepared, output);
        let mut uses: BTreeMap<_, usize> = BTreeMap::new();
        for edge in &graph.connections {
            *uses.entry(edge.from).or_default() += 1;
        }
        let mut live = BTreeSet::new();
        let mut peak = 0;
        for id in order {
            if id != input && id != output {
                live.insert(id);
                peak = peak.max(live.len());
            }
            for edge in prepared.dependencies(id) {
                assert!(edge.from == input || live.contains(&edge.from));
                let uses = uses.get_mut(&edge.from).unwrap();
                *uses -= 1;
                if *uses == 0 {
                    live.remove(&edge.from);
                }
            }
        }
        let directions = graph.nodes.iter().filter(|n| n.def == "directional_warp").count();
        assert!(peak < directions);
    }
}

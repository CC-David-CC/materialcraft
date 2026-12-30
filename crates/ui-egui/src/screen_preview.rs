//! Screen-sized feedback when a cached picture lacks visible detail or its new extent is unknown.
use materialcraft_engine::{
    core::{NodeId, Package},
    eval::{Cache, NodeResult, Options, PreviewSampling},
};
use std::sync::{Mutex, atomic::Ordering};

pub(crate) struct Request {
    pub node: NodeId,
    pub side: u32,
    pub cache_bytes: usize,
}

impl Request {
    /// A draft can resolve an unknown extent or supply detail missing from a small cached image
    pub fn for_resize(app: &crate::MaterialCraftApp) -> Option<Self> {
        const SLOW_PREVIEW_MS: f32 = 500.0;
        let session = &app.session;
        let previous = session.cooked.parent_size?;
        let size = session.graph().ok()?.parent_size_px();
        if previous == size || !app.ui.dock.is_visible(crate::docking::Panel::View2d) {
            return None;
        }

        let (id, port) = crate::view2d::active_target(app)?;
        let result = session.cooked.nodes.get(&id)?;
        let extent = |port: usize| result.outputs.get(port)?.image_info().map(|(size, _)| (port, size));
        let (port, [old_width, old_height]) = extent(port).or_else(|| extent(0))?;
        let screen_side = (app.view2d.viewport_side? / 2).max(1);
        let old_side = old_width.max(old_height);
        let relative = result.output_base(port)?.scales_with_parent;
        let pixels = if relative {
            // A four-pixel source can be resized instantly, but it cannot describe the material
            if !(size[0] > previous[0] || size[1] > previous[1]) || size[0].max(size[1]) <= screen_side {
                return None;
            }

            screen_side
        } else {
            if session.cooked.ms < SLOW_PREVIEW_MS || !app.ui.image_camera.fit {
                return None;
            }

            // A temporary mip can spend roughly a quarter second on the material's measured workload
            const DRAFT_TIME_MS: f32 = 250.0;
            let estimated = (old_side as f32 * (DRAFT_TIME_MS / session.cooked.ms.max(1.0)).sqrt()) as u32;
            screen_side.min(estimated).max(1)
        };

        let side = 1u32 << pixels.ilog2();
        if (relative && side <= old_side) || (!relative && side >= old_side) {
            return None;
        }

        // Eight screen-sized RGBA planes can retain the small shared ancestors for this pass
        const DRAFT_PLANES: u64 = 8;
        let cache_bytes = (u64::from(side) * u64::from(side))
            .saturating_mul(DRAFT_PLANES * 4 * size_of::<f32>() as u64)
            .min(u64::from(session.cook_resources.cache_mib) << 20) as usize;
        Some(Request { node: id, side, cache_bytes })
    }

    /// Cook the selected branch on the active cook worker before it starts the full-size graph
    pub fn cook(self, package: &Package, graph: usize, options: &Options<'_>) -> Option<(NodeId, NodeResult)> {
        let cancelled = || options.cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));
        if cancelled() {
            return None;
        }

        let mut preview = options.clone();
        preview.observer = None;
        preview.only = Some(vec![self.node]);
        preview.max_size = Some(self.side);
        preview.preserve_preview_lookups = true;
        let empty = PreviewSampling::default();
        preview.previous_sampling = Some(&empty);

        // The temporary picture must not evict the full-size cache or set up a GPU device
        preview.blur_executor = None;
        let cache = Mutex::new(Cache::new(self.cache_bytes));
        let mut cooked = materialcraft_engine::eval::cook(package, graph, &preview, &cache);
        if cooked.cancelled || cancelled() {
            return None;
        }

        let picture = cooked.nodes.remove(&self.node).filter(|node| node.error.is_none())?;
        Some((self.node, picture))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_engine::core::Graph;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn a_manual_view_gets_a_real_draft_only_when_its_resized_source_lacks_detail() {
        let mut graph = Graph::new("Preview");
        graph.size = [1; 2];
        let node = graph.add_node("uniform", [0.0; 2]);
        let mut package = Package::new("Preview");
        package.graphs.push(graph);
        let mut app = crate::MaterialCraftApp::headless(materialcraft_engine::Session::new(package), crate::UiState::default());
        app.session.view2d.node = Some(node);
        app.view2d.viewport_side = Some(512);
        app.ui.image_camera.fit = false;
        app.session.cook();
        app.run("graph.size", serde_json::json!({"width":4096})).unwrap();
        let draft = Request::for_resize(&app).expect("a two-pixel source needs new material detail");
        assert!(draft.side > 2 && draft.side < 4096);
        app.run("graph.size", serde_json::json!({"width":512})).unwrap();
        app.session.cook();
        app.run("graph.size", serde_json::json!({"width":4096})).unwrap();
        assert!(Request::for_resize(&app).is_none(), "an adequate cached picture is immediately usable");
    }

    #[test]
    fn the_fitted_picture_uses_the_authored_extent_and_respects_cook_cancellation() {
        let mut graph = Graph::new("Preview");
        graph.size = [6; 2];
        let node = graph.add_node("uniform", [0.0; 2]);
        let mut package = Package::new("Preview");
        package.graphs.push(graph);
        let request = || Request { node, side: 16, cache_bytes: 0 };
        let stopped = AtomicBool::new(false);
        let mut options = Options::new(&|_| None);
        options.cancel = Some(&stopped);

        let (id, picture) = request().cook(&package, 0, &options).unwrap();
        assert_eq!(id, node);
        assert_eq!(picture.base.size, package.graphs[0].size_px());
        assert!(picture.outputs[0].as_image().unwrap().width() < picture.base.size[0]);
        let cache = Mutex::new(Cache::default());
        let full = materialcraft_engine::eval::cook(&package, 0, &options, &cache);
        assert_eq!(full.image(node, 0).unwrap().width(), picture.base.size[0]);

        stopped.store(true, Ordering::Relaxed);
        assert!(request().cook(&package, 0, &options).is_none());
    }
}

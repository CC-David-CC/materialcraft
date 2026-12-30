use std::sync::Arc;

use materialcraft_engine::core::{NodeId, OutputFormat};
use materialcraft_engine::eval::NodeOutput;

use super::picture_source::{PictureSource, picture};
use super::shown_image::ShownImage;
#[cfg(not(target_arch = "wasm32"))]
use super::suspended_preview::SuspendedPreview;
use crate::MaterialCraftApp;

/// The image the 2D view shows this frame
#[derive(Clone)]
pub(super) struct Shown {
    pub(super) node: NodeId,
    pub(super) image: ShownImage,
    /// Display and navigation extent for the current request. The cooked image retains its original size
    pub(super) size: [u32; 2],
    /// Identifies the cooked image: its result, its size and its port
    pub(super) key: u64,
    pub(super) refining_to: Option<[u32; 2]>,
    pub(super) draft: bool,
    /// The largest whole value of the image's format; float formats have none
    pub(super) levels: Option<u32>,
    /// Bits per channel, as the size line names them
    pub(super) bits: &'static str,
}

impl Shown {
    fn picture(app: &MaterialCraftApp, node: NodeId, port: usize) -> Option<(&materialcraft_engine::eval::NodeResult, PictureSource)> {
        let graph = super::pinned_image::graph(app);
        if graph == materialcraft_engine::GraphTarget::active(&app.session) {
            return picture(app, node, port);
        }

        if graph.document != app.session.document_id {
            return None;
        }

        Some((app.session.preview_cooked(graph.graph)?.nodes.get(&node)?, PictureSource::Accepted))
    }

    fn image_port(outputs: &[NodeOutput], port: usize) -> usize {
        if outputs.get(port).is_some_and(|output| !output.is_value()) { port } else { 0 }
    }

    /// Asks for the host pixels of a device image the window cannot draw on its device; one it can draw stays there
    pub(super) fn request_host(app: &mut MaterialCraftApp, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        if !app.cooker.suspended {
            app.view2d.suspended_preview = None;
        }

        let Some((node, port)) = super::pinned_image::target(app) else { return };
        let Some((result, _)) = Self::picture(app, node, port) else { return };
        if let Some(output @ NodeOutput::Device(image)) = result.outputs.get(Self::image_port(&result.outputs, port))
            && !app.view2d.device_shows(image, &app.session.view2d)
            && image.host_pending()
        {
            if output.is_thumbnail() {
                #[cfg(not(target_arch = "wasm32"))]
                if app.cooker.suspended {
                    let image = image.clone();
                    SuspendedPreview::request(app, ctx, image);
                }

                return;
            }

            let (ctx, viewport) = (ctx.clone(), ctx.viewport_id());
            image.request_host(move || ctx.request_repaint_of(viewport));
        }
    }

    pub(super) fn first_available_port(app: &MaterialCraftApp, node: NodeId) -> Option<usize> {
        let (result, _) = Self::picture(app, node, 0)?;
        if result.outputs.len() == 1 {
            return Self::from_target(app, node, 0).map(|_| 0);
        }

        crate::graph::visible_node_outputs(app, node)
            .map(|(port, _)| port)
            .find(|&port| result.outputs.get(port).is_some_and(|output| !output.is_value()) && Self::from_target(app, node, port).is_some())
    }

    pub(super) fn current(app: &MaterialCraftApp) -> Option<Shown> {
        super::pinned_image::target(app).and_then(|(node, port)| Self::from_target(app, node, port)).or_else(|| app.view2d.pinned.as_ref()?.image.clone())
    }

    fn from_target(app: &MaterialCraftApp, node: NodeId, port: usize) -> Option<Shown> {
        let (result, source) = Self::picture(app, node, port)?;

        // Draw a resident image without waiting for a host copy
        let port = Self::image_port(&result.outputs, port);
        let (image, thumbnail) = match result.outputs.get(port)? {
            NodeOutput::Device(image) if app.view2d.device_shows(image, &app.session.view2d) => (ShownImage::Device(Arc::clone(image)), false),
            #[cfg(not(target_arch = "wasm32"))]
            NodeOutput::Device(image) if app.cooker.suspended && image.ready_host().is_none() => {
                let held = app.view2d.suspended_preview.as_ref().filter(|held| held.source.ptr_eq(&Arc::downgrade(image)))?;

                // Even a same-size card has lost precision in the RGBA8 conversion
                (ShownImage::Host(held.pixels.get()?.clone()?), true)
            }
            output => (ShownImage::Host(output.ready_image()?.clone()), false),
        };

        let pixels = image.size();
        let base = result.output_base(port)?;
        let format = base.format;
        let levels = match format {
            OutputFormat::U8 => Some(u32::from(u8::MAX)),
            OutputFormat::Inherit | OutputFormat::U16 => Some(u32::from(u16::MAX)),
            OutputFormat::F16 | OutputFormat::F32 => None,
        };

        // Distinguish a same-size card from the full-precision image that replaces it
        const THUMBNAIL_BIT: u32 = u64::BITS - 1;
        const PORT_HASH_MULTIPLIER: u64 = 0x9e37;
        let dimensions = u64::from(pixels[0]).rotate_left(u16::BITS) ^ u64::from(pixels[1]);
        let key = result.key ^ dimensions ^ (port as u64).wrapping_mul(PORT_HASH_MULTIPLIER) ^ (u64::from(thumbnail) << THUMBNAIL_BIT);

        let graph = super::pinned_image::graph(app);
        let parent = graph.get(&app.session).ok()?.parent_size_px();
        let cooked_parent =
            if graph.graph == app.session.graph { app.session.cooked.parent_size } else { app.session.preview_cooked(graph.graph)?.parent_size };
        let changed = cooked_parent.is_some_and(|previous| previous != parent);
        let (size, refining_to) = if thumbnail {
            let extent = if changed && base.scales_with_parent { base.parent_extent.at(parent) } else { base.size };
            (extent, Some(parent))
        } else if source == PictureSource::Draft {
            (base.size, Some(parent))
        } else if source == PictureSource::Exact {
            (pixels, None)
        } else if source == PictureSource::Held {
            (pixels, Some(parent))
        } else if changed {
            let extent = if base.scales_with_parent { base.parent_extent.at(parent) } else { pixels };
            (extent, Some(parent))
        } else {
            (pixels, None)
        };

        Some(Shown { node, image, size, key, levels, bits: format.bits(), refining_to, draft: thumbnail || source == PictureSource::Draft })
    }

    /// Bits per channel a histogram of this image counts in by default
    pub(super) fn histogram_bits(&self) -> u32 {
        match self.levels {
            Some(levels) if levels <= u32::from(u8::MAX) => 8,
            Some(_) => 16,
            None => 32,
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod card;

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_engine::core::{Graph, Package, ParameterInheritance, Value};

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn suspended_card_stays_provisional_at_native_size_and_tracks_parent() {
        use super::card::Card;
        use materialcraft_engine::{
            core::SizeMode,
            image::{Image, Kind},
            nodes::atomic::MaterialImage,
        };

        let mut graph = Graph::new("Preview");
        graph.size = [6; 2];
        graph.format = OutputFormat::F32;
        let node = graph.add_node("uniform", [0.0; 2]);
        graph.node_mut(node).unwrap().base.size_mode = SizeMode::RelativeToParent;
        let mut package = Package::new("Preview");
        package.graphs.push(graph);
        let mut app = MaterialCraftApp::headless(materialcraft_engine::Session::new(package), crate::UiState::default());
        app.session.view2d.node = Some(node);
        app.session.cook();
        let image = Arc::new(MaterialImage::new([64; 2], Kind::Color, OutputFormat::F32, Arc::new(Card), || None));
        let result = app.session.cooked.nodes.get_mut(&node).unwrap();
        result.outputs = Arc::new(vec![NodeOutput::Device(image.clone())]);
        app.cooker.suspended = true;
        app.view2d.suspended_preview = Some(SuspendedPreview {
            source: Arc::downgrade(&image),
            pixels: Arc::new(std::sync::OnceLock::from(Some(Image::filled(64, 64, Kind::Color, [1.0; 4])))),
        });
        let card = Shown::current(&app).unwrap();
        assert_eq!(card.size, card.image.size());
        assert!(card.draft && card.refining_to.is_some());
        app.session.graph_mut().unwrap().size = [7, 8];
        let resized = Shown::current(&app).unwrap();
        assert_eq!(resized.size, app.session.graph().unwrap().parent_size_px());
        assert_eq!(resized.image.size(), card.image.size());
        app.session.graph_mut().unwrap().size = [6; 2];
        image.host().unwrap();
        let exact = Shown::current(&app).unwrap();
        assert_ne!(card.key, exact.key);
        assert!(!exact.draft && exact.refining_to.is_none());
    }

    #[test]
    fn a_resized_instance_previews_each_port_at_its_own_extent() {
        use materialcraft_engine::core::SizeMode;

        let mut child = Graph::new("Maps");
        for name in ["fixed", "relative"] {
            let source = child.add_node("uniform", [0.0; 2]);
            let base = &mut child.node_mut(source).unwrap().base;
            (base.size_mode, base.size) = if name == "fixed" { (SizeMode::Absolute, [4, 3]) } else { (SizeMode::RelativeToParent, [-1, 0]) };
            let output = child.add_node("output", [0.0; 2]);
            child.node_mut(output).unwrap().params.insert("identifier".into(), Value::Text(name.into()));
            child.connect(source, "output", output, "input").unwrap();
        }
        let mut graph = Graph::new("Parent");
        graph.size = [5, 3];
        let instance = graph.add_node("graph_instance", [0.0; 2]);
        graph.node_mut(instance).unwrap().params.insert("graph".into(), Value::Text(child.name.clone()));
        let mut package = Package::new("Maps");
        package.graphs.extend([graph, child]);
        let mut app = MaterialCraftApp::headless(materialcraft_engine::Session::new(package), crate::UiState::default());
        app.session.view2d.node = Some(instance);
        app.session.cook();
        app.run("graph.size", serde_json::json!({"width": 16, "height": 32})).unwrap();

        let oracle = app.session.cook_full(app.session.graph);
        for port in 0..2 {
            app.session.view2d.port = port;
            let shown = Shown::current(&app).unwrap();
            let exact = oracle.image(instance, port).unwrap();
            assert_eq!(shown.image.size(), [16, 8], "both source textures had the same extent");
            assert_eq!(shown.size, [exact.width(), exact.height()]);
            assert_eq!(shown.refining_to, Some([16, 32]));
        }
    }

    #[test]
    fn a_clipped_relative_axis_keeps_its_extent_while_the_other_axis_scales() {
        let mut graph = Graph::new("Wide");
        graph.size = [12, 1];
        let source = graph.add_node("uniform", [0.0; 2]);
        graph.node_mut(source).unwrap().base.size = [3, 0];
        let mut package = Package::new("Wide");
        package.graphs.push(graph);
        let mut app = MaterialCraftApp::headless(materialcraft_engine::Session::new(package), crate::UiState::default());
        app.session.view2d.node = Some(source);
        app.session.cook();

        app.run("graph.size", serde_json::json!({"width": 2048, "height": 4})).unwrap();
        let preview = Shown::current(&app).unwrap();
        let oracle = app.session.cook_full(app.session.graph);
        let exact = oracle.image(source, 0).unwrap();

        assert_eq!(preview.size, [exact.width(), exact.height()]);
        assert_eq!(preview.size[0], preview.image.size()[0]);
        assert!(preview.size[1] > preview.image.size()[1]);
    }

    #[test]
    fn a_shrinking_parent_releases_a_clipped_axis_even_through_a_smaller_descendant() {
        let mut graph = Graph::new("Wide");
        graph.size = [12, 1];
        let source = graph.add_node("uniform", [0.0; 2]);
        graph.node_mut(source).unwrap().base.size = [2, 0];
        let child = graph.add_node("blur", [0.0; 2]);
        graph.node_mut(child).unwrap().base.size = [-1, 0];
        graph.connect(source, "output", child, "input").unwrap();
        let mut package = Package::new("Wide");
        package.graphs.push(graph);
        let mut app = MaterialCraftApp::headless(materialcraft_engine::Session::new(package), crate::UiState::default());
        app.session.cook();

        app.run("graph.size", serde_json::json!({"width": 1024, "height": 4})).unwrap();
        let oracle = app.session.cook_full(app.session.graph);

        for id in [source, child] {
            app.session.view2d.node = Some(id);
            let preview = Shown::current(&app).unwrap();
            let exact = oracle.image(id, 0).unwrap();
            assert!(exact.width() < preview.image.size()[0]);
            assert_eq!(preview.size, [exact.width(), exact.height()]);
        }
    }

    #[test]
    fn size_line_and_histogram_follow_the_displayed_instance_port() {
        let mut child = Graph::new("Buffers");
        for (name, format) in [("mask", OutputFormat::U8), ("height", OutputFormat::F32)] {
            let source = child.add_node("uniform", [0.0; 2]);
            let output = child.add_node("output", [0.0; 2]);
            let node = child.node_mut(output).unwrap();
            node.params.insert("identifier".into(), Value::Text(name.into()));
            node.base.format = format;
            node.base.format_mode = ParameterInheritance::Absolute;
            child.connect(source, "output", output, "input").unwrap();
        }
        let mut parent = Graph::new("Viewer");
        let instance = parent.add_node("graph_instance", [0.0; 2]);
        parent.node_mut(instance).unwrap().params.insert("graph".into(), Value::Text(child.name.clone()));
        let mut package = Package::new("Precision");
        package.graphs.extend([parent, child]);
        let mut app = MaterialCraftApp::headless(materialcraft_engine::Session::new(package), crate::UiState::default());
        app.session.graph_mut().unwrap().size = [4; 2];
        app.session.cook();
        app.session.view2d.node = Some(instance);
        let ports = materialcraft_engine::eval::ports(&app.session.pkg, app.session.graph().unwrap(), app.session.graph().unwrap().node(instance).unwrap()).1;
        for (port, definition) in ports.iter().enumerate() {
            app.session.view2d.port = port;
            let shown = Shown::current(&app).unwrap();
            let expected = if definition.id == "mask" { OutputFormat::U8 } else { OutputFormat::F32 };
            assert_eq!(shown.bits, expected.bits());
            assert_eq!(shown.histogram_bits(), if expected == OutputFormat::U8 { 8 } else { 32 });
        }
        app.session.view2d.port = 0;
        let first = Shown::current(&app).unwrap();
        app.session.view2d.port = ports.len();
        let fallback = Shown::current(&app).unwrap();
        assert_eq!((fallback.bits, fallback.key), (first.bits, first.key));
    }
}

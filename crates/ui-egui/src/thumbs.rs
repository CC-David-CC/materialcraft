//! The app's thumbnail sources: node faces, library previews and template pictures, each over its own framework
//! `Thumbnails` store kept in the context.

use self::card_keys::CardKeys;
use crate::native_dialogs::GraphRef;
use materialcraft_engine::core::NodeId;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use craft_host::queue::Cancel;
use craft_ui::primitives::{LoadedPicture, Priority, Revision, TextureState, ThumbRender, ThumbRequest, ThumbSource, ThumbnailOptions, Thumbnails};
use craft_ui::shell::ThumbKey;
use egui::ColorImage;
use materialcraft_engine::NodeLibrary;
use materialcraft_engine::image::{Image, Kind};
use materialcraft_engine::nodes::{CookContext, catalog, resolve_params};

/// The persistence and clear epoch of the app's picture stores; the stores themselves live in the context, so the
/// app builds this without one.
#[derive(Default)]
pub struct Thumbs {
    #[cfg(not(target_arch = "wasm32"))]
    persistence: Option<preview_cache_settings::PreviewCacheMaintenance>,
    clear_epoch: u64,
    node_keys: RefCell<HashMap<GraphRef, CardKeys>>,
    next_node_key: Cell<u64>,
    last_package_generation: Cell<u64>,
    last_pending_face: std::cell::Cell<Option<u64>>,
}

#[path = "node_face.rs"]
mod node_face;
pub use node_face::NodeFace;

#[path = "node_thumbnail.rs"]
mod node_thumbnail;
pub use node_thumbnail::color_image;

#[path = "graph_icon.rs"]
mod graph_icon;
pub(crate) use graph_icon::GraphIcon;

/// The largest texture uploaded for a node card, shared across graph zoom and display scale.
use materialcraft_engine::eval::NODE_FACE_SIDE;
const NODE_THUMB_STORE: &str = "materialcraft-node-thumbs";
const CARD_THUMB_STORE: &str = "materialcraft-card-thumbs";
const TEMPLATE_STORE: &str = "materialcraft-template-thumbs";

#[cfg(not(target_arch = "wasm32"))]
#[path = "preview_cache_settings.rs"]
mod preview_cache_settings;
#[cfg(not(target_arch = "wasm32"))]
#[path = "preview_disk_cache.rs"]
mod preview_disk_cache;

mod node_thumb;
pub use node_thumb::NodeThumb;
mod card_keys;
mod card_thumb;
pub(crate) use card_thumb::CardThumb;
mod card_picture;
pub(crate) use card_picture::CardPicture;

/// The key of a library picture: a node's preview or a library graph's.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LibraryThumb {
    /// The preview of the node definition with this id.
    Node(String),
    /// A bundled HDR panorama, identified by its exact filename.
    Environment(String),
    /// The preview of a graph of a package in the library.
    Graph {
        /// The package.
        package: String,
        /// The graph.
        graph: String,
    },
}

/// Renders the library's pictures in the background.
pub struct LibrarySource {
    #[cfg(all(test, not(target_arch = "wasm32")))]
    render_count: Option<Arc<std::sync::atomic::AtomicUsize>>,
    library: Arc<NodeLibrary>,
    #[cfg(not(target_arch = "wasm32"))]
    persistence: Option<preview_cache_settings::PreviewCacheSettings>,
}

impl ThumbSource<LibraryThumb> for LibrarySource {
    fn revision(&self, key: &LibraryThumb, _request: &ThumbRequest) -> Revision {
        match key {
            // Native node previews come from the built-in catalog, which a library reload does not change
            LibraryThumb::Node(_) | LibraryThumb::Environment(_) => Revision::new(0),
            LibraryThumb::Graph { package, graph } => Revision::new(self.library.preview_revision(package, graph)),
        }
    }

    fn render(&self, key: &LibraryThumb, request: &ThumbRequest) -> ThumbRender {
        // The browser has no library files to cook graphs from
        #[cfg(target_arch = "wasm32")]
        if matches!(key, LibraryThumb::Graph { .. }) {
            return ThumbRender::Blank;
        }

        let (library, key, side) = (Arc::clone(&self.library), key.clone(), request.side);
        #[cfg(not(target_arch = "wasm32"))]
        let persistence = self.persistence.clone();
        #[cfg(all(test, not(target_arch = "wasm32")))]
        let count = self.render_count.clone();
        ThumbRender::Later(Box::new(move |cancel: &Cancel| {
            #[cfg(not(target_arch = "wasm32"))]
            let rgba = library_pixels(&library, &key, side, cancel, persistence, || {
                #[cfg(test)]
                if let Some(count) = count {
                    count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                library_render(&library, &key, side, cancel)
            });
            #[cfg(target_arch = "wasm32")]
            let rgba = library_render(&library, &key, side, cancel);
            let height = if matches!(key, LibraryThumb::Environment(_)) { (side / 2).max(1) } else { side };
            Ok(rgba.map_or(LoadedPicture::Blank, |rgba| LoadedPicture::Image(ColorImage::from_rgba_unmultiplied([side as usize, height as usize], &rgba))))
        }))
    }
}

/// Renders `key` at `side`, through the disk cache when persistence is on.
#[cfg(not(target_arch = "wasm32"))]
fn library_pixels(
    library: &Arc<NodeLibrary>,
    key: &LibraryThumb,
    side: u32,
    cancel: &Cancel,
    persistence: Option<preview_cache_settings::PreviewCacheSettings>,
    render: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    let disk = persistence.and_then(preview_disk_cache::PreviewDiskCache::configured);
    let fingerprint = disk.as_ref().filter(|disk| disk.enabled()).and_then(|_| match key {
        LibraryThumb::Node(id) => {
            use sha2::Digest;
            Some(sha2::Sha256::digest(format!("materialcraft-atomic-preview-v1:{id}")).into())
        }
        LibraryThumb::Graph { package, graph } => library.preview_fingerprint(package, graph, cancel.flag()),
        LibraryThumb::Environment(_) => None,
    });
    match (disk, fingerprint) {
        (Some(disk), Some(fingerprint)) => disk.get_or_render(fingerprint, side, cancel, render),
        _ => render(),
    }
}

/// Cooks `key`'s picture at `side`: display sRGB, straight alpha; `None` when cancelled or it makes no image.
fn library_render(library: &Arc<NodeLibrary>, key: &LibraryThumb, side: u32, cancel: &Cancel) -> Option<Vec<u8>> {
    if cancel.is_cancelled() {
        return None;
    }

    match key {
        LibraryThumb::Node(id) => render_native(id, side),
        LibraryThumb::Environment(file) => {
            let mut photo = materialcraft_render::ibl::panorama(file)?;
            let height = (side / 2).max(1);
            while photo.width / 2 >= side.max(1) {
                if cancel.is_cancelled() {
                    return None;
                }

                photo = photo.half();
            }

            if cancel.is_cancelled() {
                return None;
            }

            let mut pixels = Vec::with_capacity((side * height * 4) as usize);
            for y in 0..height {
                if cancel.flag().load(std::sync::atomic::Ordering::Relaxed) {
                    return None;
                }

                for x in 0..side {
                    let direction = materialcraft_render::ibl::dir_of((x as f32 + 0.5) / side as f32, (y as f32 + 0.5) / height as f32);
                    let rgb = photo
                        .sample(direction)
                        .to_array()
                        .map(|v| (materialcraft_engine::image::linear_to_srgb(v / (1.0 + v.max(0.0))).clamp(0.0, 1.0) * 255.0).round() as u8);
                    pixels.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
                }
            }
            Some(pixels)
        }
        LibraryThumb::Graph { package, graph } => NodeLibrary::preview_cancellable(library, package, graph, side, cancel.flag())
            .map(|image| crate::graph_pixels::rgba8(&image.resize(side, side, true), true)),
    }
}

#[path = "template_preview.rs"]
mod template_preview;

#[path = "template_source.rs"]
mod template_source;
pub use template_source::TemplateSource;

impl Thumbs {
    /// The store of node output pictures, kept in the context.
    pub fn nodes(&self, ctx: &egui::Context) -> Thumbnails<NodeThumb> {
        self.node_store(ctx, NODE_THUMB_STORE)
    }

    pub(crate) fn cards(&self, ctx: &egui::Context) -> Thumbnails<CardThumb> {
        self.node_store(ctx, CARD_THUMB_STORE)
    }

    fn node_store<K: Clone + Eq + std::hash::Hash + Send + Sync + 'static>(&self, ctx: &egui::Context, name: &'static str) -> Thumbnails<K> {
        let options = ThumbnailOptions::new().max_side(NODE_FACE_SIDE).lanes(usize::from(!cfg!(target_arch = "wasm32")));
        #[cfg(not(target_arch = "wasm32"))]
        let options = options.jobs(craft_host::default_jobs());
        Thumbnails::in_context(ctx, name, options)
    }

    pub(crate) fn card_graph(&self, app: &crate::MaterialCraftApp) -> GraphRef {
        let generation = app.session.package_generation();

        // Direct engine replacements bypass the command completion hook
        if self.last_package_generation.replace(generation) != generation {
            self.node_keys.borrow_mut().retain(|key, _| key.current_graph(&app.session).is_some());
        }

        GraphRef::for_cards(app)
    }

    pub(crate) fn card_key(&self, session: &materialcraft_engine::Session, graph: &GraphRef, id: NodeId) -> egui::Id {
        let mut keys = self.node_keys.borrow_mut();
        let nodes = match keys.get_mut(graph) {
            Some(nodes) => nodes,
            None => keys.entry(graph.clone()).or_default(),
        };

        nodes.key(session, id, || {
            let key = self.next_node_key.get();
            self.next_node_key.set(key.wrapping_add(1));
            egui::Id::unique((graph, key))
        })
    }

    // Undo can rewind the allocator even if the removed card never gets another paint
    pub(crate) fn retire_missing_cards(&mut self, session: &materialcraft_engine::Session, document: u64) {
        self.node_keys.get_mut().retain(|key, nodes| {
            if key.document() != document {
                return session.package(key.document()).is_ok();
            }

            let Some(graph) = key.current_graph(session) else { return false };
            nodes.retain_live(graph)
        });
    }

    pub(crate) fn node_face<'a, T>(&self, ctx: &egui::Context, store: &Thumbnails<CardThumb>, key: &CardThumb, face: CardPicture<'a, T>) -> TextureState
    where
        CardPicture<'a, T>: ThumbSource<CardThumb>,
    {
        let state = face.state(ctx, store, key);
        if matches!(state, TextureState::Loading { .. }) {
            self.last_pending_face.set(Some(ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT)));
        }
        state
    }

    /// Give a hidden graph one more frame to release abandoned thumbnail requests.
    pub(crate) fn finish_node_frame(&self, ctx: &egui::Context) {
        let Some(last) = self.last_pending_face.get() else { return };
        match ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT).saturating_sub(last) {
            0 => {}
            1 => ctx.request_repaint(),
            _ => {
                // Service the loader using a port index that no output can have
                let loader = craft_ui::primitives::TextureLoader::in_context(ctx, CARD_THUMB_STORE, Default::default());
                let _ = loader.ask(ctx, &CardThumb { node: egui::Id::NULL, port: usize::MAX }, Revision::new(0), Priority::VISIBLE);
                self.last_pending_face.set(None);
            }
        }
    }

    /// The store of the library's pictures, kept in the context: one render at a time, so the foreground cook keeps
    /// the other cores.
    pub fn library_thumbs(&self, ctx: &egui::Context) -> Thumbnails<LibraryThumb> {
        const MAX_LIBRARY_SIDE_PX: u32 = 80;

        self.library_store(ctx, "materialcraft-library-thumbs", MAX_LIBRARY_SIDE_PX)
    }

    /// Properties can show the same HDR as a Library tile at a different size in the same frame.
    pub(crate) fn environment_previews(&self, ctx: &egui::Context) -> Thumbnails<LibraryThumb> {
        const PANORAMA_WIDTH_PX: u32 = 1024;

        self.library_store(ctx, "materialcraft-environment-previews", PANORAMA_WIDTH_PX)
    }

    fn library_store(&self, ctx: &egui::Context, name: &'static str, max_side: u32) -> Thumbnails<LibraryThumb> {
        // Zero lanes runs one job per frame inline in the browser
        let lanes = if cfg!(target_arch = "wasm32") { 0 } else { 1 };
        let options = ThumbnailOptions::new().max_side(max_side).lanes(lanes);

        // Use native workers even when the headless host runs its jobs inline
        #[cfg(not(target_arch = "wasm32"))]
        let options = options.jobs(craft_host::default_jobs());
        Thumbnails::in_context(ctx, name, options)
    }

    /// The store of template pictures, kept in the context.
    pub fn templates(&self, ctx: &egui::Context) -> Thumbnails<ThumbKey> {
        let options = ThumbnailOptions::new().max_side(template_preview::PREVIEW_SIDE);
        #[cfg(not(target_arch = "wasm32"))]
        let options = options.lanes(1).jobs(craft_host::default_jobs());

        Thumbnails::in_context(ctx, TEMPLATE_STORE, options)
    }

    /// No cook jobs or disk I/O, so this store remains available while a
    /// foreground job has paused the live template queue.
    pub(crate) fn bundled_templates(&self, ctx: &egui::Context) -> Thumbnails<ThumbKey> {
        // The shared upload limit can otherwise defer pictures even after
        // synchronous decoding. Keep the normal byte budget for this store.
        let cards = materialcraft_engine::samples::STARTERS.len();
        let mut options = ThumbnailOptions::new().max_side(template_preview::PREVIEW_SIDE).lanes(0).renders_per_pass(cards);
        options.store.budget.uploads_per_pass = cards;
        Thumbnails::in_context(ctx, "materialcraft-bundled-templates", options)
    }

    /// Use the Library's image treatment for rendered and bundled template previews.
    pub(crate) fn paint_template(&self, cx: &craft_ui::primitives::ContentPainterCx, picture: egui::Rect, id: &str) -> bool {
        let ctx = cx.painter.ctx();
        let key = ThumbKey::Template(id.to_owned());
        let (store, request) = if template_preview::bundled(id).is_some() {
            (self.bundled_templates(ctx), ThumbRequest::exact(template_preview::PREVIEW_SIDE as f32, 1.0))
        } else {
            (self.templates(ctx), ThumbRequest::exact(picture.width(), ctx.pixels_per_point()))
        };
        let state = store.state(ctx, &TemplateSource, &key, &request, Priority::VISIBLE);
        if let Some(image) = state.shown() {
            crate::library::asset_picture(cx, picture, image, None);
            true
        } else {
            let tokens = cx.style_cx().tokens;
            let edge = egui::Stroke::new(tokens.stroke.thin, craft_ui::style::rgba_color(tokens.color.line.control_edge));
            cx.painter.circle_stroke(picture.center(), picture.width() * 0.4, edge);
            false
        }
    }

    #[cfg(test)]
    pub(crate) fn template_source(&self) -> template_preview::TemplatePreview {
        template_preview::TemplatePreview {
            #[cfg(not(target_arch = "wasm32"))]
            persistence: self.persistence.as_ref().map(|persistence| persistence.settings.clone()),
            ..Default::default()
        }
    }

    /// The source that renders pictures from the installed library.
    pub fn library_source(&self, library: &Arc<NodeLibrary>) -> LibrarySource {
        LibrarySource {
            #[cfg(all(test, not(target_arch = "wasm32")))]
            render_count: None,
            library: Arc::clone(library),
            #[cfg(not(target_arch = "wasm32"))]
            persistence: self.persistence.as_ref().map(|persistence| persistence.settings.clone()),
        }
    }

    /// Defers new thumbnail requests during foreground cooks and disk cache clears.
    /// Returns any cache maintenance error.
    pub fn frame(&mut self, ctx: &egui::Context, busy: bool) -> Option<String> {
        #[cfg(not(target_arch = "wasm32"))]
        let (error, clear_pending) = self.persistence.as_mut().map_or((None, false), |persistence| {
            let error = persistence.tick(ctx);
            (error, persistence.settings.get().clear_pending)
        });
        #[cfg(target_arch = "wasm32")]
        let (error, clear_pending) = (None, false);

        self.library_thumbs(ctx).hold(busy || clear_pending);
        self.environment_previews(ctx).hold(busy || clear_pending);
        self.templates(ctx).hold(busy || clear_pending);

        error
    }

    /// Opt in only for a native app window; offscreen harnesses never use the user's cache.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn enable_persistence(&mut self, prefs: materialcraft_engine::LibraryCachePrefs) {
        self.persistence = Some(preview_cache_settings::PreviewCacheMaintenance::new(prefs));
    }

    /// Applies the cache preferences; a new `clear_epoch` drops every library and template picture so they render again.
    pub fn configure_cache(&mut self, ctx: &egui::Context, _prefs: materialcraft_engine::LibraryCachePrefs, clear_epoch: u64) {
        let clear = clear_epoch != self.clear_epoch;
        self.clear_epoch = clear_epoch;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(persistence) = &self.persistence {
            persistence.settings.update(_prefs.into(), clear);
        }

        if clear {
            // Retire pending jobs as well as textures so old results cannot republish
            self.library_thumbs(ctx).retain(ctx, |_| false);
            self.environment_previews(ctx).retain(ctx, |_| false);
            self.templates(ctx).retain(ctx, |_| false);
            self.bundled_templates(ctx).retain(ctx, |_| false);
        }
    }

    /// Drops every node output picture.
    pub fn clear_nodes(&self, ctx: &egui::Context) {
        self.nodes(ctx).retain(ctx, |_| false);
        self.cards(ctx).retain(ctx, |_| false);
        self.node_keys.borrow_mut().clear();
    }
}

/// Wave height used by native node previews
fn sample_height(side: u32) -> Image {
    Image::generate_uv(side, side, Kind::Gray, |u, v| {
        [0.5 + 0.25 * (u * std::f32::consts::TAU).sin() + 0.25 * (v * std::f32::consts::TAU).cos(), 0.0, 0.0, 0.0]
    })
}

fn render_native(id: &str, side: u32) -> Option<Vec<u8>> {
    // Strong relief keeps normal inputs legible in small previews
    const NORMAL_INTENSITY: f32 = 4.0;

    let def = catalog().iter().find(|def| def.id == id && def.id != "graph_instance")?;
    let gray = (!def.inputs.is_empty()).then(|| sample_height(side));
    let mut color = None;
    let mut normal = None;
    let no_resource = |_: &str| None;
    let variables = BTreeMap::new();
    let inputs: Vec<Option<Image>> = def
        .inputs
        .iter()
        .enumerate()
        .map(|(index, port)| {
            // Masks and secondary inputs stay empty so the main effect shows
            if index > 0 && !matches!(def.id, "blend" | "height_blend" | "normal_blend" | "rgba_merge") {
                return None;
            }

            let gray = gray.as_ref()?;
            Some(if port.id.contains("normal") || def.category.contains("Normal") && port.kind == materialcraft_engine::nodes::PortKind::Color {
                normal.get_or_insert_with(|| materialcraft_engine::nodes::atomic::height_to_normal(gray, NORMAL_INTENSITY, false, true, false)).clone()
            } else if port.kind == materialcraft_engine::nodes::PortKind::Color {
                // A blue-to-sand palette distinguishes color inputs from the grayscale height
                color.get_or_insert_with(|| gray.map(Kind::Color, |pixel| [0.15 + 0.7 * pixel[0], 0.35 + 0.3 * pixel[0], 0.8 - 0.5 * pixel[0], 1.0])).clone()
            } else if index == 1 {
                gray.map(Kind::Gray, |v| [1.0 - v[0], 0.0, 0.0, 0.0])
            } else {
                gray.clone()
            })
        })
        .collect();

    let params = resolve_params(def, &BTreeMap::new());
    let ctx = CookContext {
        input_formats: &[],
        format: materialcraft_engine::core::OutputFormat::U16,
        w: side,
        h: side,
        seed: 3,
        tile: true,
        inputs: &inputs,
        params: &params,
        resource: &no_resource,
        vars: &variables,
    };

    let images = (def.cook)(&ctx).ok()?;
    Some(crate::graph_pixels::rgba8(&images.first()?.resize(side, side, true), true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retiring_a_deleted_card_skips_unchanged_graphs() {
        let mut app = crate::MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let keep = app.session.graph_mut().unwrap().add_node("uniform", [0.0; 2]);
        let remove = app.session.graph_mut().unwrap().add_node("uniform", [0.0; 2]);
        let active = app.thumbs.card_graph(&app);
        let original = app.thumbs.card_key(&app.session, &active, keep);
        app.thumbs.card_key(&app.session, &active, remove);

        for name in ["First", "Second"] {
            let mut graph = materialcraft_engine::core::Graph::new(name);
            for _ in 0..1024 {
                graph.add_node("uniform", [0.0; 2]);
            }

            let last = graph.nodes.last().unwrap().id;
            app.session.graph = app.session.pkg.graphs.len();
            app.session.pkg.graphs.push(graph);
            app.thumbs.card_key(&app.session, &app.thumbs.card_graph(&app), last);
        }

        app.session.graph = 0;
        app.session.selection = vec![remove];
        app.run("edit.delete", serde_json::json!({})).unwrap();

        let keys = app.thumbs.node_keys.borrow();
        assert_eq!(keys.len(), 3);
        assert_eq!(keys.values().map(|cards| cards.node_visits).sum::<usize>(), 1);
        drop(keys);
        assert_eq!(app.thumbs.card_key(&app.session, &active, keep), original);
    }

    #[test]
    fn replacing_a_package_retires_only_its_thumbnail_keys() {
        use serde_json::json;

        let mut app = crate::MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let original_document = app.session.document_id;
        let id = app.session.graph_mut().unwrap().add_node("uniform", [0.0; 2]);
        let original = app.thumbs.card_key(&app.session, &app.thumbs.card_graph(&app), id);
        app.run("file.new", json!({"newPackage":true, "template":"empty"})).unwrap();
        let other = app.session.graph_mut().unwrap().add_node("uniform", [0.0; 2]);
        let mut previous = app.thumbs.card_key(&app.session, &app.thumbs.card_graph(&app), other);

        for _ in 0..4 {
            let replacement = app.session.pkg.clone();
            materialcraft_engine::file_cmds::replace_package(&mut app.session, replacement, None);
            let current = app.thumbs.card_key(&app.session, &app.thumbs.card_graph(&app), other);

            assert_ne!(current, previous);
            previous = current;
        }

        let retained = app.thumbs.node_keys.borrow().len();
        app.run("package.activate", json!({"document":original_document})).unwrap();

        assert_eq!(app.thumbs.card_key(&app.session, &app.thumbs.card_graph(&app), id), original);
        assert_eq!(retained, 2);

        app.run("package.closeAll", json!({"discard":true})).unwrap();

        assert!(app.thumbs.node_keys.borrow().is_empty());
    }

    #[test]
    fn queued_replacements_keep_completed_faces_across_annotation_history() {
        let ctx = egui::Context::default();
        let mut app = crate::MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let store = Thumbnails::in_context(&ctx, CARD_THUMB_STORE, ThumbnailOptions::new().lanes(0));
        let id = app.session.graph_mut().unwrap().add_node("uniform", [0.0; 2]);
        let old = Image::filled(16, 16, Kind::Gray, [0.25; 4]);
        let replacement = Image::filled(512, 512, Kind::Gray, [0.75; 4]);
        let draw = |app: &crate::MaterialCraftApp, image: &Image, cook| {
            let graph = app.thumbs.card_graph(app);
            let key = CardThumb { node: app.thumbs.card_key(&app.session, &graph, id), port: 0 };
            let mut shown = None;
            let mut frame = ctx.run_ui(Default::default(), |ui| {
                let picture = CardPicture { image, cook };
                shown = app.thumbs.node_face(ui.ctx(), &store, &key, picture).shown().map(|texture| texture.id);
            });

            frame.textures_delta.clear();
            (key, shown)
        };
        let (key, initial) = draw(&app, &old, 1);
        assert!(initial.is_some());
        let plane = Arc::downgrade(replacement.shared_data());

        let (pending, shown) = draw(&app, &replacement, 2);
        drop(replacement);

        assert_eq!(key, pending);
        assert_eq!(shown, initial);
        assert!(plane.upgrade().is_some());
        app.run("graph.comment.add", serde_json::json!({"at":[16, 32]})).unwrap();

        for command in ["edit.undo", "edit.redo"] {
            app.run(command, serde_json::json!({})).unwrap();

            assert_eq!(app.thumbs.card_key(&app.session, &app.thumbs.card_graph(&app), id), key.node);
        }

        store.retain(&ctx, |_| false);

        assert!(plane.upgrade().is_none());
    }

    #[test]
    fn a_graph_that_stops_drawing_releases_queued_planes_without_another_card_request() {
        let ctx = egui::Context::default();
        let thumbs = Thumbs::default();

        // Leave the reduction queued to control when it is abandoned
        let store = Thumbnails::in_context(&ctx, CARD_THUMB_STORE, ThumbnailOptions::new().lanes(0));
        let images = [0.25, 0.5, 0.75].map(|gray| Image::filled(512, 512, Kind::Gray, [gray; 4]));
        let planes = images.each_ref().map(|image| Arc::downgrade(image.shared_data()));
        let keys = [1, 2, 3].map(|id| CardThumb { node: egui::Id::unique(("node", id)), port: 0 });
        let assert_no_thumbnail_updates = |mut frame: egui::FullOutput| {
            // These headless frames have no painter to take the font atlas update
            frame.textures_delta.set.remove(&egui::TextureId::default());
            let empty = frame.textures_delta.is_empty();
            frame.textures_delta.clear();

            assert!(empty, "the queued thumbnail produced a texture update");
        };

        assert_no_thumbnail_updates(ctx.run_ui(Default::default(), |ui| {
            for (key, image) in keys.iter().zip(&images) {
                let face = CardPicture { image, cook: 17 };

                assert!(matches!(thumbs.node_face(ui.ctx(), &store, key, face), TextureState::Loading { .. }));
            }

            thumbs.finish_node_frame(ui.ctx());
        }));
        drop(images);

        assert!(planes.iter().all(|plane| plane.upgrade().is_some()));

        for _ in 0..3 {
            assert_no_thumbnail_updates(ctx.run_ui(Default::default(), |ui| thumbs.finish_node_frame(ui.ctx())));
        }

        assert!(planes.iter().all(|plane| plane.upgrade().is_none()));
        assert!(keys.iter().all(|key| store.waited(&ctx, key).is_none()));
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn environment_jobs_release_the_library_on_drop_cancellation_and_completion() {
        let request = ThumbRequest::for_cell(80.0, 1.0);
        for &(id, _) in materialcraft_engine::geom::view::ENVIRONMENTS {
            let file = materialcraft_engine::geom::view::environment_asset(id).unwrap().1;
            let key = LibraryThumb::Environment(file.into());
            let source = LibrarySource { library: Arc::new(NodeLibrary::default()), render_count: None, persistence: None };
            let weak = Arc::downgrade(&source.library);
            let queued = || {
                let ThumbRender::Later(job) = source.render(&key, &request) else { panic!("expected a queued environment") };

                job
            };

            let (abandoned, cancelled, completed) = (queued(), queued(), queued());
            drop(source);
            drop(abandoned);
            let cancel = Cancel::new();
            cancel.cancel();

            assert!(matches!(cancelled(&cancel).unwrap(), LoadedPicture::Blank));
            let LoadedPicture::Image(picture) = completed(&Cancel::new()).unwrap() else { panic!("missing panorama") };

            assert_eq!(picture.size[0], picture.size[1] * 2);
            assert!(weak.upgrade().is_none());
        }
    }

    #[test]
    fn fresh_large_faces_use_the_queue_and_keep_fine_detail_at_the_normal_cap() {
        let key = NodeThumb { cook: 1, port: 0 };
        let request = ThumbRequest::for_cell(96.0, 1.0);
        for phase in [0, 10] {
            let image = Image::gray(2048, 2048, |x, _| f32::from(u8::from(x % 64 == phase)));
            let queued = || {
                let ThumbRender::Later(job) = (NodeFace { image: &image }).render(&key, &request) else {
                    panic!("the graph frame must only enqueue the full reduction");
                };

                job
            };
            let cancelled = Cancel::new();
            cancelled.cancel();
            assert!(matches!(queued()(&cancelled).unwrap(), LoadedPicture::Blank));
            let LoadedPicture::Image(picture) = queued()(&Cancel::new()).unwrap() else { panic!("missing face") };
            let mean = picture.pixels.iter().map(|p| f64::from(p.r())).sum::<f64>() / picture.pixels.len() as f64;

            assert!((mean - 255.0 / 64.0).abs() < 0.5, "stripe phase {phase} averaged {mean}");
        }

        let strip = Image::gray(4096, 2, |_, y| y as f32);
        let face = NodeFace { image: &strip };
        let ThumbRender::Later(job) = face.render(&key, &ThumbRequest::for_cell(4096.0, 1.0)) else { panic!("missing reduction") };
        let LoadedPicture::Image(picture) = job(&Cancel::new()).unwrap() else { panic!("missing strip") };

        assert_eq!(picture.size, [NODE_FACE_SIDE as usize, 2]);
        let (top, bottom) = picture.pixels.split_at(picture.size[0]);

        assert!(top.iter().all(|p| p.r() == 0) && bottom.iter().all(|p| p.r() == 255));
    }

    #[test]
    fn large_node_faces_keep_fine_alternating_detail_and_alpha() {
        let image = Image::generate(256, 128, Kind::Color, |x, y| {
            let value = ((x + y) % 2) as f32;
            [value, value, value, 0.5]
        });
        let average = Image::filled(8, 8, Kind::Color, [0.5; 4]);

        assert_eq!(color_image(&image, 8), color_image(&average, 8));
    }

    #[test]
    fn thumbnail_brightness_is_independent_of_thin_stripe_alignment() {
        let thumbnail = |phase| color_image(&Image::gray(512, 128, |x, _| f32::from(u8::from(x % 32 == phase))), 16);
        let aligned = thumbnail(0);
        assert!(aligned.pixels[0].r() > 0);
        assert_eq!(aligned, thumbnail(3));
    }

    #[test]
    fn node_faces_preserve_filtered_pixels_and_alpha_at_each_thumbnail_size() {
        for kind in [Kind::Gray, Kind::Color] {
            let image = Image::generate_uv(6, 4, kind, |u, v| [u * v, 1.0 - v, u, v]);
            for side in [2, 5, 9] {
                let resized = image.resize(side, side, true);
                let expected = ColorImage::from_rgba_unmultiplied([side as usize; 2], &crate::graph_pixels::rgba8(&resized, true));
                assert_eq!(color_image(&image, side), expected);
            }
        }
    }
}

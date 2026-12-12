//! The app's thumbnail sources: node faces, library previews and template pictures, each over its own framework
//! `Thumbnails` store kept in the context.

use std::collections::BTreeMap;
use std::sync::Arc;

use craft_host::queue::Cancel;
use craft_ui::primitives::{
    LoadFailure, LoadedPicture, Priority, Revision, TextureState, ThumbRender, ThumbRequest, ThumbSource, ThumbnailOptions, Thumbnails,
};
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
    last_pending_face: std::cell::Cell<Option<u64>>,
}

#[path = "node_thumbnail.rs"]
mod node_thumbnail;
pub use node_thumbnail::color_image;

/// The largest texture uploaded for a node card, shared across graph zoom and display scale.
const NODE_FACE_SIDE: u32 = 96;
const NODE_THUMB_STORE: &str = "materialcraft-node-thumbs";

#[cfg(not(target_arch = "wasm32"))]
#[path = "preview_cache_settings.rs"]
mod preview_cache_settings;
#[cfg(not(target_arch = "wasm32"))]
#[path = "preview_disk_cache.rs"]
mod preview_disk_cache;

/// The key of a node output's picture: the cook hash and the output port.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeThumb {
    /// The cook result's key.
    pub cook: u64,
    /// The output port.
    pub port: usize,
}

/// A cooked node output. Large reductions use the thumbnail store’s existing job queue.
pub struct NodeFace<'a> {
    /// The cooked output.
    pub image: &'a Image,
}

impl NodeFace<'_> {
    pub(crate) fn state(&self, ctx: &egui::Context, store: &Thumbnails<NodeThumb>, key: &NodeThumb) -> TextureState {
        store.state(ctx, self, key, &ThumbRequest::for_cell(NODE_FACE_SIDE as f32, 1.0), Priority::VISIBLE)
    }
}

impl ThumbSource<NodeThumb> for NodeFace<'_> {
    // The key is the cook hash of the pixels, so one key never changes picture
    fn revision(&self, _key: &NodeThumb, _request: &ThumbRequest) -> Revision {
        Revision::new(0)
    }

    fn render(&self, _key: &NodeThumb, request: &ThumbRequest) -> ThumbRender {
        let side = request.side.clamp(1, NODE_FACE_SIDE);
        if self.image.width().max(self.image.height()) <= side {
            return ThumbRender::Ready(node_thumbnail::native_size(self.image));
        }

        let image = self.image.clone();
        ThumbRender::Later(Box::new(move |cancel| {
            let picture = node_thumbnail::render(&image, side, &|| cancel.is_cancelled());
            Ok(picture.map_or(LoadedPicture::Blank, LoadedPicture::Image))
        }))
    }
}

/// The key of a library picture: a node's preview or a library graph's.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LibraryThumb {
    /// The preview of the node definition with this id.
    Node(String),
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
            LibraryThumb::Node(_) => Revision::new(0),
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
            Ok(rgba.map_or(LoadedPicture::Blank, |rgba| LoadedPicture::Image(ColorImage::from_rgba_unmultiplied([side as usize; 2], &rgba))))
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
        LibraryThumb::Graph { package, graph } => NodeLibrary::preview_cancellable(library, package, graph, side, cancel.flag())
            .map(|image| crate::graph_pixels::rgba8(&image.resize(side, side, true), true)),
    }
}

/// The one source of template pictures, for Home and the New graph dialog alike; the function template is blank.
pub struct TemplateSource;

impl ThumbSource<ThumbKey> for TemplateSource {
    // Templates are built into the app, so their pictures never change within a run
    fn revision(&self, _key: &ThumbKey, _request: &ThumbRequest) -> Revision {
        Revision::new(0)
    }

    fn render(&self, key: &ThumbKey, request: &ThumbRequest) -> ThumbRender {
        match key {
            ThumbKey::Template(id) if id != crate::template_card::FUNCTION_TEMPLATE => {
                let (id, side) = (id.clone(), request.side);
                ThumbRender::Later(Box::new(move |cancel: &Cancel| render_template(&id, side, cancel)))
            }
            _ => ThumbRender::Blank,
        }
    }
}

/// Cooks template `id` and renders it on the studio sphere at `side`.
fn render_template(id: &str, side: u32, cancel: &Cancel) -> Result<LoadedPicture, LoadFailure> {
    let light = materialcraft_render::Lighting::new("studio");
    let scene = materialcraft_render::Scene::builtin("sphere");
    let settings = materialcraft_render::Settings { distance: 2.7, supersample: 2, ..Default::default() };
    let mut session = materialcraft_engine::Session::new(materialcraft_engine::core::Package::new("t"));
    session.pkg.graphs.push(materialcraft_engine::samples::template(id, "t", 8).map_err(|_| LoadFailure::Missing)?);
    session.material_preview = materialcraft_engine::MaterialPreview::for_graph(&session.pkg, 0);
    session.cook();
    let maps = materialcraft_render::Maps::from_usages(session.material_maps());
    let rgba = materialcraft_render::render_cancellable(&scene, &maps, &light, &settings, side, side, cancel.flag()).ok_or(LoadFailure::Missing)?;
    Ok(LoadedPicture::Image(ColorImage::from_rgba_unmultiplied([side as usize; 2], &rgba)))
}

impl Thumbs {
    /// The store of node output pictures, kept in the context.
    pub fn nodes(&self, ctx: &egui::Context) -> Thumbnails<NodeThumb> {
        let options = ThumbnailOptions::new().max_side(NODE_FACE_SIDE).lanes(usize::from(!cfg!(target_arch = "wasm32")));
        #[cfg(not(target_arch = "wasm32"))]
        let options = options.jobs(craft_host::default_jobs());
        Thumbnails::in_context(ctx, NODE_THUMB_STORE, options)
    }

    pub(crate) fn node_face(&self, ctx: &egui::Context, store: &Thumbnails<NodeThumb>, key: &NodeThumb, image: &Image) -> TextureState {
        let state = NodeFace { image }.state(ctx, store, key);
        if matches!(state, TextureState::Loading { .. }) {
            self.last_pending_face.set(Some(ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT)));
        }
        state
    }

    /// The loader keeps requests from the preceding frame. Even a hidden graph needs one
    /// more frame to prune abandoned reductions and release their source images.
    pub(crate) fn finish_node_frame(&self, ctx: &egui::Context) {
        let Some(last) = self.last_pending_face.get() else { return };
        match ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT).saturating_sub(last) {
            0 => {}
            1 => ctx.request_repaint(),
            _ => {
                // Asking for an absent key services the pinned loader without submitting a render.
                // Real ports index an output Vec and can never have this index.
                let loader = craft_ui::primitives::TextureLoader::in_context(ctx, NODE_THUMB_STORE, Default::default());
                let _ = loader.ask(ctx, &NodeThumb { cook: 0, port: usize::MAX }, Revision::new(0), Priority::VISIBLE);
                self.last_pending_face.set(None);
            }
        }
    }

    /// The store of the library's pictures, kept in the context: one render at a time, so the foreground cook keeps
    /// the other cores.
    pub fn library_thumbs(&self, ctx: &egui::Context) -> Thumbnails<LibraryThumb> {
        // The browser has no threads; zero lanes runs one job a frame inline
        let lanes = if cfg!(target_arch = "wasm32") { 0 } else { 1 };
        let options = ThumbnailOptions::new().max_side(80).lanes(lanes);
        // A thread even under a headless app's inline host jobs, which would render every visible tile in one frame.
        #[cfg(not(target_arch = "wasm32"))]
        let options = options.jobs(craft_host::default_jobs());
        Thumbnails::in_context(ctx, "materialcraft-library-thumbs", options)
    }

    /// The store of template pictures, kept in the context.
    pub fn templates(&self, ctx: &egui::Context) -> Thumbnails<ThumbKey> {
        Thumbnails::in_context(ctx, "materialcraft-template-thumbs", ThumbnailOptions::new().max_side(96))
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

    /// Once per frame from `step`: library pictures hold while `busy` or while a cache clear is pending. Returns a
    /// cache error to report. Reads no input, so a second pass in the frame sets the same hold.
    pub fn frame(&mut self, ctx: &egui::Context, busy: bool) -> Option<String> {
        #[cfg(not(target_arch = "wasm32"))]
        let clear_pending = self.persistence.as_ref().is_some_and(|persistence| persistence.settings.get().clear_pending);
        #[cfg(target_arch = "wasm32")]
        let clear_pending = false;
        self.library_thumbs(ctx).hold(busy || clear_pending);

        #[cfg(target_arch = "wasm32")]
        return None;
        #[cfg(not(target_arch = "wasm32"))]
        self.persistence.as_mut().and_then(|persistence| persistence.tick(ctx))
    }

    /// Opt in only for a native app window; offscreen harnesses never use the user's cache.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn enable_persistence(&mut self, prefs: materialcraft_engine::LibraryCachePrefs) {
        self.persistence = Some(preview_cache_settings::PreviewCacheMaintenance::new(prefs));
    }

    /// Applies the cache preferences; a new `clear_epoch` drops every library picture so they render again.
    pub fn configure_cache(&mut self, ctx: &egui::Context, _prefs: materialcraft_engine::LibraryCachePrefs, clear_epoch: u64) {
        let clear = clear_epoch != self.clear_epoch;
        self.clear_epoch = clear_epoch;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(persistence) = &self.persistence {
            persistence.settings.update(_prefs.into(), clear);
        }

        if clear {
            self.library_thumbs(ctx).cache().clear(ctx);
        }
    }

    /// Drops every node output picture.
    pub fn clear_nodes(&self, ctx: &egui::Context) {
        self.nodes(ctx).cache().clear(ctx);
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
    #[cfg(not(target_arch = "wasm32"))]
    fn card_reuses_one_small_texture_across_display_scales_and_releases_the_source() {
        let ctx = egui::Context::default();
        let store = Thumbs::default().nodes(&ctx);
        let request = |image: &Image, cook| {
            let mut state = TextureState::Missing;
            let mut frame = ctx.run_ui(Default::default(), |ui| {
                state = NodeFace { image }.state(ui.ctx(), &store, &NodeThumb { cook, port: 0 });
            });
            let upload = state.shown().and_then(|texture| frame.textures_delta.set.get(&texture.id)?.last()).map(|delta| delta.image.size());
            frame.textures_delta.clear();
            (state, upload)
        };

        let image = Image::gray(512, 512, |x, _| (x % 2) as f32);
        let allocation = Arc::downgrade(image.shared_data());
        ctx.set_pixels_per_point(0.625);
        assert!(matches!(request(&image, 1), (TextureState::Loading { .. }, None)));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let texture = loop {
            if let (TextureState::Ready(texture), upload) = request(&image, 1) {
                assert_eq!(upload, Some([NODE_FACE_SIDE as usize; 2]));
                break texture;
            }
            assert!(std::time::Instant::now() < deadline, "queued thumbnail did not reach the card");
            std::thread::sleep(std::time::Duration::from_millis(1));
        };

        assert_eq!([texture.size.width, texture.size.height], [NODE_FACE_SIDE; 2]);
        ctx.set_pixels_per_point(2.0);
        assert_eq!(request(&image, 1), (TextureState::Ready(texture), None));
        drop(image);
        assert!(allocation.upgrade().is_none());

        let changed = Image::filled(2, 3, Kind::Gray, [0.75; 4]);
        let (TextureState::Ready(next), upload) = request(&changed, 2) else { panic!("missing small replacement") };
        assert_eq!(upload, Some([changed.width() as usize, changed.height() as usize]));
        assert_eq!([next.size.width, next.size.height], [changed.width(), changed.height()]);
    }

    #[test]
    fn a_graph_that_stops_drawing_releases_queued_planes_without_another_card_request() {
        let ctx = egui::Context::default();
        let thumbs = Thumbs::default();
        // Leave the reduction queued until a later frame so the test controls the exact teardown.
        let store = Thumbnails::in_context(&ctx, NODE_THUMB_STORE, ThumbnailOptions::new().lanes(0));
        let image = Image::filled(512, 512, Kind::Gray, [0.5; 4]);
        let weak = Arc::downgrade(image.shared_data());
        let key = NodeThumb { cook: 17, port: 0 };
        ctx.run_ui(Default::default(), |ui| {
            assert!(matches!(thumbs.node_face(ui.ctx(), &store, &key, &image), TextureState::Loading { .. }));
            thumbs.finish_node_frame(ui.ctx());
        })
        .textures_delta
        .clear();
        drop(image);
        assert!(weak.upgrade().is_some());
        for _ in 0..3 {
            ctx.run_ui(Default::default(), |ui| thumbs.finish_node_frame(ui.ctx())).textures_delta.clear();
        }
        assert!(weak.upgrade().is_none());
        assert!(store.waited(&ctx, &key).is_none());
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

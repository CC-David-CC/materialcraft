//! The session: the open package, the graph being edited, selection, views, snapshot undo and
//! the cook cache.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use craft_texture::Image;
use materialcraft_core::{Graph, NodeId, Package, ResourceBytes};
use materialcraft_eval::{Cache, Cooked, Options};
use serde::{Deserialize, Serialize};

use crate::snapshot::Snapshot;
use crate::{AnnotationSelection, Clip, DisplaySnapshot, EngineError, Result, View2d, View3d};

/// The 3D view's camera preferences. The app keeps them in its preferences (Edit ▸ Preferences)
/// and pushes them in with [`Session::set_camera_prefs`]; headless sessions use the defaults.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CameraPrefs {
    /// How far the orbit target may pan from the mesh center, in mesh radii.
    pub pan_limit: f32,
    /// Pan speed: 1 keeps the mesh under the pointer.
    pub pan_speed: f32,
}

impl Default for CameraPrefs {
    fn default() -> Self {
        CameraPrefs { pan_limit: 5.0, pan_speed: 1.0 }
    }
}

impl CameraPrefs {
    /// These preferences with any non-finite or negative value replaced by its default.
    pub fn sanitized(self) -> Self {
        let d = CameraPrefs::default();
        let or = |v: f32, default: f32| if v.is_finite() && v >= 0.0 { v } else { default };
        CameraPrefs { pan_limit: or(self.pan_limit, d.pan_limit), pan_speed: or(self.pan_speed, d.pan_speed) }
    }

    /// An orbit target held within the pan limit (non-finite parts become 0).
    pub fn clamp_target(&self, t: [f32; 3]) -> [f32; 3] {
        let limit = self.sanitized().pan_limit;
        t.map(|v| if v.is_finite() { v.clamp(-limit, limit) } else { 0.0 })
    }
}

/// The prefix of warning lines in [`Session::log`].
pub const WARNING_PREFIX: &str = "Warning: ";

/// The library's entries, beside what they were resolved against: the library and each `sbs://` source, by address.
pub(crate) type ResolvedEntries = (Vec<(String, usize)>, Arc<Vec<crate::node_library::LibraryEntry>>);

pub struct Session {
    pub environment: materialcraft_core::EvaluationEnvironment,
    pub document_id: u64,
    /// False after closing the last document; `pkg` then holds only cleared storage.
    pub(crate) document_open: bool,
    pub(crate) next_document_id: u64,
    pub(crate) documents: std::collections::BTreeMap<u64, crate::OpenDocument>,
    pub(crate) linked_sources: std::collections::BTreeMap<String, Arc<Package>>,
    /// Snapshots inserted by the library, excluding explicitly supplied dependencies
    pub(crate) library_sources: std::collections::BTreeMap<String, Arc<Package>>,
    pub pkg: Package,
    /// Where the package was opened from or last saved to.
    pub path: Option<String>,
    /// Original link base when import warnings require a new save destination.
    pub(crate) recovery_origin: Option<String>,
    /// Index of the graph being edited.
    pub graph: usize,
    pub selection: Vec<NodeId>,
    pub annotation_selection: Option<AnnotationSelection>,
    pub annotation_target: crate::AnnotationTarget,
    pub view2d: View2d,
    pub view3d: View3d,
    /// The 3D view a reset goes back to, when the user saved one as the default
    pub default_view3d: Option<View3d>,
    /// Opening a material graph shows its outputs in the 3D view (Preferences ▸ Graph)
    pub view_outputs_on_open: bool,
    pub material_preview: crate::MaterialPreview,
    pub(crate) material_bindings: Mutex<Option<crate::material_preview::MaterialBindings>>,
    pub(crate) cooked_graph: Option<usize>,
    pub(crate) material_cooked: std::collections::BTreeMap<usize, Cooked>,
    /// 3D view camera preferences (set with [`Session::set_camera_prefs`]).
    pub camera: CameraPrefs,
    pub history_prefs: crate::HistoryPrefs,
    /// The graph units snapping rounds to (`graph.grid.size`); an app preference, not part of a package
    pub grid_size: u32,
    pub library_cache_prefs: crate::LibraryCachePrefs,
    /// Requests handled by the UI without editing packages or their undo histories.
    pub library_cache_clear_epoch: u64,
    pub modified: bool,
    pub(crate) account_revision: u64,
    pub(crate) account_save_generation: u64,
    pub(crate) account_saved: Option<(u64, Package)>,
    pub log: Vec<String>,
    /// What the last opened SBS package held that MaterialCraft couldn't read; empty after a clean open.
    pub load_warnings: Vec<String>,
    pub clipboard: Option<Clip>,
    pub embedded_clipboard: Option<crate::EmbeddedClipboard>,
    pub explorer_clipboard: Option<crate::ExplorerClipboard>,
    /// The last cook of the open graph.
    pub cooked: Cooked,
    pub(crate) inspection_means: Mutex<crate::inspection_means::InspectionMeans>,
    /// Set when the graph changed and needs cooking.
    pub dirty: bool,
    /// Synchronous cooks invalidate older worker results
    pub cook_epoch: u64,
    /// Cooked node outputs, shared with background cooks.
    pub cache: Arc<Mutex<Cache>>,
    pub blur_executor: Option<Arc<dyn materialcraft_nodes::atomic::BlurExecutor>>,
    pub cook_resources: crate::CookResources,
    pub(crate) blur_factory: Option<crate::cook_resources::BlurFactory>,
    /// A mesh loaded for the 3D view (`scene: "custom"`): its file name and geometry.
    pub custom_mesh: Option<(String, Arc<materialcraft_geom::Mesh>)>,
    /// Changes on each successful mesh load, including loads under the same name
    pub custom_mesh_generation: u64,
    pub(crate) display_snapshot: Option<DisplaySnapshot>,
    pub(crate) display_output: Option<DisplaySnapshot>,
    /// The node library loaded from the SBS library folder
    pub library: Arc<crate::node_library::NodeLibrary>,
    pub(crate) history: crate::document_history::DocumentHistory,
    group: Option<(Snapshot, bool)>,
    decoded: Arc<Mutex<crate::decoded_images::DecodedImages>>,
    // The live document decides which resources may remain cached after workers finish
    owns_decoded_resources: bool,
    /// Counts document changes and undo/redo restores; not saved.
    revision: u64,
    /// Counts installs of the library or of linked sources.
    library_generation: u64,
    /// The library's entries, beside what they were resolved against: the library and each `sbs://` source, by address.
    pub(crate) library_entries: Mutex<Option<ResolvedEntries>>,
}

impl Session {
    /// A number that changes whenever the node library's entries change, so a reader rebuilds only then.
    pub fn library_generation(&self) -> u64 {
        self.library_generation
    }

    /// A number that changes whenever the document changes or an undo or redo restores it, so a reader (autosave)
    /// sees a change a later edit back to the same content would hide.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Another document became active. Its content can have changed while it was inactive (an edit, undo or a linked
    /// source naming it) without advancing [`Self::revision`], so the switch advances it.
    pub(crate) fn document_switched(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// The package as last saved or opened: the open one while unmodified, else the newest unmodified state the undo
    /// history recorded; `None` once the history's limit dropped it.
    pub fn saved_package(&self) -> Option<&Package> {
        if self.modified { self.history.unmodified() } else { Some(&self.pkg) }
    }

    /// Records that the library or the linked sources the entries resolve against were replaced.
    pub(crate) fn library_installed(&mut self) {
        self.library_generation = self.library_generation.wrapping_add(1);
    }

    /// Open a package with the process's installed node library.
    pub fn new(pkg: Package) -> Session {
        Self::with_library(pkg, crate::node_library::NodeLibrary::shared())
    }

    /// Open a package with an explicit library, preserving dependencies supplied by the caller.
    pub fn with_library(mut pkg: Package, library: Arc<crate::NodeLibrary>) -> Session {
        let mut library_sources = std::collections::BTreeMap::new();
        for (path, package) in &library.packages {
            if let std::collections::btree_map::Entry::Vacant(entry) = pkg.dependencies.entry(path.clone()) {
                entry.insert(package.clone());
                library_sources.insert(path.clone(), package.clone());
            }
        }

        let mut session = Session {
            environment: Default::default(),
            document_id: 0,
            document_open: true,
            next_document_id: 1,
            documents: std::collections::BTreeMap::new(),
            linked_sources: pkg.dependencies.clone(),
            library_sources,
            material_preview: crate::MaterialPreview::for_graph(&pkg, 0),
            material_bindings: Mutex::default(),
            cooked_graph: None,
            material_cooked: std::collections::BTreeMap::new(),
            pkg,
            path: None,
            recovery_origin: None,
            graph: 0,
            selection: Vec::new(),
            annotation_selection: None,
            annotation_target: Default::default(),
            view2d: View2d::default(),
            view3d: View3d::default(),
            default_view3d: None,
            view_outputs_on_open: true,
            camera: CameraPrefs::default(),
            history_prefs: crate::HistoryPrefs::default(),
            grid_size: crate::graph_grid::GRID_SPACING,
            library_cache_prefs: crate::LibraryCachePrefs::default(),
            library_cache_clear_epoch: 0,
            modified: false,
            account_revision: 0,
            account_save_generation: 0,
            account_saved: None,
            log: Vec::new(),
            load_warnings: Vec::new(),
            clipboard: None,
            embedded_clipboard: None,
            explorer_clipboard: None,
            cooked: Cooked::default(),
            inspection_means: Mutex::default(),
            dirty: true,
            cook_epoch: 0,
            blur_executor: None,
            blur_factory: None,
            cook_resources: crate::CookResources::default(),
            cache: Arc::new(Mutex::new(Cache::default())),
            custom_mesh: None,
            custom_mesh_generation: 0,
            display_snapshot: None,
            display_output: None,
            library: Default::default(),
            history: Default::default(),
            group: None,
            decoded: Arc::new(Mutex::new(crate::decoded_images::DecodedImages::default())),
            owns_decoded_resources: true,
            revision: 0,
            library_generation: 0,
            library_entries: Mutex::new(None),
        };

        session.refresh_links();
        for warning in &library.warnings {
            session.warn(warning.clone());
        }

        if !library.packages.contains_key(crate::function_library::STANDARD_PACKAGE) {
            session.warn(format!("Missing function library: {} did not load", crate::function_library::STANDARD_PACKAGE));
        }

        session.library = library;
        session.library_installed();
        session
    }

    /// Hand one immutable displayed snapshot to the next command
    pub fn begin_display_handoff(&mut self, snapshot: DisplaySnapshot) {
        self.display_snapshot = Some(snapshot);
        self.display_output = None;
    }

    /// Release an unused input and return a clipboard result after the command finishes
    pub fn finish_display_handoff(&mut self) -> Option<DisplaySnapshot> {
        self.display_snapshot = None;
        self.display_output.take()
    }

    /// The graph being edited.
    pub fn graph(&self) -> Result<&Graph> {
        self.pkg.graph(self.graph).map_err(EngineError::from)
    }

    pub fn graph_mut(&mut self) -> Result<&mut Graph> {
        self.pkg.graph_mut(self.graph).map_err(EngineError::from)
    }

    fn snapshot(&self, label: &str) -> Snapshot {
        Snapshot {
            pkg: self.pkg.clone(),
            graph: self.graph,
            selection: self.selection.clone(),
            annotation_selection: self.annotation_selection,
            annotation_target: self.annotation_target.clone(),
            material_preview: self.material_preview.clone(),
            label: label.into(),
            modified: self.modified,
            dirty: self.dirty,
            cook_epoch: self.cook_epoch,
        }
    }

    /// Run `f` as one undoable step. On error the session is restored.
    pub fn edit<T>(&mut self, label: &str, f: impl FnOnce(&mut Session) -> Result<T>) -> Result<T> {
        self.finish_edit();
        self.edit_inner(label, None, f)
    }

    /// Like [`Session::edit`], but consecutive edits with the same `key` (dragging one slider)
    /// make a single undo step.
    pub fn edit_merged<T>(&mut self, key: &str, label: &str, f: impl FnOnce(&mut Session) -> Result<T>) -> Result<T> {
        self.edit_inner(label, Some(key), f)
    }

    /// End the current gesture without adding an undo step
    pub fn finish_edit(&mut self) {
        self.history.finish_edit();
        for document in self.documents.values_mut() {
            document.history.finish_edit();
        }
    }

    pub fn begin_group(&mut self, label: &str) {
        if self.group.is_none() {
            self.finish_edit();
            self.group = Some((self.snapshot(label), false));
        }
    }

    pub fn end_group(&mut self) {
        if let Some((snap, edited)) = self.group.take()
            && edited
        {
            self.reset_changed_sampling(&snap.pkg);
            self.history.record(snap, None, self.history_prefs.undo_limit as usize);
            self.refresh_links();
        }
    }

    pub fn group<T>(&mut self, label: &str, f: impl FnOnce(&mut Session) -> Result<T>) -> Result<T> {
        if self.group.is_some() {
            let snap = self.snapshot(label);
            let edited = self.group.as_ref().is_some_and(|(_, edited)| *edited);
            let result = f(self);
            if result.is_err() {
                self.restore(snap);
                if let Some((_, flag)) = self.group.as_mut() {
                    *flag = edited;
                }
            }
            return result;
        }

        self.begin_group(label);
        let r = f(self);
        match r {
            Ok(_) => self.end_group(),
            Err(_) => {
                if let Some((snap, _)) = self.group.take() {
                    self.restore(snap);
                }
            }
        }

        r
    }

    fn edit_inner<T>(&mut self, label: &str, key: Option<&str>, f: impl FnOnce(&mut Session) -> Result<T>) -> Result<T> {
        if !self.has_package() {
            return Err(crate::commands::bad("edit", "no package is open"));
        }

        let snapshot = self.snapshot(label);
        match f(self) {
            Ok(value) => {
                if let Some((_, edited)) = self.group.as_mut() {
                    *edited = true;
                } else {
                    self.reset_changed_sampling(&snapshot.pkg);
                    self.history.record(snapshot, key, self.history_prefs.undo_limit as usize);
                }
                self.changed();
                Ok(value)
            }
            Err(error) => {
                self.restore(snapshot);
                Err(error)
            }
        }
    }

    fn restore(&mut self, s: Snapshot) {
        self.pkg = s.pkg;
        self.graph = s.graph.min(self.pkg.graphs.len().saturating_sub(1));
        self.selection = s.selection;
        self.annotation_selection = s.annotation_selection;
        self.annotation_target = s.annotation_target;
        self.material_preview = s.material_preview;
        self.modified = s.modified;
        self.revision = self.revision.wrapping_add(1);
        self.dirty = s.dirty || self.cook_epoch != s.cook_epoch;
        if self.cook_epoch != s.cook_epoch {
            self.clear_preview_results();
        } else {
            self.select_cooked_graph();
        }
    }

    /// Mark the document modified and in need of a cook.
    pub fn changed(&mut self) {
        self.modified = true;
        self.revision = self.revision.wrapping_add(1);
        self.account_revision = self.account_revision.wrapping_add(1);
        self.dirty = true;

        // Publish a grouped edit only after it succeeds, so rollback cannot dirty other packages
        if self.group.is_none() {
            self.refresh_links();
        }
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Labels of the undo stack, oldest first.
    pub fn history(&self) -> Vec<String> {
        self.history.labels()
    }

    pub fn undo(&mut self) -> Option<String> {
        self.end_group();
        if !self.can_undo() {
            return None;
        }

        let s = self.history.undo(self.snapshot(""), self.history_prefs.undo_limit as usize)?;
        let label = s.label.clone();
        self.reset_changed_sampling(&s.pkg);
        self.restore(s);
        self.finish_edit();
        self.dirty = true;
        self.refresh_links();
        self.account_history_changed();
        Some(label)
    }

    /// Rolls back a gesture's merged edits (`edit_merged` since the last `finish_edit`) on every open document, to
    /// the state before the gesture, modified flag included, leaving no undo or redo step. False when no gesture edit
    /// is open, so the caller can fall back to setting the value back.
    pub fn cancel_edit(&mut self) -> bool {
        if self.group.is_some() {
            return false;
        }
        let mut cancelled = false;
        if let Some(snapshot) = self.history.cancel() {
            self.reset_changed_sampling(&snapshot.pkg);
            self.restore(snapshot);
            self.dirty = true;
            cancelled = true;
        }
        for document in self.documents.values_mut() {
            cancelled |= document.cancel_edit();
        }
        if cancelled {
            self.refresh_links();
        }
        cancelled
    }

    pub fn redo(&mut self) -> Option<String> {
        self.end_group();
        if !self.can_redo() {
            return None;
        }

        let s = self.history.redo(self.snapshot(""), self.history_prefs.undo_limit as usize)?;
        let label = s.label.clone();
        self.reset_changed_sampling(&s.pkg);
        self.restore(s);
        self.finish_edit();
        self.dirty = true;
        self.refresh_links();
        self.account_history_changed();
        Some(label)
    }

    /// Advance the hosted revision independently of the cook cache and the undo stack.
    pub fn account_revision(&self) -> u64 {
        self.account_revision
    }

    pub fn account_package_capturable(&self) -> bool {
        self.has_package() && self.group.is_none()
    }

    fn account_history_changed(&mut self) {
        self.account_revision = self.account_revision.wrapping_add(1);
        if let Some((document, saved)) = &self.account_saved
            && *document == self.document_id
        {
            // Link refresh can populate snapshots for open packages that the archive never writes.
            // Compare the actual archive members, including resources and reachable dependencies.
            let archive = |package| materialcraft_formats::project::ProjectFiles::build(package, "Account.mcraft", true);
            self.modified = match (archive(&self.pkg), archive(saved)) {
                (Ok(current), Ok(saved)) => current.files != saved.files,
                _ => true,
            };
        }
    }

    /// Forget undo history (after opening a package).
    pub fn reset_history(&mut self) {
        self.history.clear();
        self.group = None;
    }

    /// A decoder for the package's bitmap resources (memoized, shareable with worker threads).
    pub fn resource_decoder(&self) -> impl Fn(&str) -> Option<Image> + Sync + Send + 'static {
        let mut resources: Vec<(String, ResourceBytes)> = self.pkg.resources.iter().map(|r| (r.name.clone(), r.bytes.clone())).collect();
        resources.extend(
            self.pkg
                .dependencies
                .iter()
                .flat_map(|(file, package)| package.resources.iter().map(move |resource| (format!("{file}\0{}", resource.name), resource.bytes.clone()))),
        );
        let decoded = self.decoded.clone();
        self.retain_decoded_resources(resources.iter().map(|(_, bytes)| bytes.content_hash()));
        move |requested: &str| {
            let (name, space) = materialcraft_nodes::BitmapColorSpace::split_resource_key(requested);
            let (_, bytes) = resources.iter().find(|(name_candidate, _)| name_candidate == name)?;
            let key = (bytes.content_hash(), space);
            crate::decoded_images::DecodedImages::decode(&decoded, key, || materialcraft_formats::decode_with_color_space(bytes.as_slice(), space).ok())
        }
    }

    fn retain_decoded_resources(&self, hashes: impl Iterator<Item = u64>) {
        if self.owns_decoded_resources {
            let hashes = hashes.collect();
            self.decoded.lock().unwrap_or_else(PoisonError::into_inner).retain_resources(hashes);
        }
    }

    /// Capture the document at submission. Construct its export session on the worker.
    pub fn export_snapshot(&self) -> impl FnOnce() -> Self + Send + 'static {
        let packages = std::iter::once(&self.pkg).chain(self.pkg.dependencies.values().map(AsRef::as_ref));
        self.retain_decoded_resources(packages.flat_map(|p| p.resources.iter().map(|r| r.bytes.content_hash())));
        let package = self.pkg.clone();
        let library = self.library.clone();
        let graph = self.graph;
        let environment = self.environment;
        let resources = self.cook_resources;
        let cache = self.cache.clone();
        let decoded = self.decoded.clone();
        let executor = self.blur_executor.clone();
        move || {
            let mut session = Self::with_library(package, library);
            session.graph = graph;
            session.environment = environment;
            session.cook_resources = resources;
            session.cache = cache;
            session.decoded = decoded;
            session.owns_decoded_resources = false;
            session.blur_executor = executor;
            session
        }
    }

    /// Forget every decoded resource image (the package was replaced).
    pub(crate) fn clear_decoded(&self) {
        if self.owns_decoded_resources {
            self.decoded.lock().unwrap_or_else(PoisonError::into_inner).clear();
        }
    }

    /// Background thumbnails need much less retention than the editable document.
    pub(crate) fn limit_preview_caches(&mut self) {
        self.cache = Arc::new(Mutex::new(Cache::new(32 << 20)));
        self.decoded = Arc::new(Mutex::new(crate::decoded_images::DecodedImages::new(16 << 20)));
    }

    // An extent or seed edit releases acquired input textures even if another edit restores
    // the original value before the next preview. A grouped edit publishes only once.
    fn reset_changed_sampling(&mut self, other: &Package) {
        let context = |package: &Package, index: usize| package.graphs.get(index).map(|g| (g.size, g.seed, g.seed_mode));
        let reset = |index, cooked: &mut Cooked| {
            if cooked.preview_sampling.is_some() && context(&self.pkg, index) != context(other, index) {
                cooked.preview_sampling = None;
            }
        };
        if let Some(index) = self.cooked_graph {
            reset(index, &mut self.cooked);
        }
        for (&index, cooked) in &mut self.material_cooked {
            reset(index, cooked);
        }
    }

    /// Take the sampling history from published graph previews before starting another cook.
    pub fn preview_sampling(&self) -> BTreeMap<usize, Arc<materialcraft_eval::PreviewSampling>> {
        self.cooked_graph
            .into_iter()
            .map(|graph| (graph, &self.cooked))
            .chain(self.material_cooked.iter().map(|(&graph, cooked)| (graph, cooked)))
            .filter_map(|(graph, cooked)| cooked.preview_sampling.clone().map(|sampling| (graph, sampling)))
            .collect()
    }

    pub(crate) fn evaluation_options<'a>(&'a self, decoder: &'a materialcraft_eval::ResourceDecoder<'a>) -> Options<'a> {
        let mut options = Options::new(decoder);
        options.blur_executor = self.blur_executor.as_deref();
        options.environment = self.environment;
        options
    }

    /// Cook the open graph at its authored size, on this thread.
    pub fn cook(&mut self) -> &Cooked {
        let dec = self.resource_decoder();
        let mut opts = self.evaluation_options(&dec);
        let observer = materialcraft_eval::CookObserver { focus: None, previous_ms: self.cooked.node_times(), finished: &|_, _| {} };
        if self.cooked_graph == Some(self.graph) && !observer.previous_ms.is_empty() {
            opts.observer = Some(&observer);
        }
        let cooked = crate::PreviewCook::with_previous(&self.pkg, self.graph, &self.material_preview.graphs(), &opts, &self.cache, &self.preview_sampling());
        self.accept_preview(cooked);
        self.dirty = false;
        self.cook_epoch = self.cook_epoch.wrapping_add(1);
        &self.cooked
    }

    /// Publish a completed editor and material cook together
    pub fn accept_preview(&mut self, result: crate::PreviewCook) {
        if result.graph != self.graph || result.cancelled() {
            return;
        }

        self.cooked_graph = Some(result.graph);
        self.cooked = result.cooked;
        self.material_cooked = result.materials;
    }

    /// Cook graph `gi` at full size, without touching the preview results.
    pub fn cook_full(&self, gi: usize) -> Cooked {
        let dec = self.resource_decoder();
        let opts = self.evaluation_options(&dec);
        materialcraft_eval::cook(&self.pkg, gi, &opts, &self.cache)
    }

    /// Cook if the graph changed since the last cook.
    pub fn cook_if_dirty(&mut self) {
        if self.dirty {
            self.cook();
        }
    }

    /// The image at the pinned port, last selection or first graph output.
    pub fn view2d_image(&self) -> Option<(NodeId, &Image)> {
        self.view2d_output().map(|(node, _, image)| (node, image))
    }

    /// The selected 2D source, even while its new pixels are still being computed.
    pub fn view2d_target(&self) -> Option<(NodeId, usize)> {
        let g = self.graph().ok()?;
        let id = self
            .view2d
            .node
            .filter(|id| g.node(*id).is_ok())
            .or_else(|| self.selection.last().copied())
            .or_else(|| g.nodes.iter().find(|n| n.def == "output").map(|n| n.id))?;
        let port = if Some(id) == self.view2d.node { self.view2d.port } else { 0 };
        Some((id, port))
    }

    /// Includes the port that supplied the pixels, including a fallback to port zero.
    pub fn view2d_output(&self) -> Option<(NodeId, usize, &Image)> {
        let (id, port) = self.view2d_target()?;
        self.cooked.image(id, port).map(|image| (id, port, image)).or_else(|| self.cooked.image(id, 0).map(|image| (id, 0, image)))
    }

    /// Use new 3D camera preferences, pulling the orbit target back within a lowered pan limit.
    pub fn set_camera_prefs(&mut self, prefs: CameraPrefs) {
        self.camera = prefs.sanitized();
        self.view3d.target = self.camera.clamp_target(self.view3d.target);
        if let Some(default_view) = &mut self.default_view3d {
            default_view.target = self.camera.clamp_target(default_view.target);
        }
    }

    /// Show a mesh file in the 3D view (OBJ, glTF, GLB).
    pub fn load_mesh_bytes(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        let mesh = materialcraft_formats::mesh::load_mesh(name, bytes)?;
        self.custom_mesh = Some((name.to_string(), Arc::new(mesh)));
        self.custom_mesh_generation = self.custom_mesh_generation.wrapping_add(1);
        self.view3d.scene = "custom".into();
        Ok(())
    }

    /// Nodes of the open graph whose last cook failed, with the error, and how many placeholders for missing SBS nodes failed besides.
    pub fn cook_failures(&self) -> (Vec<(NodeId, &str)>, usize) {
        let mut failed = Vec::new();
        let mut placeholders = 0;
        for node in self.graph().map(|g| g.nodes.as_slice()).unwrap_or_default() {
            let Some(error) = self.cooked.nodes.get(&node.id).and_then(|r| r.error.as_deref()) else { continue };
            if node.def == materialcraft_core::MISSING_NODE {
                placeholders += 1;
            } else {
                failed.push((node.id, error));
            }
        }
        (failed, placeholders)
    }

    /// Log a warning, shown highlighted in the Console.
    pub fn warn(&mut self, msg: impl Into<String>) {
        self.log(format!("{WARNING_PREFIX}{}", msg.into()));
    }

    pub fn log(&mut self, msg: impl Into<String>) {
        self.log.push(msg.into());
        if self.log.len() > 500 {
            self.log.remove(0);
        }
    }
}

#[cfg(test)]
#[path = "session.test.rs"]
mod tests;

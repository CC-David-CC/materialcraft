#[cfg(not(target_arch = "wasm32"))]
use crate::user_dir;
use crate::{ControlRequest, Toast, UiState, now_ms};
use crate::{control, cook, docking, fonts, function, graph, i18n, menus, pattern, state, theme, thumbs, toolbar, view2d, view3d, web_files, windows};
use materialcraft_engine::Session;
use serde_json::Value;
use std::collections::VecDeque;

#[derive(Debug, PartialEq, Eq)]
pub enum AccountPackageRequest {
    New,
    Open,
    Save,
    SaveAs,
    Close,
}

type AccountPackageHost = Box<dyn Fn(AccountPackageRequest) -> Result<(), String>>;

pub struct MaterialCraftApp {
    pub session: Session,
    pub ui: UiState,
    pub control: Option<std::sync::mpsc::Receiver<ControlRequest>>,
    pub toasts: Vec<Toast>,
    /// Background cooking of the open graph
    pub cooker: cook::Cooker,
    /// Node output thumbnails and library previews
    pub thumbs: thumbs::Thumbs,
    pub(crate) template_previews: windows::TemplatePreviews,
    /// The graph editor's gesture state
    pub graph: graph::GraphView,
    pub view3d: view3d::View3dState,
    pub view2d: view2d::View2dState,
    /// Embedded graph editors in the main graph panel
    pub pattern_editor: Option<pattern::PatternEditor>,
    pub function_editor: Option<function::FunctionEditor>,
    pub(crate) inspected_graph: Option<materialcraft_engine::GraphTarget>,
    pub(crate) inspected_folder: Option<(u64, String)>,
    pub(crate) folder_property_draft: Option<crate::properties::FolderPropertyDraft>,
    pub(crate) expose_parameter_dialog: Option<crate::properties::ExposeParameterDialog>,
    pub(crate) graph_property_draft: Option<crate::properties::GraphPropertyDraft>,
    pub(crate) graph_parents: Vec<graph::graph_parent::GraphParent>,
    /// Synthetic input from the control channel, fed to egui on the next frames
    pub input_queue: VecDeque<control::Scripted>,
    /// Replies waiting for the next window capture (`ui.screenshot`)
    pub pending_screenshots: Vec<std::sync::mpsc::Sender<Value>>,
    pub fps: f32,
    /// Smoothed CPU time spent building the UI per frame (ms)
    pub ui_ms: f32,
    /// The last status message (bottom left)
    pub status: String,
    pub(crate) pending_load: Option<(String, Vec<u8>)>,
    pub(crate) quit_confirmed: bool,
    last_time: f64,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    next_autosave: f64,
    #[cfg(not(target_arch = "wasm32"))]
    autosave_workspace: u64,
    #[cfg(not(target_arch = "wasm32"))]
    autosave_worker: Option<std::thread::JoinHandle<()>>,
    styled: Option<(theme::Brightness, theme::Accent)>,
    /// Release checks and the update prompt (desktop only)
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) updates_rt: crate::updates_ui::Runtime,
    /// Native file dialogs (desktop only)
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) dialogs: crate::native_dialogs::Dialogs,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) material_export_job: Option<std::sync::mpsc::Receiver<Result<Value, String>>>,
    /// The held action waiting for the Save dialog the unsaved-changes prompt opened
    pub(crate) awaiting_save: Option<crate::unsaved::Guarded>,
    /// Keyboard shortcuts and their dispatch
    pub(crate) keymap: craft_keymap::Keymap,
    pub(crate) dispatcher: crate::shortcut_dispatch::Dispatcher,
    /// The dock area's workspace and panel specs between passes
    pub(crate) docks: docking::LiveDock,
    /// The framework dialogs (the update dialogs), run once per pass after MaterialCraft's own UI
    pub framework_dialogs: craft_ui::dialog::DialogHost,
    /// Who MaterialCraft is to the framework's dialogs
    pub(crate) framework_host: std::sync::Arc<craft_host::Host>,
    /// What Copy or Cut put on the clipboard this frame, for the system clipboard
    pub(crate) system_clipboard: Option<String>,
    /// Fallback fonts for Arabic
    pub fonts: fonts::UiFonts,
    /// The icon font is installed (it takes effect on the frame after `set_fonts`)
    fonts_ready: bool,
    /// The frame that only installed the fonts: egui runs it again once they are loaded.
    fonts_frame: Option<u64>,
    ui_gesture_active: bool,
    /// The version this build names itself with: the Launcher's feed identity for a Nightly.
    pub build_version: String,
    /// The commit this build was made from, empty when the build could not tell.
    pub build_commit: String,
    /// The app binary's last step as the app leaves, run once at the end of `on_exit`. On macOS
    /// every quit ends the process inside AppKit's terminate, after `on_exit`, so code after
    /// `eframe::run_native` never runs there.
    pub at_exit: Option<Box<dyn FnOnce()>>,
    account_package_host: Option<AccountPackageHost>,
}

impl MaterialCraftApp {
    pub fn new(cc: &eframe::CreationContext<'_>, session: Session) -> MaterialCraftApp {
        Self::new_with_package_host(cc, session, None)
    }

    pub fn new_for_account(
        cc: &eframe::CreationContext<'_>,
        session: Session,
        host: impl Fn(AccountPackageRequest) -> Result<(), String> + 'static,
    ) -> MaterialCraftApp {
        Self::new_with_package_host(cc, session, Some(Box::new(host)))
    }

    fn new_with_package_host(cc: &eframe::CreationContext<'_>, session: Session, host: Option<AccountPackageHost>) -> MaterialCraftApp {
        let storage = if host.is_some() { None } else { cc.storage };
        let ui = storage.and_then(|s| eframe::get_value::<UiState>(s, "ui")).unwrap_or_default();
        theme::install(&cc.egui_ctx);
        let mut app = MaterialCraftApp::headless(session, ui);
        i18n::set_language(&app.ui.prefs.language);
        app.fonts_ready = true;
        app.ui.windows.home = host.is_none() && app.ui.prefs.show_home;
        app.account_package_host = host;
        #[cfg(not(target_arch = "wasm32"))]
        {
            app.dialogs = crate::native_dialogs::attached(&cc.egui_ctx);
            app.thumbs.enable_persistence(app.ui.prefs.library_cache);
        }

        app
    }

    /// An app without eframe (offscreen snapshots and tests): fonts are installed on the first frame, which draws nothing
    pub fn headless(session: Session, mut ui: UiState) -> MaterialCraftApp {
        ui.windows = state::Windows::default();
        ui.frame_all = true;
        let next_autosave = ui.prefs.autosave_minutes as f64 * 60.0;
        let mut app = MaterialCraftApp {
            session,
            ui,
            control: None,
            toasts: Vec::new(),
            cooker: cook::Cooker::default(),
            thumbs: thumbs::Thumbs::default(),
            template_previews: windows::TemplatePreviews::default(),
            graph: graph::GraphView::default(),
            view3d: view3d::View3dState::default(),
            view2d: view2d::View2dState::default(),
            function_editor: None,
            inspected_graph: None,
            inspected_folder: None,
            folder_property_draft: None,
            graph_property_draft: None,
            expose_parameter_dialog: None,
            graph_parents: Vec::new(),
            pattern_editor: None,
            input_queue: VecDeque::new(),
            pending_screenshots: Vec::new(),
            fps: 0.0,
            ui_ms: 0.0,
            status: String::new(),
            pending_load: None,
            quit_confirmed: false,
            last_time: 0.0,
            next_autosave,
            #[cfg(not(target_arch = "wasm32"))]
            autosave_workspace: std::hash::BuildHasher::hash_one(&std::hash::RandomState::new(), ()),
            #[cfg(not(target_arch = "wasm32"))]
            autosave_worker: None,
            styled: None,
            #[cfg(not(target_arch = "wasm32"))]
            updates_rt: crate::updates_ui::Runtime::default(),
            #[cfg(not(target_arch = "wasm32"))]
            dialogs: crate::native_dialogs::unattached(),
            #[cfg(not(target_arch = "wasm32"))]
            material_export_job: None,
            awaiting_save: None,
            keymap: menus::keymap(craft_keymap::Platform::current()),
            dispatcher: crate::shortcut_dispatch::Dispatcher::default(),
            docks: docking::LiveDock::default(),
            framework_dialogs: craft_ui::dialog::DialogHost::new(),
            framework_host: crate::framework::host(),
            system_clipboard: None,
            fonts: fonts::UiFonts::default(),
            fonts_ready: false,
            fonts_frame: None,
            ui_gesture_active: false,
            build_version: materialcraft_engine::VERSION.to_owned(),
            build_commit: String::new(),
            at_exit: None,
            account_package_host: None,
        };
        i18n::set_language(&app.ui.prefs.language);
        app.apply_prefs();

        // A session that has not touched its 3D view starts from the saved default
        if let Some(view) = &app.session.default_view3d
            && app.session.view3d == materialcraft_engine::View3d::default()
        {
            app.session.view3d = view.clone();
        }
        app
    }

    pub(crate) fn account_package(&self) -> bool {
        self.account_package_host.is_some()
    }

    pub fn account_package_capturable(&self) -> bool {
        self.session.account_package_capturable() && !self.ui_gesture_active && self.graph_property_draft.is_none() && self.folder_property_draft.is_none()
    }

    /// Service the package commands at their human entrypoints.
    pub(crate) fn account_file_action(&mut self, command: &str) -> bool {
        use AccountPackageRequest as Request;
        if !self.account_package() {
            return false;
        }
        let request = match command {
            "file.newPackage" => Request::New,
            "file.open" => Request::Open,
            "file.save" => Request::Save,
            "file.saveAs" => Request::SaveAs,
            "package.close" | "package.closeAll" | "ui.closeAll" | "ui.quit" => Request::Close,
            _ => return false,
        };
        crate::properties::GraphPropertyDraft::commit(self);
        crate::properties::FolderPropertyDraft::commit(self);
        let result = self.account_package_host.as_ref().map(|host| host(request));
        if let Some(Err(error)) = result {
            self.toast(error, true);
        }
        true
    }

    /// Push application preferences into the session
    pub fn apply_prefs(&mut self) {
        self.ui.prefs.library_cache = self.ui.prefs.library_cache.sanitized();
        let library_cache = self.ui.committed_prefs().library_cache.sanitized();
        if self.session.library_cache_prefs != library_cache {
            let _ = materialcraft_engine::execute(&mut self.session, "library.cache.configure", &serde_json::json!(library_cache));
        }
        self.thumbs.configure_cache(library_cache, self.session.library_cache_clear_epoch);

        self.ui.prefs.history = self.ui.prefs.history.sanitized();
        let history = self.ui.committed_prefs().history.sanitized();
        if self.session.history_prefs != history {
            let _ = materialcraft_engine::execute(&mut self.session, "session.history", &serde_json::json!(history));
        }

        self.ui.recent.truncate(self.ui.committed_prefs().recent_limit.clamp(1, crate::state::Prefs::MAX_RECENT));
        self.session.view_outputs_on_open = self.ui.committed_prefs().view_outputs_on_open;

        let camera = self.ui.committed_prefs().camera.sanitized();
        if self.session.camera != camera {
            self.session.set_camera_prefs(camera);
        }

        // Bound saved camera values before applying them
        let default_view = self.ui.committed_prefs().default_view3d.clone().map(|view| {
            let mut view = view.sanitized();
            view.target = self.session.camera.clamp_target(view.target);
            view
        });
        if self.session.default_view3d != default_view {
            self.session.default_view3d = default_view;
        }

        let preview_size = match self.ui.committed_prefs().preview_size {
            0 => None,
            size => Some(size.clamp(64, 8192)),
        };
        if self.session.preview_size != preview_size {
            let _ = materialcraft_engine::execute(&mut self.session, "view.previewSize", &serde_json::json!({"size": preview_size.unwrap_or(0)}));
        }
    }

    /// Run one command with a displayed snapshot and release the handoff before returning
    pub(crate) fn run_with_display_snapshot(
        &mut self,
        id: &str,
        params: Value,
        snapshot: materialcraft_engine::DisplaySnapshot,
    ) -> (Option<Value>, Option<materialcraft_engine::DisplaySnapshot>) {
        self.session.begin_display_handoff(snapshot);
        let result = self.run(id, params);
        let output = self.session.finish_display_handoff();
        (result, output)
    }

    /// Run an engine command, reporting errors as toasts. Returns the result on success
    pub fn run(&mut self, id: &str, mut params: Value) -> Option<Value> {
        if self.account_package()
            && matches!(id, "file.newPackage" | "file.open" | "file.save" | "file.saveAs" | "file.reload" | "package.close" | "package.closeAll")
        {
            self.toast("Use the MaterialCraft File menu for account packages.", true);
            return None;
        }
        if id.starts_with("graph.annotation.")
            || id.starts_with("graph.frame.")
            || id.starts_with("graph.comment.")
            || id.starts_with("graph.pin.")
            || id == "library.add"
        {
            if params.is_null() {
                params = serde_json::json!({});
            }
            if let (Some(parameters), Some(target)) = (params.as_object_mut(), self.graph.annotation_target.parameters().as_object()) {
                for (name, value) in target {
                    parameters.entry(name).or_insert_with(|| value.clone());
                }
            }
        }

        if id.starts_with("file.")
            || id.starts_with("package.")
            || matches!(id, "graph.open" | "graph.delete" | "graph.duplicate" | "folder.remove" | "explorer.paste" | "edit.undo" | "edit.redo")
        {
            crate::properties::GraphPropertyDraft::commit(self);
        }

        if matches!(id, "edit.undo" | "edit.redo") {
            if params.is_null() {
                params = serde_json::json!({});
            }
            if let Some(parameters) = params.as_object_mut() {
                parameters.entry("document").or_insert_with(|| Value::from(crate::history::document(self)));
            }
        }

        if matches!(
            id,
            "graph.node.add"
                | "graph.instance.add"
                | "graph.node.move"
                | "graph.frame.move"
                | "graph.wire.insertDot"
                | "edit.paste"
                | "edit.pasteWithoutLinks"
                | "edit.duplicate"
                | "edit.duplicateWithoutLinks"
        ) {
            if params.is_null() {
                params = serde_json::json!({});
            }

            if let Some(parameters) = params.as_object_mut() {
                parameters.entry("snapToGrid").or_insert(Value::Bool(self.ui.prefs.snap_to_grid));
            }
        }

        match cook::execute_guarded(&mut self.session, id, &params) {
            Ok(v) => {
                // The desktop sends no Paste event while the system clipboard is empty, so Copy and Cut fill it
                if matches!(id, "edit.copy" | "edit.cut")
                    && let Some(clip) = v.get("clip")
                {
                    self.system_clipboard = Some(clip.to_string());
                }

                if matches!(id, "graph.pin.add" | "library.add")
                    && let Some(materialcraft_engine::AnnotationSelection::Pin(pin)) = self.session.annotation_selection
                {
                    self.graph.pin_description_focus = Some(pin);
                    self.inspected_folder = None;
                    self.inspected_graph = None;
                    self.ui.dock.focus(docking::Panel::Properties);
                }

                self.sync_preferences_after_command(id);
                self.close_subgraph_after(id);
                if id == "graph.node.function.edit"
                    && let Ok(target) = serde_json::from_value::<materialcraft_engine::FunctionGraphTarget>(v["target"].clone())
                {
                    let target = match target {
                        materialcraft_engine::FunctionGraphTarget::Base { node, parameter } => Some((node, function::FunctionTarget::Base(parameter))),
                        materialcraft_engine::FunctionGraphTarget::Dynamic { node, parameter } => Some((node, function::FunctionTarget::Dynamic(parameter))),
                        _ => None,
                    };
                    if let Some((node, target)) = target {
                        crate::graph::subgraph_navigation::open_function(self, node, target);
                    }
                }

                if matches!(id, "view.3d.assign" | "view.3d.outputs") {
                    self.ui.dock.focus(docking::Panel::View3d);
                }

                Some(v)
            }
            Err(e) => {
                self.toast(e.to_string(), true);
                None
            }
        }
    }

    /// Commands commit explicit preferences even while the window presents a draft
    pub(crate) fn sync_preferences_after_command(&mut self, id: &str) {
        let prefs = &mut self.ui.prefs;
        let applied = self.ui.preferences.applied.as_mut();
        match id {
            "view.previewSize" => {
                prefs.preview_size = self.session.preview_size.unwrap_or(0);
                if let Some(applied) = applied {
                    applied.preview_size = prefs.preview_size;
                }
            }
            "view.3d.saveDefault" => {
                prefs.default_view3d.clone_from(&self.session.default_view3d);
                if let Some(applied) = applied {
                    applied.default_view3d.clone_from(&prefs.default_view3d);
                }
            }
            "library.cache.configure" => {
                prefs.library_cache = self.session.library_cache_prefs;
                if let Some(applied) = applied {
                    applied.library_cache = prefs.library_cache;
                }
            }
            "session.history" => {
                prefs.history = self.session.history_prefs;
                if let Some(applied) = applied {
                    applied.history = prefs.history;
                }
            }
            _ => {}
        }
    }

    pub(crate) fn close_subgraph_after(&mut self, command: &str) {
        if command.starts_with("file.new")
            || command.starts_with("package.")
            || matches!(command, "file.open" | "file.reload" | "graph.open" | "graph.delete" | "graph.duplicate" | "folder.remove" | "explorer.paste")
        {
            self.graph.inspected_node = None;
            self.inspected_graph = None;
            self.graph_property_draft = None;
            self.inspected_folder = None;
            self.folder_property_draft = None;
            self.graph_parents.clear();
            self.pattern_editor = None;
            self.function_editor = None;
            self.graph.selected_wires.clear();
            self.graph.cancel_gesture();
        }
        self.reconcile_editors();
        if (materialcraft_engine::selection_commands::supports(command) || matches!(command, "edit.undo" | "edit.redo"))
            && let Some(editor) = &mut self.function_editor
            && matches!(editor.target, function::FunctionTarget::Graph)
        {
            editor.selection = self.session.selection.iter().filter_map(|id| u32::try_from(id.0).ok()).collect();
        }
    }

    pub(crate) fn reconcile_editors(&mut self) {
        if self
            .inspected_folder
            .as_ref()
            .is_some_and(|(document, path)| !self.session.package(*document).is_ok_and(|package| package.folder_paths().contains(path)))
        {
            self.inspected_folder = None;
            self.folder_property_draft = None;
        }
        if self.inspected_graph.is_some_and(|target| target.get(&self.session).is_err()) {
            self.inspected_graph = None;
        }
        if self.function_editor.as_ref().is_some_and(|editor| editor.current(self).is_none()) {
            self.function_editor = None;
        }
        if self.pattern_editor.as_ref().is_some_and(|editor| editor.current(self).is_none()) {
            self.pattern_editor = None;
        }
        crate::view3d::clear_stale_inspection(self);
    }

    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        let text = text.into();
        self.session.log(text.clone());
        self.toast_only(text, error);
    }

    pub(crate) fn toast_only(&mut self, text: String, error: bool) {
        self.status = text.clone();
        self.toasts.push(Toast { text, error, until: self.last_time + if error { 6.0 } else { 3.0 } });
    }

    /// Every `prefs.autosave_minutes`, write a modified package to the autosave folder
    #[cfg(not(target_arch = "wasm32"))]
    fn autosave(&mut self, now: f64) {
        let preferences = self.ui.committed_prefs();
        let period = f64::from(preferences.autosave_minutes) * 60.0;
        if period <= 0.0 || !self.session.modified {
            self.next_autosave = now + period;
            return;
        }

        // A slow disk must not accumulate multiple package snapshots
        if now < self.next_autosave || self.autosave_worker.as_ref().is_some_and(|worker| !worker.is_finished()) {
            return;
        }

        self.next_autosave = now + period;
        let folder = crate::autosave_versions::folder(&user_dir("autosave"), self.session.path.as_deref(), self.autosave_workspace, self.session.document_id);
        let package = self.session.pkg.clone();
        let keep = preferences.autosave_versions.clamp(1, crate::state::Prefs::MAX_AUTOSAVE_VERSIONS);
        let worker =
            std::thread::Builder::new().name("materialcraft-autosave".into()).spawn(move || match crate::autosave_versions::save(&folder, &package, keep) {
                Ok(()) => log::info!("Saved a recovery copy"),
                Err(error) => log::warn!("Could not save a recovery copy ({:?})", error.kind()),
            });
        match worker {
            Ok(worker) => self.autosave_worker = Some(worker),
            Err(error) => log::warn!("Could not start autosave ({:?})", error.kind()),
        }
    }
}

impl eframe::App for MaterialCraftApp {
    fn auto_save_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs(if cfg!(target_arch = "wasm32") { 5 } else { 30 })
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if self.account_package() {
            return;
        }
        if let Some(applied) = self.ui.preferences.applied.as_mut() {
            std::mem::swap(applied, &mut self.ui.prefs);
        }
        eframe::set_value(storage, "ui", &self.ui);
        if let Some(applied) = self.ui.preferences.applied.as_mut() {
            std::mem::swap(applied, &mut self.ui.prefs);
        }
    }

    fn persist_egui_memory(&self) -> bool {
        !self.account_package()
    }

    /// The one exit path macOS has: its quit ends the process before `run_native` returns.
    fn on_exit(&mut self) {
        if let Some(at_exit) = self.at_exit.take() {
            at_exit();
        }
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        control::feed_input(self, raw);
        self.before_input(ctx);
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.step(ctx);
        self.close_path(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        #[cfg(not(target_arch = "wasm32"))]
        crate::framework::before_ui(ui.ctx(), &*frame);
        self.draw(ui);
        #[cfg(not(target_arch = "wasm32"))]
        self.dialogs.show_pending(Some(&*frame));
        #[cfg(target_arch = "wasm32")]
        let _ = frame;
    }
}

impl MaterialCraftApp {
    /// Per-frame logic before drawing: styles, the control channel, cooking, shortcuts
    pub fn step(&mut self, ctx: &egui::Context) {
        if !self.fonts_ready {
            theme::install(ctx);
            ctx.request_repaint();
            return;
        }
        if self.reruns_fonts_frame(ctx) {
            ctx.request_repaint();
            return;
        }

        i18n::set_language(&self.ui.prefs.language);
        self.fonts.update(ctx, &self.ui.prefs.language, self.ui.windows.preferences);
        let now = ctx.input(|i| i.time);
        let dt = (now - self.last_time) as f32;
        if dt > 0.0 {
            self.fps = self.fps * 0.9 + (1.0 / dt) * 0.1;
        }
        self.last_time = now;
        let style = (self.ui.prefs.brightness, self.ui.prefs.accent);
        if self.styled != Some(style) {
            theme::apply(ctx, style.0, style.1);
            self.styled = Some(style);
        }

        let scale = self.ui.prefs.ui_scale.clamp(0.5, 3.0);
        if (ctx.zoom_factor() - scale).abs() > 1e-3 && !ctx.input(|input| input.pointer.any_down()) {
            ctx.set_zoom_factor(scale);
        }

        if ctx.input(|input| input.pointer.any_pressed()) {
            self.session.finish_edit();
        }

        crate::unsaved::finish_quit(self, ctx);
        control::poll(self, ctx);
        web_files::poll(self);
        #[cfg(not(target_arch = "wasm32"))]
        crate::native_dialogs::poll(self);
        #[cfg(not(target_arch = "wasm32"))]
        crate::export::poll(self, ctx);
        if !crate::shell::modality::Modality::capture(self, ctx).is_blocked() {
            for f in ctx.input(|i| i.raw.dropped_files.clone()) {
                web_files::dropped(self, ctx, &f);
            }
        }

        self.apply_prefs();
        cook::drive(self, ctx);
        #[cfg(not(target_arch = "wasm32"))]
        self.autosave(now);
        #[cfg(not(target_arch = "wasm32"))]
        crate::updates_ui::tick(self, ctx);
        self.reconcile_editors();
        menus::shortcuts(self, ctx);
        self.publish_clipboard(ctx);
        self.toasts.retain(|t| t.until > now);
        if !self.input_queue.is_empty() {
            ctx.request_repaint();
        }
    }

    /// Hand what Copy or Cut put on the clipboard to the system clipboard
    fn publish_clipboard(&mut self, ctx: &egui::Context) {
        if let Some(text) = self.system_clipboard.take() {
            ctx.copy_text(text);
        }
    }

    /// Whether this pass is egui's rerun of the frame that only installed the fonts
    fn reruns_fonts_frame(&mut self, ctx: &egui::Context) -> bool {
        self.fonts_frame = self.fonts_frame.filter(|frame| *frame == ctx.cumulative_frame_nr());
        self.fonts_frame.is_some()
    }

    /// Draw the whole window into `ui`
    pub fn draw(&mut self, ui: &mut egui::Ui) {
        crate::annotation::activate(self, crate::annotation::target(self));
        let ctx = ui.ctx().clone();
        if !self.fonts_ready {
            self.fonts_ready = true;
            self.fonts_frame = Some(ctx.cumulative_frame_nr());
            return;
        }
        if self.reruns_fonts_frame(&ctx) {
            return;
        }

        let t0 = now_ms();

        // Tab can focus a menu or toolbar button while drawing; preserve keyboard ownership
        self.graph.keyboard_was_focused = crate::framework::widget_has_keyboard(&ctx);
        menus::menu_bar(self, ui);
        if self.ui.prefs.show_toolbar {
            toolbar::main_toolbar(self, ui);
        }
        toolbar::status_bar(self, ui);
        self.ui.explorer.hovered = false;
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(theme::Tokens::get(&ctx).chrome)).show(ui, |ui| docking::show(self, ui));
        windows::show(self, &ctx);
        self.framework_dialogs.run(ui);
        crate::framework::release_keyboard(&ctx);
        #[cfg(not(target_arch = "wasm32"))]
        if crate::window_controls::app_draws_frame(&ctx) {
            crate::window_controls::resize_zones(ui);
        }

        let gesture_active = ctx.input(|input| input.pointer.any_down()) || crate::framework::widget_has_keyboard(&ctx);
        if !gesture_active && (self.ui_gesture_active || ctx.input(|input| input.pointer.any_released())) {
            self.session.finish_edit();
        }
        self.ui_gesture_active = gesture_active;
        self.publish_clipboard(&ctx);
        crate::toast::show(self, &ctx);
        control::request_screenshots(self, &ctx);
        let dt = (now_ms() - t0) as f32;
        self.ui_ms = if self.ui_ms == 0.0 { dt } else { self.ui_ms * 0.9 + dt * 0.1 };
    }
}

#[cfg(test)]
#[path = "material_craft_app.exit_hook_test.rs"]
mod exit_hook_tests;

#[cfg(test)]
#[path = "material_craft_app.test.rs"]
mod tests;

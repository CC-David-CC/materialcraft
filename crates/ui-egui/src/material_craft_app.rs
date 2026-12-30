mod embedded_editor_key;

use crate::UiState;
use crate::{
    appearance, commands, control, control_hooks, cook, docking, function, graph, i18n, now_ms, pattern, thumbs, toolbar, view2d, view3d, web_files, windows,
};
use embedded_editor_key::EmbeddedEditorKey;
use materialcraft_engine::Session;
use serde_json::Value;
use std::sync::Arc;

/// One message of the outbox: `step` posts each to the window's notice center and empties the outbox.
pub struct Toast {
    /// The message.
    pub text: String,
    /// Whether it reports an error.
    pub error: bool,
}

/// How a window opens: the frame decision, where the settings live and the eframe-era file to import once.
pub struct StartOptions {
    /// Who draws the window frame; `None` when the app has no say (browser, tests).
    pub frame: Option<craft_window::policy::Decision>,
    /// Where the settings store lives.
    pub settings: craft_settings::Location,
    /// The old eframe storage file (or the browser's localStorage key), read once.
    pub legacy_settings: Option<std::path::PathBuf>,
}

// `Location` has no `Default`, so the derive the contract names cannot compile: written by hand.
impl Default for StartOptions {
    fn default() -> Self {
        StartOptions { frame: None, settings: craft_settings::Location::Auto, legacy_settings: None }
    }
}

impl StartOptions {
    pub fn open_settings(&self) -> craft_settings::SettingsStore<UiState> {
        let legacy = self.legacy_settings.clone().into_iter().map(crate::settings::eframe_legacy).collect();
        let (settings, report) = craft_settings::SettingsStore::open_with(craft_settings::OpenOptions::new(self.settings.clone()).legacy(legacy));
        log::info!("settings loaded from {:?}", report.source);
        settings
    }

    /// The browser build's options: the settings live in localStorage under the `materialcraft/` key prefix, and
    /// eframe's `"ui"` item is imported once. `Location::Auto` resolves to memory in a browser, which saves nothing.
    pub fn browser() -> Self {
        StartOptions {
            settings: craft_settings::Location::Dir(std::path::PathBuf::from("materialcraft")),
            legacy_settings: Some(std::path::PathBuf::from("ui")),
            ..Default::default()
        }
    }
}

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
    /// The control port's requests, while the app was started with `--control`.
    pub control: Option<craft_automation::ControlChannel>,
    /// The control port's listening socket, held while the channel serves.
    #[cfg(not(target_arch = "wasm32"))]
    pub control_listener: Option<craft_automation::server::Listening>,
    /// Agents in the open window through the ArtCraft Launcher's switch (set by the host)
    #[cfg(not(target_arch = "wasm32"))]
    pub agents: Option<crate::agents::Agents>,
    /// An agent's request is running ([`crate::control`]); what it starts may not reach files
    /// outside the agent folders ([`Self::agent_driven`])
    pub(crate) agent_request: bool,
    /// Input an agent queued (`ui.input` and the input methods) has not all run yet: the shortcuts
    /// and clicks it makes may not reach files outside the agent folders either
    #[doc(hidden)]
    pub agent_input: bool,
    /// The session the window holds while an agent's file tool runs on its own one
    /// ([`crate::control::handle_agent`]), kept for the next such request
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) agent_spare: Option<Session>,
    /// Messages waiting for `step` to post them as notices.
    pub toasts: Vec<Toast>,
    /// Who draws the window frame.
    pub(crate) frame: Option<craft_window::policy::Decision>,
    /// The command states the runtime reads each frame.
    pub(crate) command_states: craft_tracked::Tracked<craft_ui::runtime::commands::CommandStates>,
    /// The app's commands.
    pub(crate) catalog: craft_ui::runtime::commands::AppCatalog,
    /// The user's shortcut changes over the catalog's defaults.
    pub(crate) overrides: Arc<craft_keymap::Overrides>,
    /// The menu bar the shell draws.
    pub(crate) menu: craft_tracked::Tracked<craft_menu::MenuBar>,
    pub(crate) menu_inputs: Option<commands::MenuInputs>,
    /// The native menu bar (macOS).
    #[cfg(any(target_os = "macos", test))]
    pub(crate) native_menu: Option<craft_menu::NativeMenu>,
    /// The drop under way arrived while input was blocked: its files are refused when they are delivered, which on the
    /// web is after the browser has read them, by when the prompt may have closed.
    drop_refused: bool,
    /// The shared services, replaced as a whole on a language change.
    pub(crate) host: Arc<craft_host::Host>,
    /// The native file panels behind the Host's file service: they open on the main thread, once per pass.
    #[cfg(not(target_arch = "wasm32"))]
    file_panels: Option<craft_dialogs::service::FilePanels>,
    /// The window's notices.
    pub(crate) notices: craft_ui::notices::NoticeCenter,
    /// The settings document.
    pub(crate) settings: craft_settings::SettingsStore<UiState>,
    /// The commands fired since the last frame.
    pub(crate) fired: Vec<craft_ui::runtime::commands::Fired>,
    /// Requests the control hooks leave for panels.
    pub(crate) hooks: control_hooks::Hooks,
    /// The file picks in flight and what each does.
    pub(crate) picks: std::collections::HashMap<craft_host::PickId, crate::native_dialogs::Then>,
    /// A snapshot of the displayed GPU frame being copied or saved.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) render_export: Option<view3d::RenderExport>,
    /// The one displayed mesh being prepared for a menu or control request.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) mesh_export: Option<view3d::MeshExport>,
    /// The export downloads waiting for the open pick to be answered, each with its bytes.
    pub(crate) downloads: std::collections::VecDeque<(craft_host::PickRequest, Vec<u8>)>,
    /// The unsaved-changes prompt, while it is open.
    pub(crate) unsaved: Option<crate::unsaved::Pending>,
    /// Autosave of a modified package.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) autosave: crate::autosave::State,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) display_loss: crate::display_loss_recovery::DisplayLossRecovery,
    /// Background cooking of the open graph
    pub cooker: cook::Cooker,
    /// Node output thumbnails and library previews
    pub thumbs: thumbs::Thumbs,
    pub(crate) library_rows: Option<Arc<crate::library::LibraryRows>>,
    /// The graph editor's gesture state
    pub graph: graph::GraphView,
    pub(crate) navigation_drag: Option<crate::canvas_navigation::Drag>,
    pub(crate) pointer_press: crate::canvas_navigation::Press,
    pub view3d: view3d::View3dState,
    pub view2d: view2d::View2dState,
    /// Embedded graph editors in the main graph panel
    pub pattern_editor: Option<pattern::PatternEditor>,
    pub function_editor: Option<function::FunctionEditor>,
    pub(crate) inspected_graph: Option<materialcraft_engine::GraphTarget>,
    pub(crate) breadcrumb_properties: Option<crate::properties::BreadcrumbProperties>,
    pub(crate) pinned_properties: Option<crate::properties::PinnedProperties>,
    pub(crate) pinned_history: Option<crate::history::PinnedHistory>,
    pub(crate) inspected_folder: Option<(u64, String)>,
    pub(crate) inspected_resource: Option<(u64, String)>,
    /// The document of the package row picked in the Explorer
    pub(crate) inspected_package: Option<u64>,
    /// The selection the last frame saw, so a change to it can end an Explorer inspection
    seen_selection: Vec<materialcraft_engine::core::NodeId>,
    /// The embedded editor's selection the last frame saw: the FX-Map and function editors keep their own
    seen_editor: Option<(EmbeddedEditorKey, Vec<u32>)>,
    pub(crate) expose_parameter_dialog: Option<crate::properties::ExposeParameterDialog>,
    pub(crate) graph_parents: Vec<graph::graph_parent::GraphParent>,
    pub(crate) view_tabs: graph::view_tabs::ViewTabs,
    pub fps: f32,
    /// Smoothed CPU time spent building the UI per frame (ms)
    pub ui_ms: f32,
    /// The last status message (bottom left)
    pub status: String,
    pub(crate) pending_load: Option<(String, Vec<u8>)>,
    pub(crate) quit_confirmed: bool,
    last_time: f64,
    /// Release checks and the update prompt (desktop only)
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) updates_rt: crate::updates_ui::Runtime,
    /// The material export jobs, queued through the host (desktop only)
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) material_export: crate::export::PublishJobs,
    /// At most one point or stop gesture can be active in Properties.
    pub(crate) parameter_gesture: egui::util::IdTypeMap,
    /// An expanded editor to reveal in the current inspector's scroll area.
    pub(crate) property_reveal: Option<egui::Response>,
    /// Per-node choices follow the lifetime of the graph and its nodes.
    pub(crate) node_controls:
        std::collections::HashMap<(materialcraft_engine::GraphTarget, materialcraft_engine::core::NodeId), Box<crate::properties::NodeControls>>,
    /// The name typed for a new preset
    pub(crate) preset_name: String,
    /// The unapplied Function JSON text, by the graph, node and parameter it was typed for
    pub(crate) function_json: std::collections::HashMap<(materialcraft_engine::GraphTarget, materialcraft_engine::core::NodeId, String), String>,
    /// Attribute text typed and not committed yet
    pub(crate) pending_text: Option<crate::edit_commit::PendingText>,
    /// The command the open gesture last ran, so its release does not run it again
    pub(crate) gesture_run: Option<crate::edit_commit::GestureRun>,
    /// The Levels editor's histograms, per cook result and output port
    pub(crate) levels_histograms:
        std::collections::HashMap<(u64, usize, materialcraft_engine::HistogramChannel), Arc<craft_imaging::ui::histogram::HistogramData>>,
    /// What Copy or Cut put on the clipboard this frame, for the system clipboard
    pub(crate) system_clipboard: Option<String>,
    ui_gesture_active: bool,
    account_package_host: Option<AccountPackageHost>,
    /// The version this build names itself with: the Launcher's feed identity for a Nightly.
    pub build_version: String,
    /// The commit this build was made from, empty when the build could not tell.
    pub build_commit: String,
    /// The app binary's last step as the app leaves, run once at the end of `on_exit`. On macOS
    /// every quit ends the process inside AppKit's terminate, after `on_exit`, so code after
    /// `eframe::run_native` never runs there.
    pub at_exit: Option<Box<dyn FnOnce()>>,
}

impl MaterialCraftApp {
    /// Installs the framework runtime on `ctx`: the app's root environment, fonts and window frame. Returns the
    /// installed font stack.
    pub fn install_runtime(ctx: &egui::Context, frame: Option<craft_window::policy::Decision>) -> Result<craft_ui::fonts::Stack, craft_ui::InstallError> {
        Self::install_runtime_with_system(ctx, frame, Arc::new(craft_window::system::SystemWindows), true)
    }

    /// Installs the same app runtime for an offscreen context, without polling the desktop pointer or physical
    /// buttons. Synthetic pointer events are the sole input; otherwise a platform reporting its physical button
    /// as up can make the lost-release recovery end a simulated drag before its next move.
    pub fn install_headless_runtime(
        ctx: &egui::Context,
        frame: Option<craft_window::policy::Decision>,
    ) -> Result<craft_ui::fonts::Stack, craft_ui::InstallError> {
        crate::app_icons::register();
        Self::install_runtime_with_system(ctx, frame, Arc::new(craft_window::system::NoWindows), false)
    }

    fn install_runtime_with_system(
        ctx: &egui::Context,
        frame: Option<craft_window::policy::Decision>,
        system: Arc<dyn craft_window::system::WindowSystem>,
        links: bool,
    ) -> Result<craft_ui::fonts::Stack, craft_ui::InstallError> {
        // Consume recorded trackpad input before the runtime scrolls the preferences page
        ctx.add_plugin(crate::preferences::TrackpadCapture::default());
        craft_ui::install(ctx, Self::install_spec(frame, system, links))?;
        let fonts = appearance::ui_font_stack();
        fonts.install(ctx);
        Ok(fonts)
    }

    /// The runtime's install spec. With `links`, a native build opens the URLs a pass asks for (the Help menu, Home,
    /// About) with the system's handler: eframe is built without its `links` feature, so nothing else opens them. A
    /// headless install leaves them in the pass output, where a test reads them and no browser starts.
    fn install_spec(frame: Option<craft_window::policy::Decision>, system: Arc<dyn craft_window::system::WindowSystem>, links: bool) -> craft_ui::InstallSpec {
        let shell = craft_host::target::ShellInfo::default().backend(craft_host::target::Backend::from_env());
        // Runtime defaults are the production wheel modifiers and eframe clipboard; repeats are set in root_env.
        let mut spec = craft_ui::InstallSpec::new(shell, system).app_id(crate::os_window::app_id()).looks(crate::toolbar::looks());
        if let Some(decision) = frame {
            spec = spec.frame(decision);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if links {
            spec = spec.open_links(craft_platform::open::open_external);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = links;
        spec
    }

    /// The app in an eframe window: installs the runtime with `options.frame`, keeps the decision, and opens the
    /// settings store at `options.settings`, importing `options.legacy_settings` once.
    pub fn new(cc: &eframe::CreationContext<'_>, session: Session, options: StartOptions) -> MaterialCraftApp {
        let settings = options.open_settings();
        Self::with_settings(cc, session, options.frame, settings)
    }

    /// Desktop startup reads resource limits before loading the first package. Reuse that store
    /// so legacy import and recovery run only once.
    pub fn with_settings(
        cc: &eframe::CreationContext<'_>,
        session: Session,
        frame: Option<craft_window::policy::Decision>,
        settings: craft_settings::SettingsStore<UiState>,
    ) -> MaterialCraftApp {
        let installed = Self::install_runtime(&cc.egui_ctx, frame.clone());
        let mut app = Self::for_platform(session, settings.get().clone(), craft_ui::runtime::windows::os_of(&cc.egui_ctx));

        // The window keeps its 3D frame up while a new mesh or environment builds on a worker thread
        #[cfg(not(target_arch = "wasm32"))]
        {
            app.view3d.background_builds = true;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(display) = &cc.wgpu_render_state {
            let health = app.view3d.attach_gpu(display);
            app.display_loss.watch(display, &cc.egui_ctx, health.clone());
            if let Some(health) = health {
                app.view2d.attach_gpu(display, health.clone());
                let (device, queue, info) = (display.device.clone(), display.queue.clone(), display.adapter.get_info());
                app.session
                    .install_blur_factory(move || materialcraft_render::presentation_executor(device.clone(), queue.clone(), info.clone(), health.clone()));
            }
        }

        app.settings = settings;
        app.frame = frame;
        app.ui.windows.home = app.ui.prefs.show_home && app.session.path.is_none() && app.session.load_warnings.is_empty();
        if let Err(error) = installed {
            app.toast(crate::i18n::trf("The interface could not start completely: {error}", &[("error", &error)]), true);
        }
        crate::app_icons::register();

        let host = Self::host_builder().jobs(craft_host::default_jobs());
        #[cfg(not(target_arch = "wasm32"))]
        let host = {
            let ctx = cc.egui_ctx.clone();
            let (files, panels) = craft_dialogs::service::FileService::new(craft_host::Wake::new(move || ctx.request_repaint()));
            app.file_panels = Some(panels);
            app.thumbs.enable_persistence(app.ui.prefs.library_cache);
            host.files(Arc::new(files))
        };

        // The browser host uses the browser's own picker and downloads
        #[cfg(target_arch = "wasm32")]
        let host = {
            let ctx = cc.egui_ctx.clone();
            host.files(Arc::new(craft_platform::browser_files::BrowserFiles::new(move || ctx.request_repaint())))
        };
        app.host = Arc::new(host.build());

        #[cfg(not(target_arch = "wasm32"))]
        {
            let ctx = cc.egui_ctx.clone();
            app.material_export = crate::export::PublishJobs::new(app.host.jobs_shared().clone(), craft_host::Wake::new(move || ctx.request_repaint()));
        }

        #[cfg(any(target_os = "macos", test))]
        if cfg!(target_os = "macos") && cc.winit_window().is_some() {
            let ctx = &cc.egui_ctx;
            let name = crate::os_window::name_for(crate::os_window::identity());
            let layout = crate::native_menu::layout(&app, ctx);
            app.native_menu = menu_or_quit_fallback(craft_menu::mac::install(ctx, &layout.bar), || craft_menu::mac::install_app_menu(ctx, name));
        }

        app
    }

    pub(crate) fn viewport_gpu_available(&self) -> bool {
        self.session.cook_resources.gpu_filters && self.view3d.gpu_available()
    }

    /// The Host's services every app shares: the app's identity and icon (the update dialogs show both) and the
    /// translation catalog in the current language.
    fn host_builder() -> craft_host::HostBuilder {
        craft_host::Host::builder(craft_host::AppInfo { id: "materialcraft", name: "MaterialCraft", version: materialcraft_engine::VERSION })
            .app_icon(craft_host::AppIconSource::new(include_bytes!("../../../assets/app-icon/hicolor/128x128/apps/ai.storyteller.materialcraft.png")))
            .i18n(i18n::host_i18n())
            .lang(i18n::lang())
    }

    /// An app without eframe (offscreen snapshots and tests): no runtime and no `Context`; jobs run inline and the
    /// settings live in memory. A test installs the runtime on its own context with [`Self::install_headless_runtime`].
    pub fn headless(session: Session, ui: UiState) -> MaterialCraftApp {
        Self::for_platform(session, ui, craft_keymap::Platform::current())
    }

    pub(crate) fn for_platform(mut session: Session, mut ui: UiState, platform: craft_keymap::Platform) -> MaterialCraftApp {
        session.use_single_graph_view();
        session.install_blur_factory(materialcraft_render::blur_executor);
        ui.windows = crate::state::Windows::default();
        ui.frame_all = true;
        i18n::set_language(&ui.prefs.language);
        let catalog = commands::catalog(platform, &session.library_entries(), session.library_generation());

        let mut app = MaterialCraftApp {
            session,
            ui,
            control: None,
            #[cfg(not(target_arch = "wasm32"))]
            control_listener: None,
            #[cfg(not(target_arch = "wasm32"))]
            agents: None,
            agent_request: false,
            agent_input: false,
            #[cfg(not(target_arch = "wasm32"))]
            agent_spare: None,
            toasts: Vec::new(),
            frame: None,
            command_states: Default::default(),
            catalog,
            overrides: Default::default(),
            menu: Default::default(),
            menu_inputs: None,
            #[cfg(any(target_os = "macos", test))]
            native_menu: None,
            drop_refused: false,
            host: Arc::new(Self::host_builder().jobs(Arc::new(craft_host::InlineJobs)).build()),
            #[cfg(not(target_arch = "wasm32"))]
            file_panels: None,
            notices: craft_ui::notices::NoticeCenter::new(),
            settings: craft_settings::SettingsStore::open(craft_settings::Location::Memory).0,
            fired: Vec::new(),
            hooks: Default::default(),
            picks: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            render_export: None,
            #[cfg(not(target_arch = "wasm32"))]
            mesh_export: None,
            downloads: Default::default(),
            unsaved: None,
            #[cfg(not(target_arch = "wasm32"))]
            autosave: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            display_loss: Default::default(),
            cooker: cook::Cooker::default(),
            thumbs: thumbs::Thumbs::default(),
            library_rows: None,
            graph: graph::GraphView::default(),
            navigation_drag: None,
            pointer_press: Default::default(),
            view3d: view3d::View3dState::default(),
            view2d: view2d::View2dState::default(),
            function_editor: None,
            inspected_graph: None,
            breadcrumb_properties: None,
            pinned_properties: None,
            pinned_history: None,
            inspected_folder: None,
            inspected_resource: None,
            inspected_package: None,
            seen_selection: Vec::new(),
            seen_editor: None,
            expose_parameter_dialog: None,
            graph_parents: Vec::new(),
            view_tabs: Default::default(),
            pattern_editor: None,
            fps: 0.0,
            ui_ms: 0.0,
            status: String::new(),
            pending_load: None,
            quit_confirmed: false,
            last_time: 0.0,
            #[cfg(not(target_arch = "wasm32"))]
            updates_rt: crate::updates_ui::Runtime::default(),
            #[cfg(not(target_arch = "wasm32"))]
            material_export: crate::export::PublishJobs::new(Arc::new(craft_host::InlineJobs), craft_host::Wake::new(|| {})),
            node_controls: Default::default(),
            parameter_gesture: Default::default(),
            property_reveal: None,
            preset_name: String::new(),
            function_json: Default::default(),
            pending_text: None,
            gesture_run: None,
            levels_histograms: Default::default(),
            system_clipboard: None,
            build_version: materialcraft_engine::VERSION.to_owned(),
            build_commit: String::new(),
            at_exit: None,
            ui_gesture_active: false,
            account_package_host: None,
        };

        commands::menu_bar(&mut app, crate::shell::modality::Modality::Free);
        app.apply_prefs();

        // A project supplied at launch was opened before there was a window for its warnings
        crate::windows::after_open(&mut app);

        // A session that has not touched its 3D view starts from the saved default
        if let Some(view) = &app.session.default_view3d
            && app.session.view3d == materialcraft_engine::View3d::default()
        {
            app.session.view3d = view.clone();
        }

        app
    }

    pub fn new_for_account(cc: &eframe::CreationContext<'_>, session: Session, host: impl Fn(AccountPackageRequest) -> Result<(), String> + 'static) -> Self {
        let mut app = Self::new(cc, session, StartOptions { settings: craft_settings::Location::Memory, ..Default::default() });
        app.account_package_host = Some(Box::new(host));
        app.menu_inputs = None;
        commands::menu_bar(&mut app, crate::shell::modality::Modality::Free);
        app.ui.windows.home = false;
        app
    }

    pub(crate) fn account_package(&self) -> bool {
        self.account_package_host.is_some()
    }

    pub fn account_package_capturable(&self) -> bool {
        self.session.account_package_capturable() && !self.ui_gesture_active && self.pending_text.is_none()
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
        crate::edit_commit::flush_pending_text(self);
        let result = self.account_package_host.as_ref().map(|host| host(request));
        if let Some(Err(error)) = result {
            self.toast(error, true);
        }
        true
    }

    /// Push application preferences into the session
    pub fn apply_prefs(&mut self) {
        self.ui.prefs.cook_resources.cache_mib = self.ui.prefs.cook_resources.cache_mib.min(materialcraft_engine::CookResources::MAX_CACHE_MIB);
        #[cfg(not(target_arch = "wasm32"))]
        self.ui.prefs.cook_resources.limit_to_machine();
        let resources = self.ui.prefs.cook_resources;
        if self.session.cook_resources != resources {
            let _ = materialcraft_engine::execute(&mut self.session, "session.resources", &serde_json::json!(resources));
        }
        self.ui.prefs.library_cache = self.ui.prefs.library_cache.sanitized();
        let library_cache = self.ui.prefs.library_cache;
        if self.session.library_cache_prefs != library_cache {
            let _ = materialcraft_engine::execute(&mut self.session, "library.cache.configure", &serde_json::json!(library_cache));
        }

        self.ui.prefs.history = self.ui.prefs.history.sanitized();
        let history = self.ui.prefs.history;
        if self.session.history_prefs != history {
            let _ = materialcraft_engine::execute(&mut self.session, "session.history", &serde_json::json!(history));
        }

        self.ui.prefs.grid_size =
            self.ui.prefs.grid_size.clamp(materialcraft_engine::graph_grid::MIN_GRID_SIZE, materialcraft_engine::graph_grid::MAX_GRID_SIZE);
        if self.session.grid_size != self.ui.prefs.grid_size {
            let _ = materialcraft_engine::execute(&mut self.session, "graph.grid.size", &serde_json::json!({"size": self.ui.prefs.grid_size}));
        }

        self.ui.recent.truncate(self.ui.prefs.recent_limit.clamp(1, crate::state::Prefs::MAX_RECENT));
        self.session.view_outputs_on_open = self.ui.prefs.view_outputs_on_open;

        let camera = self.ui.prefs.camera.sanitized();
        if self.session.camera != camera {
            self.session.set_camera_prefs(camera);
        }

        // Bound saved camera values before applying them
        let mut view = self.ui.prefs.initial_view3d().sanitized();
        view.target = self.session.camera.clamp_target(view.target);
        if self.session.default_view3d.as_ref() != Some(&view) {
            self.session.default_view3d = Some(view);
        }

        // A retired command must not reserve a shortcut or alter canvas gesture matching
        for &id in crate::menus::RETIRED_COMMANDS {
            self.ui.shortcut_overrides.remove(id);
            self.ui.prefs.pointer_shortcuts.remove(id);
        }

        // A new `Arc` rebuilds the runtime's keymap, so only a change replaces it
        if *self.overrides != self.ui.shortcut_overrides {
            drop_clicks(&mut self.ui.shortcut_overrides);
            self.overrides = Arc::new(self.ui.shortcut_overrides.clone());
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

    /// Whether an agent drives the window now: its request runs, or input it queued is being fed
    pub fn agent_driven(&self) -> bool {
        self.agent_request || self.agent_input
    }

    /// Run an engine command, reporting errors as toasts. Returns the result on success
    pub fn run(&mut self, id: &str, mut params: Value) -> Option<Value> {
        if self.account_package()
            && matches!(id, "file.newPackage" | "file.open" | "file.save" | "file.saveAs" | "file.reload" | "package.close" | "package.closeAll")
        {
            self.toast("Use the MaterialCraft File menu for account packages.", true);
            return None;
        }
        // Agent clicks and shortcuts must respect the same file roots as command.run
        #[cfg(not(target_arch = "wasm32"))]
        if self.agent_driven()
            && let Err(error) = materialcraft_automation::workspace::authorize_command(id, &params)
        {
            self.toast(format!("{} ({id}): {error}", crate::i18n::tr("An AI agent can't do this")), true);
            return None;
        }

        // Commit pending text before a command can delete, rename or save its target
        crate::edit_commit::flush_pending_text(self);
        if let Some(result) = graph::view_tabs::run(self, id, &params) {
            return match result {
                Ok(value) => Some(value),
                Err(error) => {
                    self.toast(error, true);
                    None
                }
            };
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
                | "graph.comment.add"
                | "graph.comment.edit"
                | "graph.pin.add"
                | "graph.pin.edit"
                | "library.add"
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

        let view_before_edit = graph::view_tabs::before_edit(self, id);
        let pinned_before = crate::history::before_pinned_edit(self, &params);
        let previous_document = self.session.has_package().then_some(self.session.document_id);
        match view2d::with_background(self, id, &params, |session| cook::execute_guarded(session, id, &params)) {
            Ok(v) => {
                // A system clipboard entry enables desktop Paste events
                if matches!(id, "edit.copy" | "edit.cut")
                    && let Some(clip) = v.get("clip")
                {
                    self.system_clipboard = Some(clip.to_string());
                }

                if matches!(id, "graph.pin.add" | "library.add")
                    && let Some(materialcraft_engine::AnnotationSelection::Pin(pin)) = self.session.annotation_selection
                {
                    self.graph.pin_description_focus = Some(pin);
                    self.clear_inspection();
                    self.ui.dock.focus(docking::Panel::Properties);
                }

                if matches!(id, "file.save" | "file.saveAs" | "file.saveCopyAs") {
                    for warning in v["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                        self.toast_only(crate::i18n::tr(warning).to_owned(), false);
                    }
                }

                self.after_command(id, &params, &v, previous_document, view_before_edit);
                crate::history::after_pinned_edit(self, pinned_before);
                self.show_pattern_selection(id, &params, &v);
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

    /// Keep inspection and persisted preferences in sync after a successful command on either route.
    /// Package activation and close preserve the selected material while the same package stays active.
    pub(crate) fn sync_after_command(&mut self, id: &str, params: &Value, previous_document: Option<u64>) {
        if matches!(id, "package.activate" | "package.close") && self.session.has_package() && previous_document == Some(self.session.document_id) {
            return;
        }

        let current_document = self.session.has_package().then_some(self.session.document_id);
        self.reconcile_scene(id, params, previous_document != current_document);

        let prefs = &mut self.ui.prefs;
        match id {
            "view.3d.saveDefault" => prefs.default_view3d.clone_from(&self.session.default_view3d),
            "library.cache.configure" => prefs.library_cache = self.session.library_cache_prefs,
            "session.history" => prefs.history = self.session.history_prefs,
            "session.resources" => prefs.cook_resources = self.session.cook_resources,
            "graph.grid.size" => prefs.grid_size = self.session.grid_size,
            _ => {}
        }
    }

    pub(crate) fn reconcile_scene(&mut self, id: &str, params: &Value, document_changed: bool) {
        let override_view = match crate::view3d::material_view(self) {
            std::borrow::Cow::Owned(view) => Some(view),
            std::borrow::Cow::Borrowed(_) => None,
        };
        self.view3d.reconcile_scene(id, params, override_view.as_ref().unwrap_or(&self.session.view3d), document_changed, &mut self.pinned_properties);
    }

    pub(crate) fn after_command(
        &mut self,
        command: &str,
        params: &Value,
        result: &Value,
        previous_document: Option<u64>,
        before: Option<graph::graph_view_before_edit::GraphViewBeforeEdit>,
    ) {
        if command == "resource.attributes"
            && let Some(old) = params["resource"].as_str()
            && let Some(name) = result["name"].as_str().filter(|name| *name != old)
        {
            let document = params["document"].as_u64().unwrap_or(self.session.document_id);
            if let Some((owner, identifier)) = &mut self.inspected_resource
                && *owner == document
                && identifier == old
            {
                *identifier = name.into();
            }
            if let Some(crate::properties::PinnedProperties::Resource(owner, identifier)) = &mut self.pinned_properties
                && *owner == document
                && identifier == old
            {
                *identifier = name.into();
            }
            if let Some(crate::explorer::ExplorerTarget::Resource { document: owner, name: identifier }) = &mut self.ui.explorer.selected
                && *owner == document
                && identifier == old
            {
                *identifier = name.into();
            }
        }

        if command == "view.2d" && !self.session.view2d.information {
            self.view2d.sampler_paused = false;
        }

        if matches!(
            command,
            "graph.delete"
                | "folder.remove"
                | "edit.undo"
                | "edit.redo"
                | "edit.delete"
                | "edit.deleteRelink"
                | "edit.cut"
                | "graph.createFromSelection"
                | "graph.removeUnused"
                | "graph.port.remove"
                | "graph.rename"
                | "folder.rename"
                | "explorer.move"
                | "file.reload"
                | "file.newAtomicSample"
                | "package.close"
                | "package.closeAll"
        ) {
            let document = params["document"].as_u64().or(previous_document).unwrap_or(self.session.document_id);
            self.thumbs.retire_missing_cards(&self.session, document);
        }

        self.sync_after_command(command, params, previous_document);
        if matches!(command, "file.open" | "file.reload") {
            crate::windows::after_open(self);
        }
        graph::psd_exporter::after_history(self, command, params);

        // Embedded selection arrives later so clearing inspection must preserve pin redo
        match command {
            "graph.select" => {
                let picked = match params["ids"].as_array() {
                    Some(ids) => ids.iter().any(Value::is_u64),
                    None => params["id"].is_u64() && result["selection"].is_array(),
                };
                self.replace_inspection(picked);
            }
            "graph.annotation.select" => self.replace_inspection(self.session.annotation_selection.is_some()),
            "edit.selectAll" | "graph.selectUpstream" | "graph.selectDownstream" => self.replace_inspection(result["selected"].as_u64().is_some_and(|n| n > 0)),
            "edit.selectNone" => crate::properties::clear_breadcrumb(self),
            _ => {}
        }
        self.close_subgraph_after(command);
        if command == "graph.removeUnused" && (result["nodes"].as_u64().unwrap_or_default() > 0 || result["functionNodes"].as_u64().unwrap_or_default() > 0) {
            graph::saved_graph_view::retain_editor_nodes(self);
        }

        graph::view_tabs::after_edit(self, command, before);

        // Embedded searches return matches without changing the parent selection
        if command == "graph.find" && params.get("pattern").is_none() && params.get("function").is_none_or(|target| target["kind"] == "graph") {
            self.graph.selected_wires = Default::default();
            if self.session.selection.is_empty() {
                crate::properties::clear_breadcrumb(self);
            } else {
                self.replace_inspection(true);
            }
            if let Some(editor) = &mut self.function_editor
                && matches!(editor.target, function::FunctionTarget::Graph)
            {
                editor.selection = self.session.selection.iter().filter_map(|id| u32::try_from(id.0).ok()).collect();
                editor.selected_wires = Default::default();
            }
        }
    }

    pub(crate) fn controls_for(&mut self, node: materialcraft_engine::core::NodeId) -> &mut crate::properties::NodeControls {
        let key = (materialcraft_engine::GraphTarget::active(&self.session), node);
        self.node_controls.entry(key).or_default()
    }

    fn refresh_node_controls(&mut self, command: &str) {
        if matches!(
            command,
            "file.reload"
                | "file.open"
                | "graph.delete"
                | "folder.remove"
                | "package.close"
                | "package.closeAll"
                | "edit.delete"
                | "edit.deleteRelink"
                | "edit.cut"
                | "edit.undo"
                | "edit.redo"
        ) {
            self.parameter_gesture.clear();
            self.levels_histograms.clear();
        }

        if self.node_controls.is_empty() {
            return;
        }

        let active = materialcraft_engine::GraphTarget::active(&self.session);
        match command {
            "file.reload" | "graph.delete" | "folder.remove" => {
                // Graph indices can be reused or shifted in the affected package
                self.node_controls.retain(|(target, _), _| target.document != active.document);
            }
            "package.close" | "package.closeAll" | "file.open" => {
                self.node_controls.retain(|(target, _), _| target.get(&self.session).is_ok());
            }
            "edit.delete" | "edit.deleteRelink" | "edit.cut" | "edit.undo" | "edit.redo" => {
                let Ok(graph) = self.session.graph() else { return };

                // Check only nodes with inspector state
                let mut removed: std::collections::HashSet<_> = self.node_controls.keys().filter(|(target, _)| *target == active).copied().collect();
                for node in &graph.nodes {
                    if removed.is_empty() {
                        break;
                    }

                    removed.remove(&(active, node.id));
                }

                for key in removed {
                    self.node_controls.remove(&key);
                }
            }
            _ => {}
        }

        if self.node_controls.is_empty() {
            self.node_controls = Default::default();
        }
    }

    pub(crate) fn close_subgraph_after(&mut self, command: &str) {
        self.refresh_node_controls(command);
        crate::view3d::property_colors::refresh(self, command);
        crate::properties::refresh_pin(self, command);
        crate::view2d::refresh_pin(self, command);
        crate::view3d::refresh_pin(self, command);
        graph::view_tabs::reconcile(self, command);
        // Closing a background tab must preserve the current editor and view
        let shown = (self.session.document_id, self.session.graph);
        let tab_changed = command.starts_with("graph.tab.") && self.graph.shown_graph != Some(shown);
        self.graph.shown_graph = Some(shown);
        if command.starts_with("file.new")
            || matches!(command, "package.activate" | "package.close" | "package.closeAll")
            || tab_changed
            || matches!(command, "file.open" | "file.reload" | "graph.open" | "graph.delete" | "graph.duplicate" | "folder.remove" | "explorer.paste")
        {
            self.graph.inspected_node = None;
            self.clear_inspection();
            self.graph_parents.clear();
            crate::graph::graph_header::reset(self, command);
            self.pattern_editor = None;
            self.function_editor = None;
            self.graph.search = None;
            self.graph.selected_wires = Default::default();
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

    /// A selection command aimed at the open FX-Map graph (`pattern` names its owner) selects in that editor too, as its own
    /// clicks do, so Properties and `ui.inspect` show what an agent selected.
    pub(crate) fn show_pattern_selection(&mut self, command: &str, params: &Value, result: &Value) {
        if !matches!(command, "graph.select" | "edit.selectAll" | "edit.selectNone" | "graph.selectUpstream" | "graph.selectDownstream") {
            return;
        }

        let Some(owner) = params.get("pattern").and_then(Value::as_u64) else { return };
        let graph = params.get("graph").and_then(Value::as_u64).map_or(self.session.graph, |graph| graph as usize);
        let Some(editor) = self.pattern_editor.as_mut().filter(|editor| editor.node.0 == owner && editor.graph == graph) else { return };
        if let Some(ids) = result.get("ids").and_then(|ids| serde_json::from_value::<Vec<u32>>(ids.clone()).ok()) {
            // Clear the annotation so Properties follows the node selection
            if !ids.is_empty() {
                self.session.annotation_selection = None;
            }
            editor.selection = ids;
        }
    }

    /// Ends any Explorer inspection: Properties follows the selection again
    pub(crate) fn clear_inspection(&mut self) {
        self.inspected_graph = None;
        self.inspected_folder = None;
        self.inspected_resource = None;
        self.inspected_package = None;
        self.seen_selection = Vec::new();
        self.seen_editor = None;
    }

    /// A new selection chooses its own history unless Properties is still pinned.
    /// Idle cleanup must preserve Redo after Undo released a pin.
    pub(crate) fn replace_inspection(&mut self, picked: bool) {
        crate::properties::clear_breadcrumb(self);
        self.clear_inspection();
        if picked && self.pinned_properties.is_none() {
            self.pinned_history = None;
        }
    }

    /// Record existing selections so a pick earlier in this poll does not end the new inspection.
    pub(crate) fn begin_inspection(&mut self) {
        self.replace_inspection(true);
        self.seen_selection.clone_from(&self.session.selection);
        self.seen_editor = self.embedded_selection().map(|(key, selection)| (key, selection.to_vec()));
    }

    /// The selection of the embedded editor in use, with which editor it is, as an FX-Map or a function parameter editor
    /// keeps it apart from the material's.
    fn embedded_selection(&self) -> Option<(EmbeddedEditorKey, &[u32])> {
        match graph::editor_target::EditorTarget::resolve(self) {
            graph::editor_target::EditorTarget::Pattern => {
                self.pattern_editor.as_ref().map(|editor| (EmbeddedEditorKey::Pattern(editor.node, editor.graph), editor.selection.as_slice()))
            }
            graph::editor_target::EditorTarget::Function => self
                .function_editor
                .as_ref()
                .filter(|editor| editor.target != function::FunctionTarget::Graph)
                .map(|editor| (EmbeddedEditorKey::Function(editor.node, editor.graph, editor.target.clone()), editor.selection.as_slice())),
            graph::editor_target::EditorTarget::Material => None,
        }
    }

    /// Selecting nodes, in the material or in an embedded editor, by the canvas or a command, shows them in Properties
    /// instead of an inspected graph, folder, resource or package
    fn end_inspection_on_selection(&mut self) {
        if self.inspected_graph.is_none() && self.inspected_folder.is_none() && self.inspected_resource.is_none() && self.inspected_package.is_none() {
            self.clear_inspection();
            return;
        }

        if !self.session.selection.is_empty() && self.session.selection != self.seen_selection {
            self.replace_inspection(true);
            return;
        }

        // Clearing a selection lets a later pick of the same nodes end the inspection
        if self.session.selection.is_empty() {
            self.seen_selection = Vec::new();
        }

        let previous = self.seen_editor.as_ref().map(|(key, selection)| (key, selection.as_slice()));
        match self.embedded_selection() {
            Some((key, selection)) if !selection.is_empty() => {
                if previous != Some((&key, selection)) {
                    self.replace_inspection(true);
                }
            }
            _ => self.seen_editor = None,
        }
    }

    pub(crate) fn reconcile_editors(&mut self) {
        crate::properties::clear_stale_breadcrumb(self);
        if self
            .inspected_folder
            .as_ref()
            .is_some_and(|(document, path)| !self.session.package(*document).is_ok_and(|package| package.folder_paths().contains(path)))
        {
            self.inspected_folder = None;
        }

        if self.inspected_package.is_some_and(|document| self.session.package(document).is_err()) {
            self.inspected_package = None;
        }

        if self.inspected_resource.as_ref().is_some_and(|(document, name)| !self.session.package(*document).is_ok_and(|pkg| pkg.resource(name).is_some())) {
            self.inspected_resource = None;
        }

        if let Some(row @ crate::explorer::ExplorerTarget::Resource { .. }) = &self.ui.explorer.selected
            && !crate::explorer::exists(self, row)
        {
            self.ui.explorer.selected = None;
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
        self.toasts.push(Toast { text, error });
    }
}

impl eframe::App for MaterialCraftApp {
    fn auto_save_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs(if cfg!(target_arch = "wasm32") { 5 } else { 30 })
    }

    /// eframe's periodic and final save: the settings document takes the app's `UiState`. The window geometry stays
    /// eframe's own.
    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        if self.account_package() {
            return;
        }
        if self.settings.get() != &self.ui {
            self.settings.update(|saved| saved.clone_from(&self.ui));
        }
        if let Err(error) = self.settings.flush() {
            log::warn!("could not save the settings: {error}");
        }
    }

    fn persist_egui_memory(&self) -> bool {
        !self.account_package()
    }

    /// The one exit path macOS has: its quit ends the process before `run_native` returns.
    fn on_exit(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.recover_display_loss();

        if let Some(at_exit) = self.at_exit.take() {
            at_exit();
        }
    }

    /// Once per frame, before its passes: hands the runtime the app's root env, command states, overrides, catalog
    /// and Host, and takes the commands fired since the last frame for `step` to run.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // eframe checks for a close event before painting and while the window is occluded
        #[cfg(not(target_arch = "wasm32"))]
        if self.recover_display_loss() {
            raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
            return;
        }

        let navigation = crate::toolbar::navigation(ctx, raw);
        crate::graph::toolbar::variables_shortcut(self, ctx, raw);
        crate::explorer::route_row_keys(self, ctx, raw);
        crate::canvas_navigation::route(self, ctx, raw);
        crate::menus::release_submenu_hover(ctx, raw);
        craft_ui::shell::embed::before_input(ctx, |output| {
            self.fired.extend(output.fired);
            let mut states = std::mem::take(&mut self.command_states);
            commands::states(self, ctx, &mut states);
            self.command_states = states;
            let mut root = appearance::root_env(&self.ui.prefs);
            #[cfg(not(target_arch = "wasm32"))]
            crate::updates_ui::layout::prepare(&mut root, self);
            root.values.set(navigation);
            root.values.set(crate::toolbar::ButtonHeld::from_input(ctx, raw));
            let mut input = craft_ui::runtime::frame::FrameInput::new(root);
            input.commands =
                craft_ui::runtime::commands::CommandInput::new().states(&self.command_states).overrides(self.overrides.clone()).catalog(self.catalog.clone());
            input.host = Some(self.host.clone());
            input
        });

        // Give the runtime AppKit's key equivalents before egui takes the frame's input
        #[cfg(any(target_os = "macos", test))]
        if let Some(native) = &mut self.native_menu {
            native.poll(ctx);
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.recover_display_loss() {
            return;
        }

        crate::toolbar::ButtonHeld::repaint_when_due(ctx);
        self.step(ctx);
        craft_ui::shell::embed::logic(ctx, || crate::unsaved::close_requested(self));
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.recover_display_loss() {
            return;
        }

        #[cfg(not(target_arch = "wasm32"))]
        craft_ui::shell::embed::before_ui(ui.ctx(), frame);
        self.draw(ui);
        self.ui_gesture_active = ui.ctx().input(|i| i.pointer.any_down());
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(panels) = &mut self.file_panels {
            craft_ui::shell::WindowDialogs::of(ui.ctx(), &craft_ui::runtime::env::WindowKey::main()).with(|dialogs| panels.pump_with(dialogs, Some(&*frame)));
        }
        #[cfg(target_arch = "wasm32")]
        let _ = frame;
    }
}

impl MaterialCraftApp {
    /// Per-frame logic before drawing, once per frame (eframe's `logic`, never a second pass): the control channel,
    /// picks and jobs, cooking, autosave, the fired commands, the clipboard and the notices.
    pub fn step(&mut self, ctx: &egui::Context) {
        self.pointer_press.restore_modifiers(ctx);
        i18n::set_language(&self.ui.prefs.language);
        let lang = i18n::lang();
        if self.host.lang() != lang {
            self.host = Arc::new(self.host.with_lang(lang));
        }

        let now = ctx.input(|i| i.time);
        let dt = (now - self.last_time) as f32;
        if dt > 0.0 {
            const SAMPLE_WEIGHT: f32 = 0.1;
            self.fps = self.fps * (1.0 - SAMPLE_WEIGHT) + (1.0 / dt) * SAMPLE_WEIGHT;
        }

        self.last_time = now;

        #[cfg(not(target_arch = "wasm32"))]
        view3d::collect_builds(self);
        control::poll(self, ctx);
        control_hooks::step(self, ctx);
        crate::native_dialogs::poll(self);
        #[cfg(not(target_arch = "wasm32"))]
        {
            view3d::poll_render(self, ctx);
            crate::export::poll(self);
            if self.material_export.waiting() {
                ctx.request_repaint_after(crate::export::RETRY_AFTER);
            }

            if self.material_export.quit_after_export && !self.material_export.busy() {
                self.material_export.quit_after_export = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }

        crate::edit_commit::step_pending_text(self);
        #[cfg(not(target_arch = "wasm32"))]
        if self.viewport_gpu_available() {
            // The pipelines compile only once the 3D view may draw on the GPU
            self.view3d.warm_up_gpu();
        } else {
            self.view3d.release_gpu();
        }
        cook::drive(self, ctx);
        view2d::remember_initial_image(self);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let now = std::time::Instant::now();
            crate::autosave::tick(self, now);
            if let Some(due) = self.autosave.deadline(now) {
                ctx.request_repaint_after(due.saturating_duration_since(now));
            }
            crate::updates_ui::tick(self, ctx);
        }

        self.thumbs.configure_cache(ctx, self.ui.prefs.library_cache, self.session.library_cache_clear_epoch);
        let busy = self.cooker.busy() || (self.session.dirty && !self.cooker.suspended);
        if let Some(error) = self.thumbs.frame(ctx, busy) {
            self.toast(error, true);
        }

        // Rebuild the command catalog when the installed library changes
        if self.catalog.generation() != self.session.library_generation() {
            self.catalog = commands::catalog(craft_ui::runtime::windows::os_of(ctx), &self.session.library_entries(), self.session.library_generation());
        }

        let fired = std::mem::take(&mut self.fired);
        commands::run_fired(self, ctx, &fired);

        // Keep injected input scoped until its deferred commands have run
        if self.agent_input && craft_ui::runtime::windows::WindowHost::of(ctx).injected_idle() {
            self.agent_input = false;
        }

        #[cfg(any(target_os = "macos", test))]
        crate::native_menu::clicks(self, ctx);
        let modality = crate::shell::modality::Modality::capture(self, ctx);
        commands::menu_bar(self, modality);

        self.end_inspection_on_selection();
        self.reconcile_editors();
        graph::view_tabs::release_hidden_previews(self);
        graph::view_export::cancel_if_unavailable(self);
        self.publish_clipboard(ctx);
        for toast in std::mem::take(&mut self.toasts) {
            let tone = if toast.error { craft_theme::variant::Tone::Bad } else { craft_theme::variant::Tone::Neutral };
            self.notices.post(ctx, &craft_ui::notices::PostedNotice::new(toast.text).tone(tone), &[]);
        }

        // The close guard in embed::logic allows the confirmed quit
        if self.quit_confirmed && !ctx.input(|input| input.viewport().close_requested()) {
            craft_ui::runtime::windows::WindowHost::of(ctx).act(egui::ViewportId::ROOT, craft_ui::runtime::windows::WindowAction::Close);
        }
    }

    /// Hand what Copy or Cut put on the clipboard to the system clipboard. Runs in `step` only: a measuring pass
    /// writes nothing, so an offer from a pass could be lost.
    fn publish_clipboard(&mut self, ctx: &egui::Context) {
        if let Some(text) = self.system_clipboard.take() {
            let item = craft_ui::runtime::commands::ClipItem::Text(text.into());
            if let Err(error) = craft_ui::runtime::commands::ClipboardHandle::of(ctx).offer(&[item]) {
                log::warn!("could not copy to the system clipboard: {error:?}");
            }
        }
    }

    /// Draw the whole window into `ui`, once per pass: the title bar with the menus, the dock, the status
    /// bar and the app's windows, under the drop veil. Files dropped in this pass are opened in this pass.
    pub fn draw(&mut self, ui: &mut egui::Ui) {
        use craft_ui::contract::ShowContainer as _;

        appearance::graphite::sync_text_cursor(ui);
        crate::annotation::activate(self, crate::annotation::target(self));
        let t0 = now_ms();
        let system_frame = matches!(craft_ui::runtime::windows::WindowHost::of(ui.ctx()).frame(), craft_ui::shell::Frame::Native);
        #[cfg(any(target_os = "macos", test))]
        let in_window = self.native_menu.is_none();
        #[cfg(not(any(target_os = "macos", test)))]
        let in_window = true;

        // A drop is judged when it arrives: egui reports it in this pass only, its files can come passes later
        if ui.ctx().input(|i| !i.raw.dropped_files.is_empty()) {
            self.drop_refused = crate::shell::modality::Modality::capture(self, ui.ctx()).is_blocked();
        }
        let window = ui.max_rect();
        let dialogs = craft_ui::shell::WindowDialogs::of(ui.ctx(), &craft_ui::runtime::env::WindowKey::main());
        let alert = dialogs.with(|host| host.is_open::<craft_ui::dialog::HostedAlert>());
        #[cfg(not(target_arch = "wasm32"))]
        let update = crate::updates_ui::layout::active(self);
        #[cfg(target_arch = "wasm32")]
        let update = false;
        #[cfg(not(target_arch = "wasm32"))]
        let deferred = std::cell::Cell::new(None);
        let shell = craft_ui::shell::AppShell::new(craft_ui::runtime::env::WindowKey::main())
            // The bars read session state that has no version of its own, so they run every pass
            .title_bar_if(
                !system_frame || in_window,
                |app: &MaterialCraftApp| Some(app.menu.revision().count),
                |ui, _, app| {
                    title_bar(ui, in_window.then_some(&app.menu));
                },
            )
            .status(true, |_: &MaterialCraftApp| None, |ui, cx, app: &mut MaterialCraftApp| toolbar::status_bar(app, ui, cx))
            .body(|ui, _, app: &mut MaterialCraftApp| {
                docking::show(app, ui);
                #[cfg(not(target_arch = "wasm32"))]
                if update {
                    deferred.set(crate::updates_ui::layout::defer(ui, &dialogs));
                }
            });
        #[cfg(not(target_arch = "wasm32"))]
        if update {
            crate::updates_ui::layout::show(ui, &dialogs, |ui| {
                shell.show(ui, self);
                deferred.take()
            });
        } else {
            shell.show(ui, self);
        }
        #[cfg(target_arch = "wasm32")]
        shell.show(ui, self);
        if alert || update {
            let layers = ui.ctx().viewport(|v| v.this_pass.widgets.layer_ids().filter(|layer| layer.order == egui::Order::Foreground).collect::<Vec<_>>());
            for layer in layers {
                appearance::dialog::prompt_band(ui, layer);
            }
        }
        windows::show(self, ui);

        // The last window wins drop priority so the veil follows the shell
        let veil = craft_ui::popover::DropVeil::new(i18n::tr("Drop files to open")).show_at(ui, window, |_, _| ());
        #[cfg(any(target_os = "macos", test))]
        crate::native_menu::sync(self, ui.ctx());
        if let Some(files) = veil.output.dropped
            && !std::mem::take(&mut self.drop_refused)
            && !crate::shell::modality::Modality::capture(self, ui.ctx()).is_blocked()
        {
            web_files::dropped(self, &files);
        }
        self.thumbs.finish_node_frame(ui.ctx());
        toolbar::finish(ui);
        control::ui_pass(self, ui.ctx());
        control_hooks::after_draw(self);
        crate::edit_commit::pending_text_drawn(self, ui.ctx());
        let dt = (now_ms() - t0) as f32;
        self.ui_ms = if self.ui_ms == 0.0 { dt } else { self.ui_ms * 0.9 + dt * 0.1 };
    }
}

/// The app icon the title bar's mark shows (the window and update dialogs use the same file).
const ICON_PNG: &[u8] = include_bytes!("../../../assets/app-icon/hicolor/128x128/apps/ai.storyteller.materialcraft.png");

/// Whether `text` is a mouse press. Only keys run a command from `shortcut_overrides`; `prefs.pointer_shortcuts` holds
/// the mouse presses.
pub(crate) fn is_click(text: &str) -> bool {
    craft_keymap::Binding::parse(text).is_ok_and(|binding| binding.trigger.is_click())
}

/// Removes mouse presses from the `overrides` of a settings file. A command left without a text gets its default keys
/// back.
fn drop_clicks(overrides: &mut craft_keymap::Overrides) {
    let entries: Vec<_> =
        overrides.iter().filter(|(_, texts)| texts.iter().any(|text| is_click(text))).map(|(key, texts)| (key.to_owned(), texts.to_vec())).collect();
    for (key, mut texts) in entries {
        texts.retain(|text| !is_click(text));
        if texts.is_empty() {
            overrides.remove(&key);
        } else {
            overrides.insert(key, texts);
        }
    }
}

/// The icon's pixels; one transparent pixel if it can't be decoded, which a test rules out.
fn icon_image() -> egui::ColorImage {
    match image::load_from_memory(ICON_PNG) {
        Ok(icon) => {
            let icon = icon.to_rgba8();
            egui::ColorImage::from_rgba_unmultiplied([icon.width() as usize, icon.height() as usize], icon.as_raw())
        }
        Err(_) => egui::ColorImage::filled([1, 1], egui::Color32::TRANSPARENT),
    }
}

/// Center the product name on the whole window, letting the title bar reserve
/// the menus and caption controls and elide the name in a narrow window.
fn title_bar(ui: &mut egui::Ui, menu: Option<&craft_tracked::Tracked<craft_menu::MenuBar>>) {
    use craft_ui::contract::Show as _;
    let name = crate::os_window::name_for(crate::os_window::identity());
    let output = craft_ui::shell::TitleBar::new().title_when_native().show_titled(
        ui,
        craft_ui::shell::Title::new(name),
        |ui, _| {
            let _ = craft_ui::display::Picture::new(name, 0, icon_image).show(ui);
            if let Some(menu) = menu {
                craft_menu::MenuBarUi::new(menu).show(ui);
            }
        },
        |_, _| {},
    );
    if output.close_requested {
        craft_ui::runtime::windows::WindowHost::of(ui.ctx()).act(egui::ViewportId::ROOT, craft_ui::runtime::windows::WindowAction::Close);
    }
}

/// The installed macOS menu bar, or, when AppKit refused it, the minimal app menu from `fallback`: winit's default menu
/// would otherwise stay, and its Quit (⌘Q) ends the process without the unsaved-changes check.
#[cfg(any(target_os = "macos", test))]
fn menu_or_quit_fallback<M, E: std::fmt::Display>(installed: Option<M>, fallback: impl FnOnce() -> Result<(), E>) -> Option<M> {
    if installed.is_none()
        && let Err(error) = fallback()
    {
        log::warn!("could not install the app menu: {error}");
    }
    installed
}

#[cfg(test)]
#[path = "material_craft_app.exit_hook_test.rs"]
mod exit_hook_tests;

#[cfg(test)]
#[path = "material_craft_app.test.rs"]
mod tests;

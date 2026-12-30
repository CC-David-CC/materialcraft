//! MaterialCraft desktop app
//! Usage: `materialcraft [package.mcraft] [--control <port>] [--empty] [--version]`
//!
//! A Nightly build self-isolates into `craft_nightly::canonical_profile_root("materialcraft")`
//! on direct launch, and also accepts ArtCraft Launcher's protocol:
//! `materialcraft --launch-profile nightly-v1 --profile-root <abs> -- [files…]`, answering
//! `… --version` before any profile, window or logging work.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(test)]
mod build_channel;
mod build_flavor;
mod control_server;
mod launch_profile;
mod nightly_session;
mod process_identity;
mod profile_root;
mod start_failure;

use materialcraft_engine::Session;
use materialcraft_ui_egui::MaterialCraftApp;
use materialcraft_ui_egui::os_window;

/// The window's size when it opens, in points.
const DEFAULT_SIZE: [f32; 2] = [1600.0, 960.0];
/// The smallest size the window can be resized to, in points.
const MIN_SIZE: [f32; 2] = [960.0, 600.0];

const ICON_PNG: &[u8] = include_bytes!("../../../assets/app-icon/hicolor/256x256/apps/ai.storyteller.materialcraft.png");
const ICON_NIGHTLY_PNG: &[u8] = include_bytes!("../../../assets/app-icon/materialcraft-nightly.png");

/// The version this build names itself with (the Launcher's feed identity for a Nightly).
const BUILT_VERSION: &str = env!("MATERIALCRAFT_BUILT_VERSION");
/// The commit this build was made from, empty when the build could not tell.
const BUILD_SHA: &str = env!("MATERIALCRAFT_BUILD_SHA");

fn version() -> String {
    let date = env!("MATERIALCRAFT_BUILD_DATE");
    let short = BUILD_SHA.get(..7).unwrap_or(BUILD_SHA);
    // A Nightly answers with its exact feed identity and channel, as the Launcher expects.
    if build_flavor::COMPILED == build_flavor::BuildFlavor::NightlyV1 {
        return format!("MaterialCraft {}", build_flavor::version(build_flavor::COMPILED, BUILT_VERSION));
    }
    match (short.is_empty(), date.is_empty()) {
        (true, true) => format!("MaterialCraft {BUILT_VERSION}"),
        (true, false) => format!("MaterialCraft {BUILT_VERSION} ({date})"),
        _ => format!("MaterialCraft {BUILT_VERSION} ({short} {date})"),
    }
}

struct Args {
    file: Option<String>,
    control: Option<u16>,
}

fn parse_args(argv: &[std::ffi::OsString]) -> Result<Option<Args>, String> {
    let mut args = Args { file: None, control: None };
    let argv: Vec<String> = argv.iter().map(|arg| arg.to_string_lossy().into_owned()).collect();
    let mut it = argv.into_iter();
    let mut files_only = false;
    while let Some(a) = it.next() {
        if files_only {
            // A repeated delimiter is still a separator, never a file named `--`.
            if a == "--" {
                continue;
            }
            if args.file.is_none() {
                args.file = Some(a);
            }
            continue;
        }
        match a.as_str() {
            // Everything after the Launcher's `--` is a file, even when it looks like a flag.
            "--" => files_only = true,
            "--version" | "-V" => {
                println!("{}", version());
                return Ok(None);
            }
            "--help" | "-h" => {
                print_usage();
                return Ok(None);
            }
            "--control" => {
                let p = it.next().ok_or("--control needs a port")?;
                args.control = Some(p.parse().map_err(|_| format!("invalid port `{p}`"))?);
            }
            // Kept for scripts written before empty startup became the default
            "--empty" => {}
            f if !f.starts_with('-') => args.file = Some(f.to_string()),
            other => return Err(format!("unknown option `{other}`")),
        }
    }
    if launch_profile::current().is_nightly() && args.control.is_some() {
        return Err("MaterialCraft Nightly does not open the automation control server".into());
    }
    Ok(Some(args))
}

fn initial_session(args: &Args) -> Session {
    let mut s = materialcraft_engine::new_session();
    if let Some(f) = &args.file {
        match materialcraft_engine::file_cmds::open_file(&mut s, f).map_err(|e| e.to_string()) {
            Ok(()) => {}
            Err(e) => eprintln!("materialcraft: could not open {f}: {e}"),
        }
    }
    s
}

fn icon() -> Option<egui::IconData> {
    let macos = cfg!(target_os = "macos");
    let executable = if macos { std::env::current_exe().ok() } else { None };
    window_icon(macos, executable.as_deref(), launch_profile::current().is_nightly())
}

fn window_icon(macos: bool, executable: Option<&std::path::Path>, nightly: bool) -> Option<egui::IconData> {
    // An explicit empty icon tells eframe to keep the bundle's ICNS instead of installing its fallback
    if macos && executable.is_some_and(in_app_bundle) {
        return Some(egui::IconData::default());
    }

    let bytes = if nightly { ICON_NIGHTLY_PNG } else { ICON_PNG };
    let tile = image::load_from_memory(bytes).ok()?.into_rgba8();
    let image = if macos {
        // Match the 824/1024 tile in packaging/icons.sh for standalone launches
        let side = tile.width();
        let inset = side * 100 / 1024;
        let inner = side - inset * 2;
        let scaled = image::imageops::resize(&tile, inner, inner, image::imageops::FilterType::Lanczos3);
        let mut canvas = image::RgbaImage::new(side, side);
        image::imageops::replace(&mut canvas, &scaled, inset.into(), inset.into());
        canvas
    } else {
        tile
    };
    let (width, height) = image.dimensions();
    Some(egui::IconData { rgba: image.into_raw(), width, height })
}

fn in_app_bundle(executable: &std::path::Path) -> bool {
    let Some(directory) = executable.parent() else { return false };
    directory.ends_with("Contents/MacOS")
        && directory.ancestors().nth(2).and_then(std::path::Path::extension).is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
}

/// A scripted run (`--control` or `MATERIALCRAFT_NO_PREFS`) gets no update prompt over the window it drives
fn checks_for_updates_at_start(control: Option<u16>, throwaway_prefs: bool) -> bool {
    control.is_none() && !throwaway_prefs
}

fn initialize_nightly_process_identity() -> Result<(), process_identity::IdentityError> {
    process_identity::initialize(build_flavor::COMPILED == build_flavor::BuildFlavor::NightlyV1, os_window::id_for(os_window::LaunchIdentity::NightlyV1))
}

/// Whether a refusal may also open a native message box. Standard error always carries the reason;
/// this only adds a box where one renders without the app's event loop. Never on macOS: rfd's alert
/// there needs the AppKit run loop this start has not reached, so a refused nightly launch hung in
/// an invisible modal instead of exiting (GridCraft Mac smoke, 2026-11-26).
fn refusal_dialog(flavor: build_flavor::BuildFlavor, desktop_session: bool, macos: bool) -> bool {
    build_flavor::needs_native_error(flavor, desktop_session) && !macos
}

fn report_launch_profile_error(error: &str) {
    eprintln!("MaterialCraft launch profile: {error}");
    let desktop_session = cfg!(windows)
        || cfg!(target_os = "macos")
        || (cfg!(target_os = "linux") && ["DISPLAY", "WAYLAND_DISPLAY"].into_iter().any(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty())));
    if refusal_dialog(build_flavor::COMPILED, desktop_session, cfg!(target_os = "macos")) {
        if let Err(error) = initialize_nightly_process_identity() {
            eprintln!("MaterialCraft launch profile: {error}");
            return;
        }
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        let _ = rfd::MessageDialog::new()
            .set_title("MaterialCraft Nightly")
            .set_description(error)
            .set_level(rfd::MessageLevel::Error)
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
}

/// The usage text a plain `--help`/`-h` prints, before anything needs a profile.
fn print_usage() {
    println!("{}\n\nUsage: materialcraft [package.mcraft] [--control <port>] [--empty]", version());
}

/// A bare help query, which the Linux launchers pass through without a profile, exactly as the
/// version query above is answered: help is not a file name and needs no data folder.
fn early_help_query(argv: &[std::ffi::OsString]) -> bool {
    matches!(argv, [only] if matches!(only.to_str(), Some("--help" | "-h")))
}

/// Preserves the Launcher's `--` separator when forwarding arguments to `parse_args`.
fn forwarded_args(launch: &launch_profile::Launch) -> Vec<std::ffi::OsString> {
    launch.passthrough_args_with_launcher_separator()
}

/// Select the immutable launch profile before any startup service or side effect.
fn prepare_launch() -> Option<Vec<std::ffi::OsString>> {
    // The launch profile is decided before logging, updates, fonts or saved state.
    let argv: Vec<_> = std::env::args_os().skip(1).collect();
    if build_flavor::COMPILED == build_flavor::BuildFlavor::NightlyV1 && build_flavor::version_query(&argv) {
        println!("{}", version());
        return None;
    }
    if early_help_query(&argv) {
        print_usage();
        return None;
    }
    let early = launch_profile::prepare_launch(build_flavor::COMPILED, argv).unwrap_or_else(|error| {
        report_launch_profile_error(&error.to_string());
        std::process::exit(2)
    });
    if early.is_version_query() {
        println!("{}", version());
        return None;
    }
    if let Err(error) = initialize_nightly_process_identity() {
        report_launch_profile_error(&error.to_string());
        std::process::exit(2);
    }
    let identity = if early.profile.is_nightly() { os_window::LaunchIdentity::NightlyV1 } else { os_window::LaunchIdentity::Stable };
    if let Err(error) = os_window::select_identity(identity).and_then(|()| match early.profile.root() {
        Some(root) => materialcraft_ui_egui::data_root::install(root.to_path_buf()),
        None => Ok(()),
    }) {
        report_launch_profile_error(&error);
        std::process::exit(2);
    }

    Some(forwarded_args(&early))
}

/// Where this launch keeps its window layout and settings: the private profile for a Nightly,
/// eframe's own folder (or the scripted throwaway file) for stable.
fn persistence_path() -> Option<std::path::PathBuf> {
    if launch_profile::current().is_nightly() {
        return materialcraft_ui_egui::data_root::sub("app.ron");
    }
    std::env::var_os("MATERIALCRAFT_NO_PREFS")
        .map(|_| std::env::temp_dir().join(format!("materialcraft-noprefs-{}.ron", std::process::id())))
        .or_else(|| std::env::var_os("MATERIALCRAFT_DATA_DIR").filter(|v| !v.is_empty()).map(|dir| std::path::PathBuf::from(dir).join("app.ron")))
}

/// Where this launch keeps its settings document, by the same rules as [`persistence_path`]: the private profile for
/// a Nightly, memory for a scripted run, the redirected data folder, else the platform's settings folder.
fn settings_location() -> craft_settings::Location {
    use craft_settings::Location;
    if launch_profile::current().is_nightly() {
        return materialcraft_ui_egui::data_root::sub("settings").map_or(Location::Memory, Location::Dir);
    }
    if std::env::var_os("MATERIALCRAFT_NO_PREFS").is_some() {
        return Location::Memory;
    }
    std::env::var_os("MATERIALCRAFT_DATA_DIR")
        .filter(|v| !v.is_empty())
        .map_or(Location::Auto, |dir| Location::Dir(std::path::PathBuf::from(dir).join("settings")))
}

/// Agents in the open window: while agents may use MaterialCraft (with the suite's `AI-MCP` flag the
/// ArtCraft Launcher's switch, Settings › AI agents; without it Edit › Preferences › AI Agents › Let AI agents use this window),
/// the agent link serves the control channel for `materialcraft-cli mcp` and publishes
/// `agent-connection.json` in the settings folder `dir` (`materialcraft_ui_egui::agents`), with the
/// agent settings Edit › Preferences › AI Agents saves there. `--control` manages its own server for
/// the whole run instead.
fn agents(ctx: &egui::Context, dir: Option<std::path::PathBuf>, control: Option<u16>) -> materialcraft_ui_egui::agents::Agents {
    use materialcraft_automation::agents::{LAUNCHER_APP_ID, read_settings, write_settings};
    // A file a crashed (or, on macOS, quit) launch left behind names a port nothing serves.
    if let Some(dir) = &dir {
        craft_control::agents::remove_stale_connection(dir);
    }
    let wake = ctx.clone();
    let switch = craft_control::agents::AgentSwitch::watch(LAUNCHER_APP_ID, move || wake.request_repaint());
    let settings = dir.as_deref().map(read_settings).unwrap_or_default();
    let save_dir = dir.clone();
    let save: materialcraft_ui_egui::agents::SaveFn = Box::new(move |settings| match &save_dir {
        Some(dir) => write_settings(dir, settings),
        None => Err("MaterialCraft has no settings folder, so the agent settings can't be saved".into()),
    });
    let agents = materialcraft_ui_egui::agents::Agents::new(dir, version(), switch, settings, save);
    match control {
        Some(port) => agents.launched_with_control(port),
        None => agents,
    }
}

fn main() {
    let Some(arguments) = prepare_launch() else { return };

    let nightly = launch_profile::current().is_nightly();

    // On Windows the updater restarts this binary with `--finish-update`
    #[cfg(windows)]
    if !nightly && let Some(result) = craft_update::self_update::finish(&materialcraft_ui_egui::UPDATE_APP, &std::env::args_os().skip(1).collect::<Vec<_>>()) {
        std::process::exit(i32::from(result.is_err()));
    }

    // Launch preparation already consumed the Launcher protocol's arguments
    let args = match parse_args(&arguments) {
        Ok(Some(parsed)) => parsed,
        Ok(None) => return,
        Err(error) => {
            eprintln!("materialcraft: {error}");
            std::process::exit(2);
        }
    };

    let previous_panic_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        eprintln!("materialcraft: internal error: {info}");
        previous_panic_hook(info);
    }));

    use craft_window::policy;
    let window_frame = policy::decide_for(craft_window::Prefix::new("MATERIALCRAFT"), policy::Backend::from_env(), policy::TitleBarPref::Integrated);
    let mut viewport = policy::apply(
        egui::ViewportBuilder::default().with_title(os_window::name_for(os_window::identity())).with_inner_size(DEFAULT_SIZE).with_min_inner_size(MIN_SIZE),
        &window_frame.frame,
    );

    // Keep the stable layout under its existing app ID
    // Give Nightly its own dock, compositor and taskbar identity
    if nightly {
        viewport = viewport.with_app_id(os_window::app_id());
    }
    if let Some(icon) = icon() {
        viewport = viewport.with_icon(icon);
    }

    // Scripted runs with MATERIALCRAFT_NO_PREFS use temporary settings and layout files
    let persistence_path = persistence_path();

    // Look up legacy eframe settings by the old window name
    let legacy_settings = persistence_path.clone().or_else(|| eframe::storage_dir(os_window::name_for(os_window::identity())).map(|dir| dir.join("app.ron")));
    let start = materialcraft_ui_egui::StartOptions { frame: Some(window_frame), settings: settings_location(), legacy_settings };
    let settings = start.open_settings();
    let worker_error = settings.get().prefs.cook_resources.start_workers().err();
    let session = initial_session(&args);
    let control = args.control;

    // Redirecting MATERIALCRAFT_DATA_DIR still permits update checks and persistent settings
    let throwaway_prefs = std::env::var_os("MATERIALCRAFT_NO_PREFS").is_some();
    let startup_update_check = !nightly && checks_for_updates_at_start(control, throwaway_prefs);

    // Only a regular stable run uses the Launcher's agent setting
    let agents_dir = (!nightly && !throwaway_prefs).then(materialcraft_automation::agents::settings_dir);
    let mut options = eframe::NativeOptions { viewport, renderer: eframe::Renderer::Wgpu, persistence_path, ..Default::default() };

    // The material worker shares the presentation device and its buffer limits
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        #[cfg(windows)]
        materialcraft_ui_egui::configure_windows_dxc(&mut setup.instance_descriptor);
        let original = setup.device_descriptor.clone();
        setup.device_descriptor = std::sync::Arc::new(move |adapter| {
            let mut descriptor = original(adapter);
            materialcraft_ui_egui::configure_material_device(&mut descriptor, adapter);
            descriptor
        });
    }

    // Start the Nightly health record after claiming the primary instance
    // Keep document names, paths and diagnostic payloads out of this record
    let (nightly_session, session_health_warning) =
        match nightly_session::Session::begin_with_health(launch_profile::current().root(), BUILT_VERSION, (!BUILD_SHA.is_empty()).then_some(BUILD_SHA)) {
            Ok(state) => state,
            Err(error) => {
                log::warn!("Nightly session health is unavailable: {error}");
                (None, true)
            }
        };
    let previous_nightly_unclean = nightly_session.as_ref().is_some_and(nightly_session::Session::previous_unclean);
    let shared_session: nightly_session::Shared = std::sync::Arc::new(std::sync::Mutex::new(nightly_session));

    // Retain the prior interruption record until the app posts its notice
    let unclean_notice_shown = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let exit_session = shared_session.clone();
    let exit_notice = unclean_notice_shown.clone();

    let run_result = eframe::run_native(
        os_window::name_for(os_window::identity()),
        options,
        Box::new(move |cc| {
            #[cfg(windows)]
            if let Some(window) = cc.winit_window().filter(|window| !window.is_decorated()) {
                use winit::platform::windows::{CornerPreference, WindowExtWindows as _};

                // Keep Windows from clipping the square corners of the integrated title bar.
                window.set_corner_preference(CornerPreference::DoNotRound);
                if cc.wgpu_render_state.as_ref().is_some_and(|state| state.adapter.get_info().backend == eframe::wgpu::Backend::Dx12) {
                    // DXGI stretches the surface over the extra pixel from the undecorated shadow.
                    window.set_undecorated_shadow(false);
                }
            }
            let mut app = MaterialCraftApp::with_settings(cc, session, start.frame, settings);
            if let Some(error) = worker_error {
                log::warn!("Could not set the CPU worker limit: {error}");
                app.toast(materialcraft_ui_egui::i18n::tr("Could not apply the CPU worker limit. Using the available worker pool."), true);
            }
            app.build_version = BUILT_VERSION.to_owned();
            app.build_commit = BUILD_SHA.to_owned();

            // AppKit can terminate the process before run_native returns
            let hook_session = exit_session.clone();
            let hook_notice = exit_notice.clone();
            app.at_exit = Some(Box::new(move || {
                nightly_session::finish_once(&hook_session, hook_notice.load(std::sync::atomic::Ordering::Relaxed));
            }));

            app.set_startup_update_check(startup_update_check);
            if let Some((requests, listening)) = control.and_then(|port| control_server::start(port, cc.egui_ctx.clone())) {
                app.control = Some(craft_automation::ControlChannel::new(requests));
                app.control_listener = Some(listening);
            }
            if let Some(dir) = agents_dir {
                app.agents = Some(agents(&cc.egui_ctx, dir, control));
            }
            if previous_nightly_unclean || session_health_warning {
                let message = if previous_nightly_unclean {
                    "The previous MaterialCraft Nightly session did not finish normally. You can report a problem from About. No diagnostics have been sent."
                } else {
                    "MaterialCraft Nightly could not record session health in its private profile. You can still edit, but abnormal-exit detection is unavailable."
                };
                app.toast(message, false);
                exit_notice.store(previous_nightly_unclean, std::sync::atomic::Ordering::Relaxed);
            }

            Ok(Box::new(app.with_display_loss_recovery(|message| {
                let _ = rfd::MessageDialog::new().set_title("MaterialCraft").set_description(message).set_level(rfd::MessageLevel::Error).show();
            })))
        }),
    );

    // A handled startup failure can return without creating a window or calling the exit hook
    nightly_session::finish_once(&shared_session, unclean_notice_shown.load(std::sync::atomic::Ordering::Relaxed));
    if let Err(error) = run_result {
        eprintln!("materialcraft: {error}");
        start_failure::report(&error);
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_bundles_keep_their_own_icon_and_standalone_runs_leave_a_margin() {
        use std::path::Path;
        let bundled = Path::new("/Applications/MaterialCraft Nightly.app/Contents/MacOS/materialcraft");
        let standalone = Path::new("target/release/materialcraft");

        for nightly in [false, true] {
            let bundle = window_icon(true, Some(bundled), nightly).unwrap();
            let dock = window_icon(true, Some(standalone), nightly).unwrap();
            let desktop = window_icon(false, Some(bundled), nightly).unwrap();

            assert!(bundle.is_empty(), "eframe must leave the bundle icon in place");
            let opaque_span = |icon: &egui::IconData| {
                let middle = icon.rgba.chunks_exact(icon.width as usize * 4).nth(icon.height as usize / 2).unwrap();
                let mut pixels = middle.as_chunks::<4>().0.iter();
                let left = pixels.position(|pixel| pixel[3] > 0).unwrap();
                let right = pixels.rev().position(|pixel| pixel[3] > 0).unwrap();
                assert_eq!(left, right, "the icon stays centred");
                icon.width as usize - left - right
            };
            assert!(opaque_span(&dock) < dock.width as usize);
            assert_eq!(opaque_span(&desktop), desktop.width as usize);
        }
    }

    /// `materialcraft-cli mcp` finds the window's connection file in the folder the app keeps its
    /// settings in; it looks it up without eframe, so the two must name the same folder.
    #[test]
    fn the_cli_looks_for_agents_in_the_apps_settings_folder() {
        assert_eq!(materialcraft_automation::agents::stable_settings_dir(), eframe::storage_dir(os_window::name_for(os_window::LaunchIdentity::Stable)));
    }

    /// A caller-written `--` separates files; it never becomes one, however many arrive.
    #[test]
    fn the_file_delimiter_is_never_opened_as_a_path() {
        let args = |values: &[&str]| values.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
        let parsed = parse_args(&args(&["--", "--version"])).expect("a file after the delimiter").expect("startup");
        assert_eq!(parsed.file.as_deref(), Some("--version"));
        assert_eq!(parsed.control, None);
        let parsed = parse_args(&args(&["--", "--", "graph.sbs"])).expect("one path").expect("startup");
        assert_eq!(parsed.file.as_deref(), Some("graph.sbs"));
        let parsed = parse_args(&args(&["a.sbs", "--", "b.sbs"])).expect("the first path wins").expect("startup");
        assert_eq!(parsed.file.as_deref(), Some("a.sbs"));
        assert!(parse_args(&args(&["--control", "nonsense"])).is_err());
        assert!(parse_args(&args(&["--unknown"])).is_err());
    }

    /// Launcher-forwarded files cross `parse_startup` into `parse_args` with their `--`
    /// boundary intact, so the first file wins and leading-dash names are opened as paths.
    #[test]
    fn launcher_forwarded_files_keep_their_separator_into_parse_args() {
        let args = |values: &[&str]| values.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
        let nightly = build_flavor::BuildFlavor::NightlyV1;
        let root = if cfg!(windows) { r"C:\nightly-data\profiles\materialcraft" } else { "/nightly-data/profiles/materialcraft" };

        let argv = craft_nightly::launch_arguments(std::path::Path::new(root), &args(&["first.sbs", "second.sbs"]));
        let launch = launch_profile::parse_startup(nightly, argv).expect("launcher startup");
        let parsed = parse_args(&forwarded_args(&launch)).expect("first file wins").expect("startup");
        assert_eq!(parsed.file.as_deref(), Some("first.sbs"));
        assert_eq!(parsed.control, None);

        for leading_dash in ["-graph.sbs", "--unknown"] {
            let argv = craft_nightly::launch_arguments(std::path::Path::new(root), &args(&[leading_dash]));
            let launch = launch_profile::parse_startup(nightly, argv).expect("launcher startup");
            let parsed = parse_args(&forwarded_args(&launch)).expect("leading-dash file path").expect("startup");
            assert_eq!(parsed.file.as_deref(), Some(leading_dash));
            assert_eq!(parsed.control, None);
        }

        // Direct launches without `--` still reject unknown options.
        let direct = launch_profile::parse_startup(nightly, args(&["--unknown"])).expect("direct startup");
        assert!(parse_args(&forwarded_args(&direct)).is_err());
    }

    /// The one line every packaging script and workflow compares, in both accepted forms.
    #[test]
    fn a_nightly_answers_plain_and_launcher_version_queries() {
        let args = |values: &[&str]| values.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
        let nightly = build_flavor::BuildFlavor::NightlyV1;
        assert!(launch_profile::parse_startup(nightly, args(&["--version"])).unwrap().is_version_query());
        assert!(launch_profile::parse_startup(nightly, args(&["-V"])).unwrap().is_version_query());
        // A profile root is an absolute path on its own platform; `/...` is not absolute on Windows.
        let root = if cfg!(windows) { r"C:\nightly-data\profiles\materialcraft" } else { "/nightly-data/profiles/materialcraft" };
        let launcher = args(&["--launch-profile", "nightly-v1", "--profile-root", root]);
        for flag in ["--version", "-V"] {
            let mut argv = launcher.clone();
            argv.push(flag.into());
            assert!(launch_profile::parse_startup(nightly, argv).unwrap().is_version_query(), "{flag}");
        }
        // Everything else keeps the ordinary startup: a file named `--version`, an incomplete
        // protocol, and options that only look like a query.
        assert!(!launch_profile::parse_startup(nightly, args(&["--", "--version"])).unwrap().is_version_query());
        assert!(!launch_profile::parse_startup(nightly, args(&["--version", "graph.sbs"])).unwrap().is_version_query());
        assert!(launch_profile::parse_startup(nightly, args(&["--launch-profile", "nightly-v1", "--version"])).is_err());
        assert!(!launch_profile::parse_startup(nightly, args(&[])).unwrap().is_version_query());
    }

    #[test]
    fn only_a_run_a_person_started_checks_for_updates_at_start() {
        assert!(checks_for_updates_at_start(None, false));
        assert!(!checks_for_updates_at_start(Some(9000), false));
        assert!(!checks_for_updates_at_start(None, true));
    }

    #[test]
    fn startup_without_a_file_has_one_empty_graph() {
        let s = initial_session(&Args { file: None, control: None });
        assert_eq!(s.pkg.name, "Untitled package");
        assert_eq!(s.pkg.graphs.len(), 1);
        let g = s.graph().unwrap();
        assert_eq!(g.name, "New_graph");
        assert!(g.nodes.is_empty());
        assert!(g.connections.is_empty());
        assert!(s.path.is_none());
        assert!(!s.modified);
        assert!(s.history().is_empty());
    }

    #[test]
    fn startup_opens_the_requested_package() {
        let directory = std::env::temp_dir();
        let filename = format!("mc-startup-{}.sbs", std::process::id());
        let path = directory.join(&filename);
        let original = materialcraft_engine::sample_session();
        let bytes = materialcraft_engine::file_cmds::save_bytes(&original).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let canonical = path.canonicalize().unwrap();

        // Startup stores the canonical path, including expanded short names on Windows
        for requested in [path.clone(), directory.join(".").join(&filename)] {
            let session = initial_session(&Args { file: Some(requested.to_string_lossy().into_owned()), control: None });
            assert_eq!(session.pkg.graphs.len(), original.pkg.graphs.len());
            assert_eq!(session.pkg.graphs[0].name, original.pkg.graphs[0].name);
            assert_eq!(materialcraft_engine::file_cmds::save_bytes(&session).unwrap(), bytes);
            assert_eq!(session.path.as_deref(), canonical.to_str());
            assert!(!session.modified);
        }
        std::fs::remove_file(path).unwrap();
    }
}

#[cfg(test)]
mod refusal_dialog_tests {
    use super::refusal_dialog;
    use crate::build_flavor::BuildFlavor;

    #[test]
    fn a_refusal_never_blocks_on_a_modal_before_the_event_loop_on_macos() {
        assert!(refusal_dialog(BuildFlavor::NightlyV1, true, false), "a desktop refusal still shows the box where one renders");
        assert!(!refusal_dialog(BuildFlavor::NightlyV1, true, true), "macOS has no run loop yet: the modal would hang");
        assert!(!refusal_dialog(BuildFlavor::NightlyV1, false, false), "a headless session has no box");
        assert!(!refusal_dialog(BuildFlavor::Stable, true, false), "only a nightly refusal explains itself in a box");
    }
}

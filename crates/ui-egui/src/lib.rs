#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(not(target_arch = "wasm32"))]
pub mod agents;
mod annotation;
mod app_icons;
mod appearance;
#[cfg(not(target_arch = "wasm32"))]
mod autosave;
#[cfg(test)]
#[path = "../build_i18n_dir.rs"]
mod build_i18n_dir;
mod canvas_navigation;
mod commands;
pub mod control;
mod control_hooks;
pub mod cook;
mod cook_progress;
mod credits_data;
mod data_colors; // P3(views-w9): vw.A1
pub mod data_root;
#[cfg(not(target_arch = "wasm32"))]
mod display_loss_recovery;
#[cfg(not(target_arch = "wasm32"))]
mod display_recovery_app;
pub mod docking;
mod edit_commit;
pub mod explorer;
pub mod export;
pub mod function;
mod gesture;
pub mod graph;
mod graph_drag_payload;
#[cfg(not(target_arch = "wasm32"))]
mod screen_preview;
use materialcraft_engine::graph_pixels;
mod help_links;
mod history;
mod home_screen;
pub mod i18n;
pub mod levels_editor;
pub mod library;
#[cfg(test)]
mod lost_plane;
mod material_preview_menu;
mod menu_item;
pub mod menus;
mod new_graph_dialog;
mod node_shortcuts;
pub mod os_window;
#[path = "property/mod.rs"]
pub mod properties;
mod settings;
mod shell;
mod sidebar;
#[cfg(test)]
#[path = "../tests/it/spacing.rs"]
mod spacing;
pub mod state;
// owed by the panels and views sets: shell-w12 deletes this module; its readers move off it in their own sets.
pub mod theme;
pub mod thumbs;
pub mod toolbar;
pub mod unsaved;
mod value_input_editor;
pub mod view2d;
pub mod view3d;
mod viewport_toolbar;
pub mod web_files;
// owed by the panels and views sets: shell-w12 deletes this module; its readers move off it in their own sets.
pub mod widgets;
pub mod windows;

#[cfg(not(target_arch = "wasm32"))]
mod autosave_versions;
mod material_craft_app;
mod native_dialogs;
#[cfg(any(target_os = "macos", test))]
mod native_menu;
pub mod pattern;
#[path = "preference/mod.rs"]
pub mod preferences;
mod template_card;
#[cfg(not(target_arch = "wasm32"))]
pub mod updates_ui;
mod user_directory;
mod value_editor;
mod view_lettering; // P3(views-w9): vw.A2

/// Keep the guard until the display is dropped. Parallel offscreen tests can otherwise
/// make the same headless EGL context current on different threads during adapter teardown
#[cfg(all(test, not(target_arch = "wasm32")))]
fn native_adapter_guard() -> std::sync::MutexGuard<'static, ()> {
    static ADAPTER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ADAPTER.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
fn native_adapter_test<T>(open: impl FnOnce() -> Option<T>) -> Option<(std::sync::MutexGuard<'static, ()>, T)> {
    let required = std::env::var_os("MC_VIEWPORT_GPU_REQUIRED").filter(|value| !value.is_empty());
    assert!(required.as_ref().is_none_or(|value| value == "1"), "set MC_VIEWPORT_GPU_REQUIRED to 1 or leave it empty");

    let guard = native_adapter_guard();
    let Some(display) = open() else {
        assert!(required.is_none(), "MC_VIEWPORT_GPU_REQUIRED needs a compatible GPU display");
        eprintln!("skipping display test without a compatible native GPU adapter");
        return None;
    };

    Some((guard, display))
}

/// Both update dialogs use the app icon and inherit the active theme's accent.
#[cfg(not(target_arch = "wasm32"))]
pub const UPDATE_APP: craft_update::app::App = craft_update::app::App {
    icon_png: Some(include_bytes!("../../../assets/app-icon/hicolor/128x128/apps/ai.storyteller.materialcraft.png")),
    ..craft_update::app::App::new("materialcraft", "MaterialCraft", "Procedural material design", "storytold/materialcraft")
};

pub use material_craft_app::MaterialCraftApp;
pub use material_craft_app::StartOptions;
pub use materialcraft_engine::eval::now_ms;
#[cfg(not(target_arch = "wasm32"))]
pub use materialcraft_render::configure_material_device;
#[cfg(windows)]
pub use materialcraft_render::configure_windows_dxc;
pub use state::UiState;
#[cfg(not(target_arch = "wasm32"))]
pub use user_directory::user_dir;

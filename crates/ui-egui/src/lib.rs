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
mod commands;
pub mod control;
mod control_hooks;
pub mod cook;
mod cook_progress;
mod data_colors; // P3(views-w9): vw.A1
pub mod data_root;
pub mod docking;
mod edit_commit;
pub mod explorer;
pub mod export;
pub mod function;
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
mod shortcuts_list;
pub mod state;
// owed by the panels and views sets: shell-w12 deletes this module; its readers move off it in their own sets.
pub mod theme;
pub mod thumbs;
pub mod toolbar;
pub mod unsaved;
mod value_input_editor;
pub mod view2d;
pub mod view3d;
pub mod web_files;
// owed by the panels and views sets: shell-w12 deletes this module; its readers move off it in their own sets.
pub mod widgets;
pub mod windows;

#[cfg(not(target_arch = "wasm32"))]
mod autosave_versions;
mod material_craft_app;
mod native_dialogs;
pub mod pattern;
mod plugin_manager;
#[path = "preference/mod.rs"]
pub mod preferences;
mod template_card;
#[cfg(not(target_arch = "wasm32"))]
pub mod updates_ui;
mod user_directory;
mod value_editor;
mod view_lettering; // P3(views-w9): vw.A2

/// This app as the updater knows it: its release repository, and the icon and accent color the
/// update prompt shows
#[cfg(not(target_arch = "wasm32"))]
pub const UPDATE_APP: craft_update::app::App = craft_update::app::App {
    icon_png: Some(include_bytes!("../../../assets/app-icon/hicolor/128x128/apps/ai.storyteller.materialcraft.png")),
    accent: Some([0x17, 0x8a, 0x9c]),
    ..craft_update::app::App::new("materialcraft", "MaterialCraft", "Procedural material design", "storytold/materialcraft")
};

pub use material_craft_app::AccountPackageRequest;
pub use material_craft_app::MaterialCraftApp;
pub use material_craft_app::StartOptions;
pub use materialcraft_engine::eval::now_ms;
pub use state::UiState;
#[cfg(not(target_arch = "wasm32"))]
pub use user_directory::user_dir;

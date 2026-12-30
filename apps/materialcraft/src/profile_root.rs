//! MaterialCraft-specific nightly profile specification for `craft-nightly`.

use std::ffi::OsString;
use std::path::PathBuf;

use craft_nightly::AppProfileSpec;

/// Canonical lowercase app identifier shared with ArtCraft Launcher.
pub const APP_ID: &str = "materialcraft";

/// The private recovery folder inside the nightly profile (the same name the stable app's autosave
/// folder takes under its Documents folder).
const RECOVERY: &str = materialcraft_ui_egui::data_root::RECOVERY;

/// Returns MaterialCraft's [`AppProfileSpec`] populated from the current process environment.
pub fn spec() -> AppProfileSpec {
    spec_with_env(&|key| std::env::var_os(key))
}

fn spec_with_env(env: &impl Fn(&str) -> Option<OsString>) -> AppProfileSpec {
    AppProfileSpec {
        app_id: APP_ID,
        display_name: "MaterialCraft",
        stable_dir_names: &["materialcraft", "MaterialCraft"],
        stable_package_id: "ai.storyteller.materialcraft",
        nightly_package_id: "ai.storyteller.materialcraft.nightly",
        profile_root_env: None,
        forbidden_env_vars: &["MATERIALCRAFT_DATA_DIR", "MATERIALCRAFT_CACHE_DIR", "MATERIALCRAFT_NO_PREFS"],
        portable_markers: &["portable.txt"],
        folder_only_entries: &[RECOVERY, "cache", "cache/previews"],
        extra_forbidden_roots: extra_forbidden_roots(env),
    }
}

fn non_empty_abs(env: &impl Fn(&str) -> Option<OsString>, key: &str) -> Option<PathBuf> {
    let value = env(key)?;
    if value.is_empty() {
        return None;
    }

    let path = PathBuf::from(value);
    if path.is_absolute() { Some(path) } else { None }
}

#[cfg(any(test, target_os = "windows"))]
fn add_windows_install_roots(roots: &mut Vec<PathBuf>, env: &impl Fn(&str) -> Option<OsString>) {
    // Keep the legacy machine folder fenced when it is still in use
    for key in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(program_files) = non_empty_abs(env, key) {
            roots.push(program_files.join("MaterialCraft"));
            roots.push(program_files.join("ArtCraft").join("MaterialCraft"));
        }
    }

    if let Some(local_app_data) = non_empty_abs(env, "LOCALAPPDATA") {
        roots.push(local_app_data.join("Programs").join("ArtCraft").join("MaterialCraft"));
    }
}

fn extra_forbidden_roots(env: &impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let mut roots = Vec::new();

    // Stable Documents/MaterialCraft holds autosaves and exported documents
    if let Some(home) = non_empty_abs(env, "USERPROFILE").or_else(|| non_empty_abs(env, "HOME")) {
        roots.push(home.join("Documents").join("MaterialCraft"));
    }

    #[cfg(target_os = "windows")]
    add_windows_install_roots(&mut roots, env);

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        roots.extend(["/usr/bin/materialcraft", "/usr/local/bin/materialcraft", "/opt/materialcraft"].map(PathBuf::from));

        // The stable Flatpak keeps its data in its own per-app folder
        if let Some(home) = non_empty_abs(env, "HOME") {
            roots.push(home.join(".var/app/ai.storyteller.materialcraft"));
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = non_empty_abs(env, "HOME") {
            let library = home.join("Library");
            roots.push(library.join("Preferences/ai.storyteller.materialcraft.plist"));
            roots.push(library.join("Saved Application State/ai.storyteller.materialcraft.savedState"));
            roots.push(home.join("Applications/MaterialCraft.app"));
        }
        roots.push(PathBuf::from("/Applications/MaterialCraft.app"));
    }

    roots
}

#[cfg(test)]
#[path = "profile_root.test.rs"]
mod tests;

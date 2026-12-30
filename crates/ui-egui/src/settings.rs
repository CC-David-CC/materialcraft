//! `UiState` as a stored settings document, and the import of the eframe-era file.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use craft_settings::{LegacyFile, SectionError};
use serde::Deserialize;

use crate::UiState;
use crate::theme::Brightness;

impl craft_settings::Settings for UiState {
    const APP_ID: &'static str = "materialcraft";
    const SCHEMA_VERSION: u32 = 1;
}

/// The key eframe stored the whole `UiState` under: an entry of the desktop's RON map, the browser's item name.
const EFRAME_KEY: &str = "ui";

/// The old eframe storage file (or the browser's localStorage item, keyed by `path`), read once and never removed.
/// The desktop file is eframe's RON map of keys to RON text; the browser item is the `"ui"` entry's text itself.
pub(crate) fn eframe_legacy(path: PathBuf) -> LegacyFile<UiState> {
    LegacyFile { paths: vec![path], parse: parse_eframe_slot }
}

/// The one legacy path's slot: its bytes parse; a missing file or a read error is no import.
fn parse_eframe_slot(slots: &[craft_settings::migrate::LegacyInput<'_>]) -> Result<(UiState, Vec<SectionError>), String> {
    match slots.first() {
        Some(Ok(Some(bytes))) => parse_eframe(bytes),
        Some(Err(error)) => Err(error.to_string()),
        Some(Ok(None)) | None => Err("no eframe storage file".to_owned()),
    }
}

/// The `Prefs` fields eframe-era files held that `Prefs` no longer has.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LegacyPrefs {
    brightness: Brightness,
    node_shortcuts: BTreeMap<String, String>,
}

/// The part of the old `UiState` that `UiState` cannot read itself.
#[derive(Default, Deserialize)]
#[serde(default)]
struct LegacyUi {
    prefs: LegacyPrefs,
}

/// Reads the `"ui"` entry (from eframe's RON map, or the browser item that is the entry) and parses it as `UiState`,
/// carrying the removed preferences over: the brightness becomes the appearance choice and the node shortcuts become
/// command overrides.
fn parse_eframe(bytes: &[u8]) -> Result<(UiState, Vec<SectionError>), String> {
    let text = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
    let map = ron::from_str::<HashMap<String, String>>(text).ok();
    let entry: &str = match map.as_ref().map(|map| map.get(EFRAME_KEY)) {
        Some(Some(entry)) => entry,
        Some(None) => return Err(format!("no \"{EFRAME_KEY}\" entry")),
        None => text,
    };
    // Optional fields added since the file was written (the 2D camera's) hold bare values there, not `Some(..)`.
    let options = ron::Options::default().with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
    let mut ui: UiState = options.from_str(entry).map_err(|error| error.to_string())?;
    let legacy: LegacyUi = options.from_str(entry).map_err(|error| error.to_string())?;
    apply_legacy_prefs(&mut ui, legacy.prefs);
    Ok((ui, Vec::new()))
}

/// The one mapping of the removed preferences onto their replacements.
/// `ui.set {"prefs": {"brightness": ..}}`: the control channel still takes the old level names, as production did.
pub(crate) fn apply_brightness(ui: &mut UiState, level: serde_json::Value) {
    apply_level(ui, serde_json::from_value(level).unwrap_or_default());
}

fn apply_level(ui: &mut UiState, level: Brightness) {
    let (theme, mode) = level.choice();
    ui.prefs.appearance.theme = Some(theme);
    ui.prefs.appearance.mode = Some(mode);
}

fn apply_legacy_prefs(ui: &mut UiState, legacy: LegacyPrefs) {
    apply_level(ui, legacy.brightness);
    ui.shortcut_overrides = crate::node_shortcuts::migrate(&legacy.node_shortcuts, craft_keymap::Platform::current());
}

// `craft_settings::testing` exists only off the browser.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use craft_settings::testing::MemoryFiles;
    use craft_settings::{Location, OpenOptions, SettingsStore, Source};
    use std::path::Path;
    use std::sync::Arc;

    /// An eframe `app.ron` whose `"ui"` entry holds `prefs` (RON text) and nothing else.
    #[allow(clippy::unwrap_used)]
    fn eframe_file(prefs: &str) -> String {
        let ui = format!("(prefs:({prefs}))");
        let map: HashMap<String, String> = [(EFRAME_KEY.to_owned(), ui)].into();
        ron::to_string(&map).unwrap()
    }

    fn open(files: &Arc<MemoryFiles>, legacy: &Path) -> (SettingsStore<UiState>, craft_settings::LoadReport) {
        // `Location::Memory` reads and writes nothing; a folder over in-memory files exercises the TOML document.
        let options = OpenOptions::new(Location::Dir(PathBuf::from("/settings"))).files(files.clone()).legacy(vec![eframe_legacy(legacy.to_path_buf())]);
        SettingsStore::open_with(options)
    }

    #[test]
    fn ui_state_round_trips_through_the_settings_store_and_the_old_eframe_file_imports_once() {
        let files = Arc::new(MemoryFiles::new());
        let legacy = Path::new("/eframe/app.ron");
        craft_settings::SettingsFiles::write(&*files, legacy, &eframe_file("brightness:light,accent:copper,nodeShortcuts:{\"blur\":\"Ctrl+Shift+B\"}"))
            .unwrap();

        let (mut store, report) = open(&files, legacy);

        assert_eq!(report.source, Source::Legacy(legacy.to_path_buf()));
        let imported = store.get().clone();
        let mut expected = UiState::default();
        apply_legacy_prefs(
            &mut expected,
            LegacyPrefs { brightness: Brightness::Light, node_shortcuts: [("blur".to_owned(), "Ctrl+Shift+B".to_owned())].into() },
        );
        assert_eq!(imported.prefs.appearance, expected.prefs.appearance, "the brightness became the appearance");
        assert_eq!(imported.shortcut_overrides, expected.shortcut_overrides, "the node map became overrides");
        assert_eq!(imported.prefs.accent, crate::theme::Accent::Copper, "the accent carried over");
        assert_ne!(imported.prefs.appearance, UiState::default().prefs.appearance);

        // Every kind of field TOML has to hold: an `Option` inside a table, maps, sets, the dock layout
        store.update(|ui| {
            ui.prefs.default_view3d = Some(materialcraft_engine::View3d { focal_length: 50.0, ..Default::default() });
            ui.prefs.ui_scale = 1.25;
            ui.recent = vec!["/a.sbs".into(), "/b.sbs".into()];
            ui.library_expanded.insert("Filters".into());
            ui.library_favorites.push("blur".into());
            ui.new_graph_list = true;
            ui.new_graph_grouping = Some("folder");
            ui.preferences_page = "library".into();
            ui.dock.toggle(crate::docking::Panel::Explorer);
        });
        store.flush().unwrap();
        let saved = store.get().clone();

        let (reopened, report) = open(&files, legacy);

        assert_eq!(report.source, Source::File, "the old file is not imported again");
        assert_eq!(*reopened.get(), saved);
        assert!(files.text(legacy).is_some(), "the old file is never removed");
    }

    #[test]
    fn grouping_preserves_public_keys_and_saved_names() {
        for (key, saved) in [("folder", "directory"), ("package", "package")] {
            let mut state = UiState::default();
            state.new_graph_grouping = Some(key);

            let value = serde_json::to_value(state).unwrap();
            let restored: UiState = serde_json::from_value(value.clone()).unwrap();

            assert_eq!(value["newGraphGrouping"], saved);
            assert_eq!(restored.new_graph_grouping, Some(key));
        }
    }

    #[test]
    fn unknown_template_grouping_preserves_the_other_preferences() {
        let saved = r#"{"newGraphGrouping":"somethingNew","newGraphList":true}"#;
        let state: UiState = serde_json::from_str(saved).unwrap();

        assert!(state.new_graph_list);
        assert_eq!(state.new_graph_grouping, None);
    }

    /// Guards the browser build's settings (review on #347): a browser resolves `Location::Auto` to memory, which saves
    /// nothing, so the web app names a localStorage key prefix, imports eframe's `"ui"` item once and keeps what it saves.
    #[test]
    fn the_browser_options_keep_settings_and_import_the_old_ui_item() {
        let options = crate::StartOptions::browser();
        assert!(matches!(options.settings, Location::Dir(_)), "Auto and Memory keep nothing in a browser");
        let files = Arc::new(MemoryFiles::new());
        let legacy = options.legacy_settings.clone().unwrap();
        craft_settings::SettingsFiles::write(&*files, &legacy, "(prefs:(brightness:light))").unwrap();
        let open = || {
            let legacy = options.legacy_settings.clone().into_iter().map(eframe_legacy).collect();
            SettingsStore::<UiState>::open_with(OpenOptions::new(options.settings.clone()).files(files.clone()).legacy(legacy))
        };

        let (mut store, report) = open();
        assert_eq!(report.source, Source::Legacy(legacy.clone()));
        assert_ne!(store.get().prefs.appearance, UiState::default().prefs.appearance, "the old item imported");
        store.update(|ui| ui.prefs.ui_scale = 1.25);
        store.flush().unwrap();

        let (reopened, report) = open();
        assert_eq!(report.source, Source::File, "what the browser saved is read back");
        assert_eq!(reopened.get().prefs.ui_scale, 1.25);
    }

    #[test]
    fn an_old_brightness_value_reads_as_its_theme_and_an_unknown_one_as_the_default() {
        let parsed = |brightness: &str| parse_eframe(eframe_file(&format!("brightness:{brightness}")).as_bytes()).unwrap().0.prefs.appearance;
        let choices = crate::appearance::brightness_choices();
        let levels = ["dark", "mediumDark", "light"];
        assert_eq!(parsed("mediumLight"), parsed("light"), "the retired level imports as Light");
        let read: Vec<_> = levels.iter().map(|level| parsed(level)).collect();
        for (appearance, (theme, mode)) in read.iter().zip(choices.iter()) {
            assert_eq!((appearance.theme.as_ref(), appearance.mode.as_ref()), (Some(theme), Some(mode)));
        }
        let defaults = crate::appearance::app_defaults();
        let dark = parsed("dark");
        assert_eq!((dark.theme.as_ref(), dark.mode), (Some(&defaults.theme), Some(defaults.mode)));
        assert_eq!(parsed("sepia"), dark, "an unknown level reads as the default");
        assert_eq!(parse_eframe(eframe_file("").as_bytes()).unwrap().0.prefs.appearance, dark, "a missing level too");
    }

    /// An eframe-era file holds the old 2D camera, `{zoom, offset, fit}` with bare values; it still imports.
    #[test]
    fn an_old_image_camera_does_not_stop_the_import() {
        let ui = "(prefs:(brightness:light),imageCamera:(zoom:2.0,offset:(10.0,-4.0),fit:false))";
        let map: HashMap<String, String> = [(EFRAME_KEY.to_owned(), ui.to_owned())].into();
        let (imported, _) = parse_eframe(ron::to_string(&map).unwrap().as_bytes()).unwrap();
        assert_eq!(imported.image_camera, crate::state::ImageCamera::default(), "the old offset has no meaning now");
        assert_eq!(imported.prefs.appearance, parse_eframe(eframe_file("brightness:light").as_bytes()).unwrap().0.prefs.appearance);
    }
}

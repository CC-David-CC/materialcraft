use serde::{Deserialize, Serialize};

use materialcraft_engine::{CameraPrefs, CookResources, HistoryPrefs, LibraryCachePrefs};

use super::{AppearanceChoice, LibraryIcons};

/// Preferences (Edit ▸ Preferences)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    /// UI language code (`i18n::LANGUAGES`)
    pub language: String,
    pub ui_scale: f32,
    /// Minutes between autosaves of a modified package (0 = off)
    pub autosave_minutes: u32,
    pub history: HistoryPrefs,
    pub cook_resources: CookResources,
    pub library_cache: LibraryCachePrefs,
    pub snap_to_grid: bool,
    /// The graph units snapping rounds to (`graph.grid.size`)
    pub grid_size: u32,
    /// Library tiles: large icons or a list
    pub library_list: bool,
    /// The size of the Library's tiles
    pub library_icons: LibraryIcons,
    /// The Library's tiles show their names (Toggle icon label)
    pub library_labels: bool,
    /// Open the home screen when the app starts
    pub show_home: bool,
    /// 3D view camera: pan limit and speed
    pub camera: CameraPrefs,
    /// The 3D view a reset and a new document start from (3D view ▸ Scene ▸ Save Current State As Default)
    pub default_view3d: Option<materialcraft_engine::View3d>,
    /// How many packages File ▸ Recent packages lists
    pub recent_limit: usize,
    /// Scrolling up zooms out in the graph, the 2D view and the 3D view
    pub invert_zoom: bool,
    pub(crate) gestures: std::collections::BTreeMap<crate::gesture::Gesture, Vec<crate::gesture::Pointer>>,
    pub(crate) pointer_shortcuts: std::collections::BTreeMap<String, Vec<crate::gesture::Pointer>>,
    /// Autosaved copies kept for each package, newest first
    pub autosave_versions: u32,
    /// Tab over the graph opens the node search
    pub tab_opens_node_search: bool,
    /// Let the edit shortcut follow linked graph instances as well as embedded graphs
    pub edit_linked_graphs: bool,
    /// A wire dropped on empty canvas opens the node search to connect a new node
    pub wire_drop_opens_node_search: bool,
    /// Opening a material graph shows its outputs in the 3D view
    pub view_outputs_on_open: bool,
    /// The quick-node, annotation and Dot Node buttons of the graph toolbar's second row (Node toolbar)
    pub show_node_toolbar: bool,
    /// The parent size group of the graph toolbar's second row (Parent toolbar)
    pub show_parent_toolbar: bool,
    /// The node image cache checkbox at the end of the graph toolbar's second row (Thumbs toolbar)
    pub show_thumbs_toolbar: bool,
    /// The alignment tools at the end of the graph toolbar's second row (Node alignment tools)
    pub show_align_tools: bool,
    /// Aligning moves the nodes that would overlap apart (Stack, beside the alignment tools)
    pub align_stack: bool,
    /// The graph search also looks inside nodes, and takes a query's letters apart (its Search options)
    pub search_recursive: bool,
    pub search_fuzzy: bool,
    /// Information ▸ Display connector name: port names beside a node's ports while the pointer is over it
    pub display_connector_names: bool,
    /// Information ▸ Display node format: the output size and format under each node
    pub display_node_format: bool,
    /// Information ▸ Display timings: each node's last compute time under it
    pub display_timings: bool,
    /// Information ▸ Display node badges: mark the sources shown in the 2D and 3D views
    pub display_node_badges: bool,
    /// The app's own theme, mode and size choice over the app's defaults (`appearance::root_env`). A file without it
    /// loads the fresh-install choice, which follows the defaults; the old `brightness` value is the migration's.
    pub appearance: AppearanceChoice,
    /// The accent laid over the theme (`appearance::root_env`), under the key production's files used.
    pub accent: crate::theme::Accent,
}

impl Prefs {
    /// Start interactive previews without subdivision. Explicit saved views and
    /// the headless renderer keep their own displacement setting.
    pub(crate) fn initial_view3d(&self) -> materialcraft_engine::View3d {
        self.default_view3d.clone().unwrap_or_else(|| materialcraft_engine::View3d { displacement: false, ..Default::default() })
    }

    /// Most packages the recent list can hold
    pub const MAX_RECENT: usize = 30;
    /// Most autosaved copies kept for a package
    pub const MAX_AUTOSAVE_VERSIONS: u32 = 50;
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            language: crate::i18n::os_language().into(),
            ui_scale: 1.0,
            autosave_minutes: 5,
            history: HistoryPrefs::default(),
            library_cache: LibraryCachePrefs::default(),
            cook_resources: CookResources::default(),
            snap_to_grid: true,
            grid_size: materialcraft_engine::graph_grid::GRID_SPACING,
            library_list: false,
            library_icons: LibraryIcons::default(),
            library_labels: true,
            show_home: true,
            camera: CameraPrefs::default(),
            default_view3d: None,
            recent_limit: 10,
            invert_zoom: false,
            gestures: Default::default(),
            pointer_shortcuts: Default::default(),
            autosave_versions: 6,
            tab_opens_node_search: false,
            edit_linked_graphs: true,
            wire_drop_opens_node_search: true,
            view_outputs_on_open: true,
            show_node_toolbar: true,
            show_parent_toolbar: true,
            show_thumbs_toolbar: false,
            show_align_tools: true,
            align_stack: true,
            search_recursive: false,
            search_fuzzy: false,
            display_connector_names: true,
            display_node_format: true,
            display_timings: false,
            display_node_badges: true,
            appearance: AppearanceChoice::new(None, None, None),
            accent: crate::theme::Accent::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_persist_and_default_when_missing() {
        // Missing preferences use their defaults
        let old: Prefs = serde_json::from_value(serde_json::json!({"uiScale": 1.25})).unwrap();

        assert_eq!(old.camera, CameraPrefs::default());
        assert_eq!(old.ui_scale, 1.25);
        assert!(old.snap_to_grid);
        assert_eq!(old.history, HistoryPrefs::default());
        assert_eq!(old.library_cache, LibraryCachePrefs::default());
        assert_eq!(old.cook_resources, CookResources::default());
        assert_eq!((old.recent_limit, old.autosave_versions, old.invert_zoom), (10, 6, false));
        assert!(!old.tab_opens_node_search && old.edit_linked_graphs && old.wire_drop_opens_node_search && old.view_outputs_on_open);
        let legacy: Prefs = serde_json::from_value(serde_json::json!({"uiScale": 1.25, "showToolbar": true})).unwrap();
        assert_eq!(legacy, old, "the retired main toolbar setting leaves the rest of the preferences intact");
        assert_eq!(old.appearance, Prefs::default().appearance);

        let (theme, mode) = crate::theme::Brightness::Light.choice();
        let appearance = AppearanceChoice::new(Some(theme), Some(mode), Some(craft_theme::Size::Comfortable));
        assert_ne!(appearance, old.appearance);
        let p = Prefs {
            camera: CameraPrefs { pan_limit: 8.0, pan_speed: 0.5 },
            history: HistoryPrefs { undo_limit: 500 },
            library_cache: LibraryCachePrefs { disk_mib: 512, max_previews: 12000 },
            recent_limit: 4,
            invert_zoom: true,
            appearance,
            ..Prefs::default()
        };

        let v = serde_json::to_value(&p).unwrap();

        assert_eq!(v["camera"], serde_json::json!({"panLimit": 8.0, "panSpeed": 0.5}));
        assert_eq!(v["history"]["undoLimit"], 500);
        assert_eq!(v["libraryCache"], serde_json::json!({"diskMib": 512, "maxPreviews": 12000}));
        assert_eq!((v["recentLimit"].clone(), v["invertZoom"].clone()), (serde_json::json!(4), serde_json::json!(true)));
        assert!(v.get("appearance").is_some(), "the theme choice is saved under `appearance`");
        assert_eq!(serde_json::from_value::<Prefs>(v).unwrap(), p);
    }

    #[test]
    fn a_retired_light_theme_loads_and_saves_as_light() {
        let (theme, mode) = crate::theme::Brightness::Light.choice();
        let old = craft_theme::ThemeId::parse("craft.pro-light-gray").unwrap();
        let saved = AppearanceChoice::new(Some(craft_theme::ThemePair::same(old)), Some(mode), Some(craft_theme::Size::Comfortable));
        let loaded: AppearanceChoice = serde_json::from_value(serde_json::to_value(&saved).unwrap()).unwrap();
        let expected = AppearanceChoice { theme: Some(theme), ..saved };
        assert_eq!(loaded, expected);
        assert_eq!(serde_json::to_value(loaded).unwrap(), serde_json::to_value(expected).unwrap());
    }

    #[test]
    fn the_default_3d_view_persists() {
        assert_eq!(Prefs::default().default_view3d, None);

        let view = materialcraft_engine::View3d { scene: "sphere".into(), focal_length: 50.0, show_grid: true, ..Default::default() };
        let saved = serde_json::to_value(Prefs { default_view3d: Some(view.clone()), ..Prefs::default() }).unwrap();
        assert_eq!(saved["defaultView3d"]["focalLength"], 50.0);
        assert_eq!(serde_json::from_value::<Prefs>(saved).unwrap().default_view3d, Some(view));
    }
}

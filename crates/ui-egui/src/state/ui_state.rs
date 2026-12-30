use serde::{Deserialize, Serialize};

use super::{GraphCamera, ImageCamera, Prefs, TemplateGrouping, Windows};
use crate::docking::Dock;

// The deserializer returns static keys without borrowing the settings input
type GroupingKey = Option<&'static str>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UiState {
    pub dock: Dock,
    pub(crate) graph_toolbars: crate::graph::QuickLayout,
    /// The function and processor editors have a shorter strip and independent placements.
    pub(crate) function_toolbars: crate::graph::QuickLayout,
    pub(crate) view_toolbars: crate::viewport_toolbar::ToolbarLayout,
    pub prefs: Prefs,
    pub windows: Windows,
    #[serde(skip)]
    pub explorer: crate::explorer::ExplorerState,
    pub graph_camera: GraphCamera,
    /// Editing either parent dimension in the graph toolbar also sets the other.
    pub parent_size_linked: bool,
    pub image_camera: ImageCamera,
    /// Library: the selected category path ("" = all) and the search text
    pub library_category: String,
    pub library_search: String,
    /// Library entry ids starred as Favorites, in the order they were added
    pub library_favorites: Vec<String>,
    /// Expanded library categories
    pub library_expanded: std::collections::BTreeSet<String>,
    /// Library filters: entries MaterialCraft doesn't have yet, and entries for other graph types
    pub library_show_missing: bool,
    pub library_show_other: bool,
    /// The library entry last clicked
    #[serde(skip)]
    pub library_selected: Option<String>,
    /// Width of the Library's category tree, set by dragging its divider; 0 = automatic
    pub library_tree_width: f32,
    /// The Library's own folders and filters
    pub library_user: crate::library::LibraryUserItems,
    /// Open only during an explicit folder or filter edit. Browsing never restores an editor.
    #[serde(skip)]
    pub library_editor: bool,
    /// The graph types the Library's Filter by type keeps
    pub library_types: crate::library::LibraryTypes,
    /// The tree row whose menu is open, which the memoized tree reads so it runs while the menu shows
    #[serde(skip)]
    pub library_tree_menu: Option<String>,
    /// A tree row to scroll into view once the passes left reach zero: a folder or filter just added, revealed after
    /// the editor strip that opens with it has taken its room
    #[serde(skip)]
    pub library_reveal: Option<(String, u8)>,
    /// Recently opened or saved packages, newest first
    pub recent: Vec<String>,
    /// New graph dialog fields
    pub new_graph_kind: materialcraft_engine::core::GraphKind,
    pub new_graph_template: String,
    pub new_graph_name: String,
    pub new_graph_size: u32,
    pub new_graph_height: u32,
    /// The width and height of a new graph change together
    pub new_graph_linked: bool,
    /// The category of templates shown; `None` lists them all
    #[serde(skip)]
    pub new_graph_category: Option<String>,
    #[serde(skip)]
    pub new_graph_source: Option<&'static str>,
    /// New Graph keeps its view across openings. A plain list uses the templates' own sections.
    pub new_graph_list: bool,
    #[serde(with = "grouping")]
    pub new_graph_grouping: GroupingKey,
    #[serde(skip)]
    pub new_graph_initial_focus: bool,
    /// Visible template pictures still cooking or waiting for upload.
    #[serde(skip)]
    pub new_graph_previews_pending: usize,
    /// Accepted fields while the dialog edits the visible values
    #[serde(skip)]
    pub(crate) new_graph_before: Option<crate::new_graph_dialog::NewGraph>,
    /// The package a new graph goes in; `None` is a new package
    #[serde(skip)]
    pub new_graph_package: Option<u64>,
    /// Export window: the saved settings, the open tab and the copy the open window edits
    pub export: crate::export::ExportSettings,
    pub export_tab: crate::export::ExportTab,
    #[serde(skip)]
    pub export_draft: Option<crate::export::ExportSettings>,
    /// The open Preferences window's staged copy and the Shortcuts page's search
    #[serde(skip)]
    pub(crate) preferences: crate::preferences::State,
    /// Frame the whole graph on the next frame
    #[serde(skip)]
    pub frame_all: bool,
    /// The Preferences window's open page (`"general"`, `"graph"`, ...)
    pub preferences_page: String,
    /// The user's changes to application and node creation shortcuts, over the app catalog's defaults
    pub shortcut_overrides: craft_keymap::Overrides,
    /// The Export outputs groups closed this session
    #[serde(skip)]
    pub export_closed: std::collections::BTreeSet<String>,
}

mod grouping {
    use super::{Deserialize, Serialize, TemplateGrouping};

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<&'static str>, D::Error> {
        let value = serde_json::Value::deserialize(input)?;
        Ok(serde_json::from_value::<TemplateGrouping>(value).ok().map(TemplateGrouping::key))
    }

    pub fn serialize<S: serde::Serializer>(key: &Option<&'static str>, output: S) -> Result<S::Ok, S::Error> {
        key.and_then(TemplateGrouping::from_key).serialize(output)
    }
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            dock: Dock::default(),
            graph_toolbars: Default::default(),
            function_toolbars: Default::default(),
            view_toolbars: Default::default(),
            prefs: Prefs::default(),
            windows: Windows::default(),
            explorer: Default::default(),
            graph_camera: GraphCamera::default(),
            parent_size_linked: true,
            image_camera: ImageCamera::default(),
            library_category: String::new(),
            library_search: String::new(),
            library_favorites: Vec::new(),
            library_expanded: Default::default(),
            library_show_missing: true,
            library_show_other: true,
            library_selected: None,
            library_tree_width: 0.0,
            library_user: Default::default(),
            library_editor: false,
            library_types: Default::default(),
            library_tree_menu: None,
            library_reveal: None,
            recent: Vec::new(),
            new_graph_kind: materialcraft_engine::core::GraphKind::Material,
            new_graph_template: "layered".into(),
            new_graph_name: String::new(),
            new_graph_size: 128,
            new_graph_height: 128,
            new_graph_linked: true,
            new_graph_category: None,
            new_graph_source: None,
            new_graph_list: false,
            new_graph_grouping: None,
            new_graph_initial_focus: false,
            new_graph_previews_pending: 0,
            new_graph_before: None,
            new_graph_package: None,
            export: crate::export::ExportSettings::default(),
            export_tab: crate::export::ExportTab::default(),
            export_draft: None,
            preferences: Default::default(),
            frame_all: true,
            preferences_page: "general".into(),
            shortcut_overrides: Default::default(),
            export_closed: Default::default(),
        }
    }
}

impl UiState {
    /// Remember `path` at the top of the recent list, keeping as many as the preferences ask for
    pub fn add_recent(&mut self, path: &str) {
        self.recent.retain(|recent| recent != path);
        self.recent.insert(0, path.to_string());
        self.recent.truncate(self.prefs.recent_limit.clamp(1, Prefs::MAX_RECENT));
    }
}

//! Finding entries and organising folders and filters in the Library.

use craft_behavior::dock::{Action, SplitSize};
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, Queryable};
use materialcraft_ui_egui::docking::{Dock, default_workspace, permissions};
use materialcraft_ui_egui::{MaterialCraftApp, UiState};

fn harness_with(state: UiState) -> Harness<'static, MaterialCraftApp> {
    let app = MaterialCraftApp::headless(materialcraft_engine::new_session(), state);
    let mut harness = Harness::builder().with_size(vec2(1440.0, 900.0)).with_pixels_per_point(1.0).build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    harness.run_steps(6);
    harness
}

/// The two toolbars track their pane. The right-hand actions follow Search, including after resize.
#[test]
fn search_and_its_actions_share_the_library_results_pane() {
    let mut h = harness_with(UiState::default());
    for width in [1760.0, 1280.0, 1440.0, 1600.0, 2200.0] {
        h.set_size(vec2(width, 900.0));
        h.run_steps(5);
        let bar = h.get(By::new().role(Role::Toolbar).label("Library tools")).rect();
        let tree = h.get(By::new().role(Role::Toolbar).label("Library folder tools")).rect();
        let divider = h.get(By::new().label("Library divider")).rect();
        let search = h.get(By::new().label("Search the library")).rect();
        assert!(tree.right() <= divider.center().x && bar.left() >= divider.center().x);
        assert!(bar.contains_rect(search) && search.width() > search.height());
        assert!((tree.center().y - search.center().y).abs() < 1.0);
        let mut left = search.right();
        let labels: &[&str] = match width as u32 {
            1280 => &["More library tools"],
            1440 => &["Filter", "More library tools"],
            1600 => &["Filter", "Add to favorites", "View modes"],
            _ => &["Filter", "Add to favorites", "View modes", "Toggle icon label"],
        };
        for label in labels {
            let action = h.get(By::new().role(Role::Button).label(label)).rect();
            assert!(action.is_positive() && action.left() >= left && bar.contains_rect(action));
            assert!((action.center().y - search.center().y).abs() < 1.0);
            left = action.right();
        }
        assert!(h.query(By::new().role(Role::Button).label("Close editor")).is_none());
    }
}

#[test]
fn compact_library_tools_open_from_the_toolbar_and_close_with_escape() {
    let mut h = harness_with(UiState::default());
    h.set_size(vec2(1280.0, 900.0));
    h.run_steps(5);

    assert!(h.query_by_role_and_label(Role::Button, "Filter").is_none());
    h.get_by_role_and_label(Role::Button, "More library tools").click();
    h.run_steps(4);
    let tools = h.get_by_role_and_label(Role::Dialog, "More Library Tools");
    for label in ["Filter", "View modes"] {
        let button = tools.get_by_role_and_label(Role::Button, label);

        assert!(button.rect().is_positive() && tools.rect().contains_rect(button.rect()));
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(4);

    assert!(h.query_by_role_and_label(Role::Dialog, "More Library Tools").is_none());
}

#[test]
fn library_assets_use_the_button_cursor_only_over_tiles_and_rows() {
    let mut state = UiState::default();
    state.library_search = "2 Pi".into();
    let mut h = harness_with(state);
    let button = h.get_by_role_and_label(Role::Button, "Filter").rect().center();
    h.hover_at(button);
    h.run_steps(3);
    let hand = h.output().platform_output.cursor_icon;

    assert_ne!(hand, egui::CursorIcon::Default);

    for list in [false, true] {
        h.state_mut().ui.prefs.library_list = list;
        h.run_steps(4);
        let pane = h.get_by_label("Library entries");
        let item = pane.get_by_role_and_label(Role::ListItem, "2 Pi").rect();
        let blank = item.center_bottom().lerp(pane.rect().center_bottom(), 0.5);

        assert!(!item.contains(blank));

        h.hover_at(item.center());
        h.run_steps(3);

        assert_eq!(h.output().platform_output.cursor_icon, hand, "asset hover, list {list}");
        h.hover_at(blank);
        h.run_steps(3);

        assert_ne!(h.output().platform_output.cursor_icon, hand, "blank space, list {list}");
    }
}

#[test]
fn a_compact_library_fits_a_preview_beside_the_tree_and_honours_its_divider() {
    let mut state = UiState::default();
    state.library_category = "Atomic nodes".into();
    let mut h = harness_with(state);
    let tree = h.get_by_label("Library categories").rect();
    let results = h.get_by_label("Library entries");
    let tile = results.get_by_role_and_label(Role::ListItem, "Bitmap").rect();
    assert!(tree.width() > results.rect().width(), "give folder names room alongside the compact results");
    assert!(tile.is_positive() && results.rect().contains_rect(tile));

    let saved = (tree.width() + tile.width()) / 2.0;
    h.state_mut().ui.library_tree_width = saved;
    h.run_steps(4);
    assert!((h.get_by_label("Library categories").rect().width() - saved).abs() < 1.0, "the user's narrower tree takes precedence");
}

/// A saved layout with the Library spanning more than half the window.
fn wide_harness() -> Harness<'static, MaterialCraftApp> {
    let mut layout = default_workspace();
    layout.apply(Action::resize_split(Vec::new(), SplitSize::Ratio(0.6)), false, permissions).expect("widen the left dock");
    let mut state = UiState::default();
    state.dock = Dock::from_value(serde_json::to_value(layout).expect("workspace"));
    let harness = harness_with(state);
    let tree = harness.get(By::new().label("Library categories")).rect();
    let results = harness.get(By::new().label("Library entries")).rect();
    assert!(tree.width() + results.width() > harness.ctx.content_rect().width() * 0.5, "saved left divider was restored");
    harness
}

/// Whether the library's tiles hold an entry whose name starts with `label` (a tile's name carries its badges).
fn shows(harness: &Harness<'static, MaterialCraftApp>, label: &str) -> bool {
    harness.get(By::new().label("Library entries")).query_all(By::new().label_contains(label)).next().is_some()
}

/// Add folder puts an open folder at the end of the tree, selected, with the editor strip showing it; Add a new
/// filter puts a filter in it whose one rule keeps every entry until a value narrows it; Remove in the row menu takes
/// the filter away and selects the row before it.
#[test]
fn the_tree_toolbar_adds_a_folder_and_a_filter_that_the_strip_edits() {
    let mut harness = wide_harness();

    harness.get(By::new().role(Role::Button).label("Add folder")).click();
    harness.run_steps(4);
    let folder = harness.state().ui.library_category.clone();

    assert!(folder.starts_with(materialcraft_ui_egui::library::USER_PREFIX), "the new folder is selected: {folder}");
    assert!(harness.query(By::new().role(Role::TreeItem).label("Folder 1")).is_some());
    assert!(harness.query(By::new().role(Role::Button).label("Close editor")).is_some(), "the strip shows the new folder");

    harness.get(By::new().role(Role::Button).label("Add a new filter")).click();
    harness.run_steps(4);

    let filter = harness.state().ui.library_category.clone();
    let parent = harness.state().ui.library_user.get(&filter).map(|item| item.parent.clone());

    assert_eq!(parent.as_deref(), Some(folder.as_str()), "the filter goes in the selected folder");
    assert!(shows(&harness, "Absolute"), "an empty rule keeps every entry");

    if let Some(rule) = harness.state_mut().ui.library_user.rules_mut(&filter).and_then(|rules| rules.first_mut()) {
        rule.value = "blur".into();
    }
    harness.run_steps(4);

    assert!(shows(&harness, "Blur"), "Base Name contains blur keeps Blur");
    assert!(!shows(&harness, "Absolute"), "and drops Absolute");

    let (row, tree) = (harness.get(By::new().role(Role::TreeItem).label("Filter")).rect(), harness.get(By::new().label("Library categories")).rect());
    assert!(tree.intersects(row), "the new filter is scrolled into view: {row:?} in {tree:?}");

    harness.get(By::new().role(Role::TreeItem).label("Filter")).scroll_to_me();
    harness.run_steps(2);
    harness.get(By::new().role(Role::TreeItem).label("Filter")).click_secondary();
    harness.run_steps(3);
    harness.get(By::new().role(Role::MenuItem).label("Remove")).click();
    harness.run_steps(4);

    assert!(harness.state().ui.library_user.get(&filter).is_none(), "Remove takes the filter away");
    assert_eq!(harness.state().ui.library_category, folder, "the row before it is selected");
}

/// Filter by type keeps the entries of the checked graph types from the whole library, leaving the category.
#[test]
fn filter_by_type_keeps_the_checked_graph_types() {
    let mut state = UiState::default();
    state.library_category = "Atomic nodes".into();
    let mut harness = harness_with(state);

    harness.get(By::new().role(Role::Button).label("Filter")).click();
    harness.run_steps(3);
    harness.get(By::new().role(Role::MenuItemCheckBox).label("Functions")).click();
    harness.run_steps(4);

    assert!(harness.state().ui.library_types.functions);
    assert_eq!(harness.state().ui.library_category, "", "a type shows its entries from the whole library");
    assert!(!shows(&harness, "Levels"), "a material node is not a function entry");
}

#[test]
fn the_strip_trims_folder_names_and_rejects_empty_edits() {
    let mut harness = wide_harness();

    harness.get(By::new().role(Role::Button).label("Add folder")).click();
    harness.run_steps(4);
    let folder = harness.state().ui.library_category.clone();
    let original = harness.state().ui.library_user.get(&folder).expect("folder").name.clone();

    for (text, expected) in [("   ", original.as_str()), ("  Patterns  ", "Patterns"), ("   ", "Patterns")] {
        harness.get(By::new().role(Role::TextInput).label("Name")).click();
        harness.step();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.step();
        harness.event(egui::Event::Text(text.into()));
        harness.step();
        harness.key_press(egui::Key::Enter);
        harness.run_steps(4);

        assert_eq!(harness.state().ui.library_user.get(&folder).expect("folder").name, expected);
    }
}

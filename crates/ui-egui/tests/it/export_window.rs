//! The Export window: opened from the Explorer, its draft against Close and Save settings, the outputs table and the
//! published material

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, Queryable};
use materialcraft_ui_egui::{MaterialCraftApp, UiState};

fn harness() -> Harness<'static, MaterialCraftApp> {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default());
    app.ui.dock.close(materialcraft_ui_egui::docking::Panel::Library);
    let mut harness = Harness::builder().with_size(vec2(1600.0, 960.0)).with_pixels_per_point(1.0).build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    harness.run_steps(6);
    harness
}

fn open_from_the_graph_menu(harness: &mut Harness<'static, MaterialCraftApp>, item: &str) {
    let graph = harness.state().session.graph().unwrap().name.clone();
    harness.get(By::new().role(Role::TreeItem).label(graph.as_str())).click_secondary();
    harness.run_steps(3);

    harness.get(By::new().role(Role::MenuItem).label(item)).click();
    harness.run_steps(3);
}

fn pattern_field(harness: &Harness<'static, MaterialCraftApp>) -> String {
    harness.state().ui.export_draft.as_ref().map(|draft| draft.pattern.clone()).unwrap_or_default()
}

/// Open the choices of the control named `name` and pick the one named `choice`
fn pick(harness: &mut Harness<'static, MaterialCraftApp>, name: &str, choice: &str) {
    harness.get_all(By::new().label(name)).next().unwrap().click();
    harness.run_steps(2);
    harness.get(By::new().role(Role::ListBoxOption).label(choice)).click();
    harness.run_steps(2);
}

#[test]
fn close_drops_the_windows_changes_and_save_settings_keeps_them() {
    let mut harness = harness();
    open_from_the_graph_menu(&mut harness, "Export outputs...");
    let saved = harness.state().ui.export.pattern.clone();

    harness.state_mut().ui.export_draft.as_mut().unwrap().pattern = "$(identifier)".into();
    harness.run_steps(2);
    assert_eq!(pattern_field(&harness), "$(identifier)");
    // The footer's Close, after the title bar's
    harness.get_all(By::new().role(Role::Button).label("Close")).last().unwrap().click();
    harness.run_steps(3);
    assert!(!harness.state().ui.windows.export);
    assert!(harness.state().ui.export_draft.is_none(), "Close drops the draft");
    assert_eq!(harness.state().ui.export.pattern, saved, "Close forgets the change");

    open_from_the_graph_menu(&mut harness, "Export outputs...");
    assert_eq!(pattern_field(&harness), saved, "the window starts from the saved settings");
    harness.state_mut().ui.export_draft.as_mut().unwrap().pattern = "$(identifier)".into();
    harness.run_steps(2);
    harness.get(By::new().role(Role::Button).label("Save settings")).click();
    harness.run_steps(3);
    assert_eq!(harness.state().ui.export.pattern, "$(identifier)");
    assert!(harness.state().ui.windows.export, "Save settings keeps the window open");

    // A close by any route drops the draft, not only the Close button
    harness.state_mut().ui.export_draft.as_mut().unwrap().pattern = "$(graph)_$(usage)".into();
    harness.run_steps(2);
    harness.key_press(egui::Key::Escape);
    harness.run_steps(3);
    assert!(!harness.state().ui.windows.export);
    assert!(harness.state().ui.export_draft.is_none(), "Escape drops the draft too");
    assert_eq!(harness.state().ui.export.pattern, "$(identifier)");
}

#[test]
fn export_tabs_share_the_action_cursor_on_selected_and_unselected_pages() {
    let mut h = harness();
    open_from_the_graph_menu(&mut h, "Export outputs...");
    h.get_by_role_and_label(Role::Button, "All").hover();
    h.run_steps(3);
    let button = h.output().platform_output.cursor_icon;
    assert_ne!(button, egui::CursorIcon::Default);
    for label in ["Textures", "Batch textures", "MaterialX", "MCMAT"] {
        h.get_by_role_and_label(Role::Tab, label).hover();
        h.run_steps(3);
        assert_eq!(h.output().platform_output.cursor_icon, button, "{label}");
    }
}

#[test]
fn select_outputs_and_override_their_color_space() {
    let mut harness = harness();
    open_from_the_graph_menu(&mut harness, "Export outputs...");
    let graph = harness.state().session.graph().unwrap().name.clone();

    harness.get(By::new().role(Role::Button).label("None")).click();
    harness.run_steps(2);
    let draft = harness.state().ui.export_draft.clone().unwrap();
    assert!(!draft.skipped_outputs.is_empty() && draft.skipped_outputs.iter().all(|key| key.starts_with(&format!("{graph}/"))));

    harness.get(By::new().role(Role::CheckBox).label(graph.as_str())).click();
    harness.run_steps(2);
    assert!(harness.state().ui.export_draft.as_ref().unwrap().skipped_outputs.is_empty(), "the graph's check checks all its outputs");

    // Start with nothing selected so All has to restore the outputs.
    harness.get(By::new().role(Role::Button).label("None")).click();
    harness.run_steps(2);
    assert_eq!(harness.state().ui.export_draft.as_ref().unwrap().skipped_outputs, draft.skipped_outputs);
    harness.get(By::new().role(Role::Button).label("All")).click();
    harness.run_steps(2);
    assert!(harness.state().ui.export_draft.as_ref().unwrap().skipped_outputs.is_empty());

    let graph = harness.state().session.graph().unwrap().sbs_path();
    let key = materialcraft_ui_egui::export::output_key(&graph, "height");

    pick(&mut harness, "height color space", "Raw");
    let draft = harness.state().ui.export_draft.as_ref().unwrap();
    assert_eq!(draft.color_spaces.get(&key), Some(&materialcraft_engine::ColorSpace::Raw));

    pick(&mut harness, "height color space", "Automatic");
    let draft = harness.state().ui.export_draft.as_ref().unwrap();
    assert!(!draft.color_spaces.contains_key(&key));
}

#[test]
fn publishes_the_graph_chosen_in_the_dialog() {
    let folder = tempfile::tempdir().unwrap();
    let archive = folder.path().join("picked.mcmat");
    let mut harness = harness();
    let mut other = harness.state().session.graph().unwrap().clone();
    other.name = "Chosen".into();
    other.folder = "Materials".into();
    harness.state_mut().session.pkg.graphs.push(other);
    harness.run_steps(5);
    open_from_the_graph_menu(&mut harness, "Export material...");
    pick(&mut harness, "Root graph", "Materials/Chosen");
    harness.state_mut().ui.export_draft.as_mut().unwrap().material.archive = archive.to_string_lossy().into_owned();
    harness.get(By::new().role(Role::Button).label("Export")).click();
    // The queue runs on the app's inline jobs: the archive is written within the frames that drain the result
    harness.run_steps(5);
    assert!(archive.exists(), "the export wrote the archive");
    // The app hands its toasts to the notice center, which shows them
    assert!(harness.query_all_by_label_contains("Material exported").next().is_some(), "the finished export toasts");
    let (package, entry) = materialcraft_engine::formats::material::read_material(&std::fs::read(archive).unwrap()).unwrap();
    assert_eq!(package.graph(entry).unwrap().sbs_path(), "Chosen");
    assert_ne!(harness.state().session.graph().unwrap().name, "Chosen");
}

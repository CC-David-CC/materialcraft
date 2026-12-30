//! Menu bar test for About credits.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT, Queryable};
use materialcraft_ui_egui::{MaterialCraftApp, UiState};

fn harness() -> Harness<'static, MaterialCraftApp> {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default());

    // Use a small graph to keep menu tests quick on busy runners
    app.session.graph_mut().unwrap().size = [4; 2];
    app.apply_prefs();
    app.ui.windows.home = false;

    let mut harness = Harness::builder().with_size(vec2(1600.0, 960.0)).with_pixels_per_point(1.0).build_eframe(move |cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    harness.run_steps(6);
    harness
}

/// Opens the menu titled `menu` and picks its row whose name holds `item`.
fn choose(harness: &mut Harness<'static, MaterialCraftApp>, menu: &str, item: &str) {
    harness.get(By::new().role(Role::MenuItem).label(menu)).click();
    harness.run_steps(3);

    let rows = [Role::MenuItem, Role::MenuItemCheckBox, Role::MenuItemRadio];
    harness.get_all(By::new().label_contains(item)).find(|node| rows.contains(&node.accesskit_node().role())).expect("the menu lists the item").click();
    harness.run_steps(3);
}

#[test]
fn about_lists_the_contributor_missing_from_the_empty_credits() {
    let mut harness = harness();

    choose(&mut harness, "Help", "About MaterialCraft");
    harness.get_by_label("Contributors").click();
    harness.run_steps(4);

    assert!(harness.query_by_label("@dylanmtaylor").is_some());
}

//! Node cards report the size and format of the actual cooked image.
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{By, NodeT, Queryable},
};
use materialcraft_engine::core::NodeId;
use materialcraft_ui_egui::{MaterialCraftApp, UiState};
use serde_json::json;

fn harness(size: [u32; 2], ui: UiState) -> (Harness<'static, MaterialCraftApp>, NodeId) {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), ui);
    app.run("graph.size", json!({"width": size[0], "height": size[1]})).unwrap();
    app.ui.graph_camera.zoom = 1.0;
    app.ui.library_category = "Graph items".into();
    let id = NodeId(app.run("graph.node.add", json!({"def":"uniform"})).unwrap()["id"].as_u64().unwrap());
    app.apply_prefs();
    app.session.cook();
    let mut h = Harness::builder()
        .with_size(vec2(1600.0, 960.0))
        .with_step_dt(1.0 / 60.0)
        .with_context_setup(|ctx| {
            MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
        })
        .build_ui_state(
            |ui, app: &mut MaterialCraftApp| {
                app.step(&ui.ctx().clone());
                app.draw(ui);
            },
            app,
        );
    h.run_steps(10);
    (h, id)
}

/// The node card's footer caption, which the node publishes as its accessible description.
fn footer(h: &Harness<'static, MaterialCraftApp>) -> String {
    let node = h.get(By::new().role(egui::accesskit::Role::GraphicsObject).label("Uniform color"));
    node.accesskit_node().description().map(|text| text.to_string()).unwrap_or_default()
}

#[test]
fn an_old_preview_preference_cannot_override_the_authored_parent() {
    let ui: UiState = serde_json::from_value(json!({"prefs": {"previewSize": 64}})).unwrap();
    let (h, id) = harness([1024, 512], ui);
    let img = h.state().session.cooked.image(id, 0).unwrap();
    assert_eq!([img.width(), img.height()], [1024, 512]);
    let full = h.state().session.cook_full(0);
    let exported = full.image(id, 0).unwrap();
    assert_eq!([img.width(), img.height()], [exported.width(), exported.height()]);
    let footer = footer(&h);
    assert!(footer.contains("1024x512") && footer.contains(h.state().session.graph().unwrap().format.bits()), "{footer}");
    assert!(!footer.contains("Preview"), "{footer}");
}

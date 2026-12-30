//! Parent size drives the cooked material maps and the texture displayed in the 2D view.
use egui::{accesskit::Role, vec2};
use egui_kittest::{
    Harness,
    kittest::{By, Queryable},
};
use materialcraft_ui_egui::{MaterialCraftApp, UiState, control, graph, view2d};
use serde_json::json;

fn app() -> MaterialCraftApp {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.run("file.new", json!({"template": "empty", "size": 256})).unwrap();
    let node = app.run("graph.node.add", json!({"def": "uniform", "params": {"color_mode": false}})).unwrap()["id"].as_u64().unwrap();
    let usage = materialcraft_engine::core::ComponentUsage::index("baseColor");
    app.run("graph.node.add", json!({"def": "output", "params": {"usage": usage}, "connectFrom": {"node": node}})).unwrap();
    app.run("view.2d", json!({"node": node})).unwrap();
    app.session.cook();
    app
}

fn harness() -> Harness<'static, MaterialCraftApp> {
    Harness::builder()
        .with_context_setup(|ctx| {
            MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
        })
        .with_size(vec2(2000.0, 800.0))
        .build_ui_state(
            |ui, app: &mut MaterialCraftApp| {
                app.apply_prefs();
                ui.columns(2, |columns| {
                    graph::show(app, &mut columns[0]);
                    view2d::show(app, &mut columns[1]);
                });
            },
            app(),
        )
}

fn assert_shown(app: &MaterialCraftApp, size: (u32, u32)) {
    let (_, image) = app.session.view2d_image().unwrap();
    assert_eq!((image.width(), image.height()), size);
    assert_eq!(app.view2d.shown.as_ref().map(|(w, h, _)| (*w, *h)), Some(size));
}

#[test]
fn selecting_4k_cooks_and_displays_4k_material_maps() {
    let mut h = harness();
    h.input_mut().max_texture_side = Some(4096);

    // The split view folds the parent size controls into a popover
    h.get(By::new().role(Role::Button).label("Show the parent size")).click();
    h.run_steps(2);

    // Open the popup and lay out its options before targeting the row
    h.get(By::new().role(Role::ComboBox).label("Parent width")).click();
    h.run_steps(2);
    h.get(By::new().role(Role::ListBox).label("Parent width")).hover();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, -4.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
    h.get(By::new().role(Role::ListBoxOption).label("4096")).click();
    h.step();

    // The selection commits on release, even while the views are still repainting
    assert_eq!(h.state().session.graph().unwrap().parent_size_px(), [4096, 4096]);
    h.state_mut().session.cook();
    h.step();

    assert_shown(h.state(), (4096, 4096));
    let maps = h.state().session.material_maps();
    assert!(!maps.is_empty());
    assert!(maps.iter().all(|(_, img)| (img.width(), img.height()) == (4096, 4096)));
    assert!(h.query_by_label("Preview resolution").is_none());

    // A smaller graphics device still displays the full cooked source
    h.input_mut().max_texture_side = Some(2048);
    h.step();
    assert_shown(h.state(), (4096, 4096));
}

#[test]
fn four_k_preview_refreshes_texture_after_size_change() {
    let mut h = harness();
    h.input_mut().max_texture_side = Some(4096);
    let node = h.state().session.view2d.node.unwrap();
    for (w, hgt) in [(4096, 4096), (256, 512)] {
        h.state_mut().run("graph.size", json!({"width": w, "height": hgt})).unwrap();
        h.state_mut().session.cook();
        // The texture must refresh even when a result reuses the previous key.
        h.state_mut().session.cooked.nodes.get_mut(&node).unwrap().key = 0;
        h.step();
        assert_shown(h.state(), (w, hgt));
    }
}

#[test]
fn command_resolution_survives_preferences_and_invalid_requests() {
    let mut app = app();
    let ctx = egui::Context::default();
    for (w, h) in [(4096, 1024), (256, 512)] {
        let response = control::handle(&mut app, &ctx, "command.run", &json!({"id": "graph.size", "params": {"width": w, "height": h}}));
        assert_eq!(response["ok"], true);
        app.apply_prefs();
        assert_eq!(app.session.graph().unwrap().size_px(), [w, h]);
    }
    assert!(app.run("graph.size", json!({})).is_none());
    assert!(app.run("view.previewSize", json!({"size": 64})).is_none());
    assert_eq!(app.session.graph().unwrap().size_px(), [256, 512]);
}

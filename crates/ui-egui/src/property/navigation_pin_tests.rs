//! Navigation markers are selected on a canvas. The Properties lock is a separate operation.

use crate::{MaterialCraftApp, UiState, docking::Panel};
use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::{
    Harness,
    kittest::{NodeT as _, Queryable},
};
use materialcraft_engine::{GraphTarget, core::NodeId};
use serde_json::json;

fn panel(app: MaterialCraftApp) -> Harness<'static, MaterialCraftApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(360.0, 650.0))
        .with_context_setup(|ctx| {
            MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
        })
        .build_ui_state(|ui, app| super::show(app, ui), app);
    harness.run();
    harness
}

#[test]
fn reselected_marker_reveals_its_own_description_and_undo_restores_the_canvas() {
    for kind in ["material", "function", "value_processor", "fx_map"] {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        match kind {
            "material" => {}
            "function" => {
                app.run("file.new", json!({"kind": "function"})).unwrap();
                app.function_editor = Some(crate::function::FunctionEditor::standalone(app.session.graph));
            }
            _ => {
                // A marker on the parent may have exactly the same id as its embedded counterpart
                app.run("graph.pin.add", json!({"description":"Parent"})).unwrap();
                let owner = NodeId(app.run("graph.node.add", json!({"def":kind})).unwrap()["id"].as_u64().unwrap());
                if kind == "fx_map" {
                    app.pattern_editor = Some(crate::pattern::PatternEditor::new(app.session.graph, owner));
                } else {
                    let target = crate::function::FunctionTarget::Parameter("function".into());
                    app.function_editor = Some(crate::function::FunctionEditor::new(app.session.graph, owner, target));
                }
            }
        }
        let canvas = crate::annotation::target(&app);
        crate::annotation::activate(&mut app, canvas.clone());

        // Editing the description with snapping on must not reposition an off-grid pin
        let id = app.run("graph.pin.add", json!({"description":"Start","at":[41,23],"snapToGrid":false})).unwrap()["id"].clone();
        app.run("graph.annotation.select", json!({})).unwrap();
        let select = json!({"kind":"pin","id":id});
        app.run("graph.annotation.select", select.clone()).unwrap();
        crate::view3d::inspect(&mut app, crate::view3d::Subject::Camera);
        app.ui.dock.close(Panel::Properties);
        app.run("graph.annotation.select", select).unwrap();

        assert!(app.ui.dock.is_visible(Panel::Properties), "{kind}");
        assert!(crate::view3d::inspected(&app).is_none(), "{kind}");
        let original = app.session.pkg.clone();
        let mut h = panel(app);
        let field = h.get_by_role_and_label(Role::MultilineTextInput, "Description");

        assert_eq!(field.value().as_deref(), Some("Start"), "{kind}");
        field.click();
        h.run();
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(Event::Text("Review".into()));
        h.run();
        h.event(Event::Text(" point".into()));
        h.run();
        h.key_press(Key::Tab);
        h.run();

        let session = &h.state().session;
        let items = canvas.items(session).unwrap();

        assert_eq!(items.pins[0].name, "Review point", "{kind}");
        assert_eq!(items.pins[0].pos, [41.0, 23.0]);
        if canvas != materialcraft_engine::AnnotationTarget::Graph {
            assert_eq!(session.graph().unwrap().pins[0].name, "Parent");
        }
        h.state_mut().run("edit.undo", json!({})).unwrap();

        assert_eq!(h.state().session.pkg, original, "{kind}");
    }
}

#[test]
fn locked_marker_in_another_document_cannot_edit_the_active_marker_with_the_same_id() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let original = GraphTarget::active(&app.session);
    let id = app.run("graph.pin.add", json!({"description":"First"})).unwrap()["id"].clone();
    assert!(super::toggle_pin(&mut app));
    let mut h = panel(app);
    h.state_mut().run("file.new", json!({"name":"Other","template":"empty","newPackage":true})).unwrap();
    let other = h.state_mut().run("graph.pin.add", json!({"description":"Second"})).unwrap()["id"].clone();
    assert_eq!(other, id);
    h.run();

    let field = h.get_by_role_and_label(Role::MultilineTextInput, "Description");
    assert_eq!(field.value().as_deref(), Some("First"));
    assert!(field.accesskit_node().is_disabled());
    h.event(Event::Text("More".into()));
    h.run();
    let session = &h.state().session;
    assert_eq!(original.get(session).unwrap().pins[0].name, "First");
    assert_eq!(session.graph().unwrap().pins[0].name, "Second");
    assert!(!super::toggle_pin(h.state_mut()));
    h.run();
    assert_eq!(h.get_by_role_and_label(Role::MultilineTextInput, "Description").value().as_deref(), Some("Second"));
}

#[test]
fn editing_a_pinned_marker_explicitly_keeps_changes_and_undo_with_its_original_owner() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let owner = GraphTarget::active(&app.session);
    app.run("graph.pin.add", json!({"description":"Original"})).unwrap();
    assert!(super::toggle_pin(&mut app));
    app.run("file.new", json!({"name":"Other","template":"empty","newPackage":true})).unwrap();
    app.run("graph.pin.add", json!({"description":"Active"})).unwrap();
    let mut h = panel(app);
    h.get_by_label("Edit pinned annotation").click();
    h.run();
    let field = h.get_by_role_and_label(Role::MultilineTextInput, "Description");
    assert!(!field.accesskit_node().is_disabled());
    field.click();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("Changed".into()));
    h.run();
    h.key_press(Key::Tab);
    h.run();
    assert_eq!(owner.get(&h.state().session).unwrap().pins[0].name, "Changed");
    assert_eq!(h.state().session.graph().unwrap().pins[0].name, "Active");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(owner.get(&h.state().session).unwrap().pins[0].name, "Original");
    assert_eq!(h.state().session.graph().unwrap().pins[0].name, "Active");
}

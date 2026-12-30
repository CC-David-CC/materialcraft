//! Typed text in the Properties panel reaches the target it was typed for (review on #347): attribute text is
//! committed when its inspector goes away or the window closes, and a function's unapplied JSON stays with its graph.

use crate::{MaterialCraftApp, UiState};
use craft_ui::shell::embed::CloseDecision;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT as _, Queryable};
use materialcraft_engine::GraphTarget;
use materialcraft_engine::core::{FunctionGraph, NodeId};
use serde_json::json;

/// The Properties panel, run as a frame runs it: the per-frame step, the panel, then the check after drawing.
fn panel(app: MaterialCraftApp) -> Harness<'static, MaterialCraftApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(320.0, 1200.0))
        .with_context_setup(|ctx| {
            MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
        })
        .build_ui_state(
            |ui, app: &mut MaterialCraftApp| {
                crate::edit_commit::step_pending_text(app);
                super::show(app, ui);
                crate::edit_commit::pending_text_drawn(app, ui.ctx());
            },
            app,
        );
    harness.run();
    harness
}

/// A one-line or multi-line text field (a field with `lines` reports the multi-line role).
fn is_text_input(role: Role) -> bool {
    matches!(role, Role::TextInput | Role::MultilineTextInput)
}

/// Types `text` into the text field labelled `label`, without leaving it.
fn type_into(harness: &mut Harness<'static, MaterialCraftApp>, label: &str, text: &str) {
    harness.get_all(By::new().label(label)).find(|node| is_text_input(node.accesskit_node().role())).expect("the field").click();
    harness.run();
    harness.event(egui::Event::Text(text.into()));
    harness.run();
}

#[test]
fn a_folder_description_typed_is_kept_when_another_target_is_inspected() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let path = app.run("folder.create", json!({"name": "Stuff"})).unwrap()["folder"].as_str().unwrap().to_owned();
    app.inspected_folder = Some((app.session.document_id, path.clone()));
    let mut harness = panel(app);
    type_into(&mut harness, "Description", "Typed");

    // The inspector moves to the graph while the field still has focus: no blur reaches the field.
    harness.state_mut().inspected_folder = None;
    harness.run();

    let app = harness.state();
    assert_eq!(app.session.pkg.folder_descriptions.get(&path).map(String::as_str), Some("Typed"));
    assert!(app.pending_text.is_none());
}

#[test]
fn closing_the_window_commits_a_typed_label_and_asks_to_save() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.session.modified = false;
    let mut harness = panel(app);
    type_into(&mut harness, "Label", "Typed");

    let app = harness.state_mut();
    assert_eq!(crate::unsaved::close_requested(app), CloseDecision::Hold, "the typed label makes the package modified");
    assert_eq!(app.session.graph().unwrap().attributes.label, "Typed");
}

#[test]
fn unapplied_function_json_is_not_shown_in_another_graph() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let active = GraphTarget::active(&app.session);
    let other = GraphTarget { graph: active.graph + 1, ..active };
    app.function_json.insert((other, NodeId(1), "p".into()), "typed in another graph".into());
    let harness = function_card(app);

    let field = harness.get_all(By::new().label("Function JSON")).find(|node| is_text_input(node.accesskit_node().role())).expect("the field");
    let shown = field.accesskit_node().value().unwrap_or_default();
    assert!(!shown.contains("typed in another graph"), "the card shows another graph's draft: {shown}");
}

/// The function card of parameter `p` of node 1 in the active graph, with its text editor open.
fn function_card(app: MaterialCraftApp) -> Harness<'static, MaterialCraftApp> {
    let function = FunctionGraph::default();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(320.0, 1200.0))
        .with_context_setup(|ctx| {
            MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
        })
        .build_ui_state(move |ui, app: &mut MaterialCraftApp| super::function_card::show(app, ui, NodeId(1), "p", &function), app);
    harness.run();
    assert!(harness.query_by_label("Function JSON").is_none());
    harness.get_by_role_and_label(Role::Button, "Edit function as text").click();
    harness.run();
    harness
}

#[test]
fn editing_and_reverting_function_json_keeps_another_graphs_draft() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let active = GraphTarget::active(&app.session);
    let other = (GraphTarget { graph: active.graph + 1, ..active }, NodeId(1), "p".to_string());
    app.function_json.insert(other.clone(), "typed in another graph".into());
    let mut harness = function_card(app);

    type_into(&mut harness, "Function JSON", " ");
    let mine = (active, NodeId(1), "p".to_string());
    assert!(harness.state().function_json.contains_key(&mine), "the shown graph has its own draft");
    assert_eq!(harness.state().function_json.get(&other).map(String::as_str), Some("typed in another graph"), "typing here keeps the other draft");

    harness.get_by_label("Revert").click();
    harness.run();
    let drafts = &harness.state().function_json;
    assert!(!drafts.contains_key(&mine), "Revert drops the shown draft");
    assert_eq!(drafts.get(&other).map(String::as_str), Some("typed in another graph"), "Revert keeps the other graph's draft");
}

#[test]
fn a_field_holding_typed_text_lets_the_window_go_idle() {
    let app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let mut harness = panel(app);
    // Typing runs the harness until no frame is asked for: a field that asks for every frame never gets there.
    type_into(&mut harness, "Label", "Typed");
    assert!(harness.try_run().is_ok(), "the window keeps repainting while the field is shown");
    assert!(harness.state().pending_text.is_some(), "the text stays held while its field is shown");
}

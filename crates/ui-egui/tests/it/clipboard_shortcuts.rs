//! Copy, Cut and Paste of graph nodes through platform clipboard events

use egui::{Event, OutputCommand, vec2};
use egui_kittest::Harness;
use materialcraft_ui_egui::{MaterialCraftApp, UiState};
use serde_json::json;

/// Two wired nodes, both selected, in the whole window with the runtime installed
fn harness() -> Harness<'static, MaterialCraftApp> {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.session.graph_mut().unwrap().size = [5; 2];
    let source = app.run("graph.node.add", json!({"def": "uniform", "at": [0, 0]})).unwrap()["id"].as_u64().unwrap();
    let levels = app.run("graph.node.add", json!({"def": "levels", "connectFrom": {"node": source}})).unwrap()["id"].as_u64().unwrap();
    app.run("graph.select", json!({"ids": [source, levels]})).unwrap();

    let mut harness = Harness::builder().with_size(vec2(1600.0, 960.0)).build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    harness.run_steps(8);
    harness
}

/// The text the last frame offered to the system clipboard
fn copied_text(harness: &Harness<'static, MaterialCraftApp>) -> String {
    harness
        .output()
        .platform_output
        .commands
        .iter()
        .find_map(|command| if let OutputCommand::CopyText(text) = command { Some(text.clone()) } else { None })
        .expect("a node copy fills the system clipboard, so the desktop's Paste key sends an event")
}

/// Steps the frame an event arrives in and the next: the runtime hands a frame's fired commands to the app before the
/// next frame (`embed::before_input`), and the app runs them there.
fn deliver(harness: &mut Harness<'static, MaterialCraftApp>) {
    harness.run_steps(2);
}

fn node_count(harness: &Harness<'static, MaterialCraftApp>) -> usize {
    harness.state().session.graph().unwrap().nodes.len()
}

fn wire_count(harness: &Harness<'static, MaterialCraftApp>) -> usize {
    harness.state().session.graph().unwrap().connections.len()
}

#[test]
fn desktop_clipboard_events_copy_paste_and_cut_nodes_with_their_wires() {
    let mut harness = harness();
    harness.event(Event::Copy);
    deliver(&mut harness);
    assert!(harness.state().session.clipboard.is_some(), "the desktop's Copy event copies the nodes");
    let payload = copied_text(&harness);
    assert_eq!(serde_json::from_str::<serde_json::Value>(&payload).unwrap()["nodes"].as_array().unwrap().len(), 2);

    harness.event(Event::Paste(payload));
    deliver(&mut harness);
    assert_eq!((node_count(&harness), wire_count(&harness)), (4, 2));

    harness.state_mut().ui.shortcut_overrides.insert("edit.cut", vec!["Cmd+X".into()]);
    harness.state_mut().apply_prefs();
    harness.run_steps(2);
    harness.event(Event::Cut);
    deliver(&mut harness);
    assert_eq!(node_count(&harness), 2);

    harness.event(Event::Paste(copied_text(&harness)));
    deliver(&mut harness);
    assert_eq!((node_count(&harness), wire_count(&harness)), (4, 2));

    harness.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(node_count(&harness), 2);
    harness.state_mut().run("edit.redo", json!({})).unwrap();
    assert_eq!(node_count(&harness), 4);
}

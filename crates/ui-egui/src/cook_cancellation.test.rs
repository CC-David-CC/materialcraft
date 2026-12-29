use super::*;
use materialcraft_engine::eval::Cooked;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

fn waiting() -> (MaterialCraftApp, mpsc::Sender<Result<PreviewCook, String>>, Arc<AtomicBool>) {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    app.session.cook();
    app.session.cooked.ms = 123.0;
    let (tx, rx) = mpsc::channel();
    let flag = Arc::new(AtomicBool::new(false));
    app.cooker.rx = Some(rx);
    app.cooker.epoch = app.session.cook_epoch;
    app.cooker.cancel = Some(flag.clone());
    (app, tx, flag)
}

fn packed_height(app: &mut MaterialCraftApp) -> materialcraft_engine::Result<materialcraft_engine::MaterialSource> {
    let graph = app.session.graph_mut()?;
    graph.size = [4; 2];
    let input = graph.add_node("uniform", [0.0; 2]);
    let node = graph.add_node("output", [0.0; 2]);
    graph.connect(input, "output", node, "input")?;
    graph.node_mut(node)?.set_usage_bindings(vec![materialcraft_engine::core::UsageBinding {
        name: "height".into(),
        components: Some("R".into()),
        color_space: None,
    }]);
    Ok(materialcraft_engine::MaterialSource { graph: app.session.graph, node, port: "output".into() })
}

#[test]
fn changing_the_cache_allowance_rejects_the_first_in_flight_packed_preview() {
    let (mut app, tx, flag) = waiting();
    packed_height(&mut app).unwrap();
    let session = &mut app.session;
    let stale =
        PreviewCook::run(&session.pkg, session.graph, &session.material_preview.graphs(), &materialcraft_engine::eval::Options::new(&|_| None), &session.cache);
    assert!(stale.cooked.material_bytes() > 0);
    assert_eq!(session.cooked.material_bytes(), 0);
    materialcraft_engine::execute(session, "session.resources", &serde_json::json!({"cacheMib": 0})).unwrap();
    assert_ne!(session.cook_epoch, app.cooker.epoch);
    assert!(session.dirty);

    tx.send(Ok(stale)).unwrap();
    drive(&mut app, &egui::Context::default());
    assert!(flag.load(Ordering::Relaxed));
    assert_eq!(app.session.cooked.material_bytes(), 0);
    assert_eq!(app.session.cache.lock().unwrap().bytes(), 0);
}

#[test]
fn synchronous_fallback_prepares_the_pinned_packed_preview_and_reports_failure() {
    use materialcraft_engine::core::MaterialChannel;
    use serde_json::json;

    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    let source = packed_height(&mut app).unwrap();
    assert!(crate::view3d::toggle_pin(&mut app));
    app.run("file.new", json!({"name":"Other", "template":"empty"})).unwrap();
    assert_ne!(app.session.graph, source.graph);
    app.session.graph_mut().unwrap().size = [4; 2];
    cook_here(&mut app);
    assert!(app.session.channel_output(MaterialChannel::Height, &source).is_some());

    materialcraft_engine::execute(&mut app.session, "session.resources", &json!({"cacheMib": 0})).unwrap();
    cook_here(&mut app);
    assert!(app.session.channel_error(MaterialChannel::Height, &source).is_some());
    assert!(app.toasts.iter().any(|toast| toast.error && toast.text.contains("budget")));
    assert_eq!(app.session.log.iter().filter(|line| line.contains("budget")).count(), 1);
}

#[test]
fn rapid_edits_wait_for_the_cancelled_worker() {
    let (mut app, tx, flag) = waiting();
    app.session.dirty = true;
    for _ in 0..20 {
        drive(&mut app, &egui::Context::default());
        assert!(app.session.dirty, "a second worker started before the first ended");
        assert!(flag.load(Ordering::Relaxed));
        assert!(Arc::ptr_eq(app.cooker.cancel.as_ref().unwrap(), &flag));
    }
    tx.send(Ok(PreviewCook { cooked: Cooked { cancelled: true, ..Default::default() }, ..Default::default() })).unwrap();
    drive(&mut app, &egui::Context::default());
    assert!(!app.session.dirty, "latest snapshot should start once the worker ends");
    assert_eq!(app.session.cooked.ms, 123.0, "partial results replaced the display");
}

#[test]
fn ready_results_are_discarded_when_an_edit_is_pending() {
    let (mut app, tx, _) = waiting();
    tx.send(Ok(PreviewCook { cooked: Cooked { ms: 7.0, ..Default::default() }, ..Default::default() })).unwrap();
    app.session.dirty = true;
    drive(&mut app, &egui::Context::default());
    assert_eq!(app.session.cooked.ms, 123.0);
    assert!(!app.session.dirty);
}

#[test]
fn cancelling_a_finished_worker_keeps_the_displayed_preview() {
    let (mut app, tx, flag) = waiting();
    tx.send(Ok(PreviewCook { cooked: Cooked { ms: 7.0, ..Default::default() }, ..Default::default() })).unwrap();

    cancel(&mut app);
    drive(&mut app, &egui::Context::default());

    assert!(flag.load(Ordering::Relaxed));
    assert_eq!(Arc::strong_count(&flag), 1, "the settled cooker releases the cancellation flag");
    assert_eq!(app.session.cooked.ms, 123.0);
    assert!(!app.cooker.busy());
    assert!(!app.session.dirty);
}

#[test]
fn cancelling_without_a_worker_keeps_pending_work() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    app.session.dirty = true;

    cancel(&mut app);

    assert!(app.session.dirty);
}

/// Guards Cancel rendering under a capture hold (review on #347): with `cookHold` set and no worker, Cancel is
/// disabled and does nothing, so the shown preview stays usable and a pending cook still runs.
#[test]
fn a_hold_without_a_worker_is_nothing_to_cancel() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    app.session.cook();
    app.session.dirty = true;
    app.cooker.hold = true;
    assert!(app.cooker.busy(), "the hold still shows Computing");
    assert!(!crate::menus::enabled(&app, "ui.cook.cancel"));

    cancel(&mut app);

    assert!(app.session.dirty, "the pending cook is kept");
    assert_eq!(app.cooker.cancelled_preview_epoch, None, "the preview is not marked cancelled");
}

#[test]
fn finished_pictures_show_before_siblings_and_stale_pictures_never_replace_the_preview() {
    let mut session = materialcraft_engine::sample_session();
    session.graph_mut().unwrap().size = [4; 2];
    session.cook();
    let (id, _) = session.view2d_target().unwrap();
    let original = session.cooked.nodes[&id].key;
    let mut updated = session.cooked.nodes[&id].clone();
    updated.key = original.wrapping_add(1);
    let mut app = MaterialCraftApp::headless(session, crate::UiState::default());
    let _worker = app.cooker.hold_worker();
    app.cooker.epoch = app.session.cook_epoch;
    app.session.dirty = false;
    let (send, incoming) = mpsc::channel();
    app.cooker.progress = Some(crate::cook_progress::CookProgress {
        gpu_operations: Default::default(),
        repaint_pending: Default::default(),
        document: app.session.document_id,
        graph: app.session.graph,
        size: [16; 2],
        total: app.session.cooked.nodes.len(),
        screen: None,
        screen_rx: mpsc::channel().1,
        completed: Arc::new(std::sync::atomic::AtomicUsize::new(1)),
        incoming,
        pictures: Default::default(),
    });
    app.session.selection = vec![id];
    let previous = app.session.cooked.nodes.remove(&id).unwrap();
    assert!(crate::toolbar::readout(&app).contains("Selected node: Awaiting result"));
    app.session.cooked.nodes.insert(id, previous);
    assert!(crate::toolbar::readout(&app).contains("Selected node: CPU"));
    app.session.cooked.nodes.get_mut(&id).unwrap().cached = true;
    app.cooker.progress.as_mut().unwrap().screen = Some((id, updated.clone()));
    app.ui.image_camera.fit = true;
    assert!(crate::toolbar::readout(&app).contains("Selected node: CPU"), "the current draft supplied the shown pixels");
    app.ui.image_camera.fit = false;
    assert!(crate::toolbar::readout(&app).contains("Selected node: Cache"), "manual zoom retains the accepted image at equal size");
    app.cooker.progress.as_mut().unwrap().screen = None;
    send.send((id, updated.clone())).unwrap();
    drive(&mut app, &egui::Context::default());
    assert_eq!(display_node(&app, id).unwrap().key, updated.key);
    assert!(!crate::toolbar::readout(&app).contains("Awaiting result"));
    assert_eq!(app.session.cooked.nodes[&id].key, original);

    app.session.document_id += 1;
    assert_eq!(display_node(&app, id).unwrap().key, original);
    app.session.document_id -= 1;
    app.session.cook_epoch = app.session.cook_epoch.wrapping_add(1);
    assert_eq!(display_node(&app, id).unwrap().key, original);
    app.cooker.epoch = app.session.cook_epoch;
    cancel(&mut app);
    assert_eq!(display_node(&app, id).unwrap().key, original);
}

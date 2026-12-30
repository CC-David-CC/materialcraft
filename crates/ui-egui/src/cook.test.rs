#[cfg(test)]
mod cook_tests {
    use crate::MaterialCraftApp;
    use crate::cook::drive;
    use crate::state::UiState;
    use serde_json::json;

    fn unpin_background_image(before_delivery: bool) {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let ctx = egui::Context::default();
        let graph = app.session.graph_mut().unwrap();
        graph.size = [8; 2];
        let source = graph.add_node("uniform", [0.0; 2]);
        app.session.selection = vec![source];

        assert!(crate::view2d::toggle_pin(&mut app));
        app.run("file.new", json!({"name": "Other", "template": "empty"})).unwrap();
        let (pinned, _) = crate::view2d::pinned_source(&app).unwrap();
        assert!(!crate::view3d::cook_graphs(&app).contains(&pinned));
        let background = app.session.cook_full(pinned);
        let (owner, bytes, _) = background.image(source, 0).unwrap().pixel_allocation();
        app.session.cache.lock().unwrap().clear();
        app.session.dirty = false;
        app.cooker.epoch = app.session.cook_epoch;
        let worker = app.cooker.hold_worker();

        if before_delivery {
            assert!(!crate::view2d::toggle_pin(&mut app));
        }

        let result = materialcraft_engine::PreviewCook { graph: app.session.graph, materials: [(pinned, background)].into(), ..Default::default() };
        worker.send(Ok(result)).unwrap();
        drive(&mut app, &ctx);
        if !before_delivery {
            assert!(app.session.preview_cooked(pinned).is_some());
            assert!(!crate::view2d::toggle_pin(&mut app));
        }

        eprintln!("unpin before delivery={before_delivery} source bytes={bytes} retained={}", owner.upgrade().is_some());
        assert!(app.session.preview_cooked(pinned).is_none());
        assert!(owner.upgrade().is_none());
    }

    #[test]
    fn unpin_before_delivery_discards_unused_background_images() {
        unpin_background_image(true);
    }

    #[test]
    fn unpin_after_delivery_discards_unused_background_images() {
        unpin_background_image(false);
    }
}

#[cfg(test)]
mod worker_failure_tests {
    use crate::MaterialCraftApp;
    use crate::cook::{drive, guard};
    use crate::state::UiState;
    use materialcraft_engine::PreviewCook;
    use materialcraft_engine::sample_session;

    fn app() -> MaterialCraftApp {
        let mut session = sample_session();
        session.graph_mut().unwrap().size = [6; 2];
        session.cook();
        MaterialCraftApp::headless(session, UiState::default())
    }

    #[test]
    fn guard_turns_a_panic_into_an_error() {
        let r: Result<u32, String> = guard("test", || -> Result<u32, String> { panic!("boom") });
        let e = r.unwrap_err();
        assert!(e.contains("boom"), "{e}");
        assert_eq!(guard("test", || Ok::<_, String>(7)).unwrap(), 7);
    }

    #[test]
    fn guard_reports_unknown_panic_payload_instead_of_empty() {
        let r: Result<u32, String> = guard("test", || -> Result<u32, String> { std::panic::panic_any(42) });
        let e = r.unwrap_err();
        assert!(e.contains("unknown"), "{e}");
        assert!(!e.trim_end().ends_with(':'), "{e}");
    }

    #[test]
    fn a_panicked_cook_worker_reports_errors_on_every_node() {
        let mut app = app();
        assert!(app.session.cook_failures().0.is_empty());
        let (tx, rx) = std::sync::mpsc::channel::<Result<PreviewCook, String>>();
        app.cooker.rx = Some(rx);
        app.cooker.epoch = app.session.cook_epoch;
        tx.send(Err("boom".into())).unwrap();
        app.session.dirty = false;
        drive(&mut app, &egui::Context::default());
        assert!(!app.cooker.busy());
        let (failed, _) = app.session.cook_failures();
        assert!(!failed.is_empty());
        assert!(failed.iter().all(|(_, e)| e.contains("boom")));
        assert!(app.toasts.iter().any(|t| t.error && t.text.contains("boom")));
    }

    #[test]
    fn a_dead_cook_worker_is_reported_not_silent() {
        let mut app = app();
        let (tx, rx) = std::sync::mpsc::channel::<Result<PreviewCook, String>>();
        app.cooker.rx = Some(rx);
        app.cooker.epoch = app.session.cook_epoch;
        drop(tx);
        app.session.dirty = false;
        drive(&mut app, &egui::Context::default());
        assert!(!app.cooker.busy());
        assert!(app.toasts.iter().any(|t| t.error));
        assert!(!app.session.cook_failures().0.is_empty());
    }
}

#[test]
fn stale_worker_failure_does_not_replace_a_newer_sync_cook() {
    let mut session = materialcraft_engine::sample_session();
    session.graph_mut().unwrap().size = [6; 2];
    session.cook();
    let mut app = crate::MaterialCraftApp::headless(session, crate::UiState::default());
    let (tx, rx) = std::sync::mpsc::channel();
    app.cooker.rx = Some(rx);
    app.cooker.epoch = app.session.cook_epoch.wrapping_sub(1);
    tx.send(Err("stale failure".into())).unwrap();
    let count = app.session.cooked.nodes.len();
    crate::cook::drive(&mut app, &egui::Context::default());
    assert_eq!(app.session.cooked.nodes.len(), count);
    assert!(app.session.cook_failures().0.is_empty());
    assert!(app.toasts.is_empty());
}

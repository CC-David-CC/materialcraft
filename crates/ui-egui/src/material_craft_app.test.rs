#[cfg(test)]
mod lib_tests {
    use crate::MaterialCraftApp;
    use crate::state::UiState;
    use materialcraft_engine::sample_session;
    use serde_json::json;

    #[test]
    fn inspector_state_follows_live_nodes_and_releases_closed_documents() {
        use materialcraft_engine::core::NodeId;
        use std::sync::Arc;

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let original = app.session.document_id;
        let first = app.run("graph.node.add", json!({"def":"levels"})).unwrap();
        let node = NodeId(first["id"].as_u64().unwrap());
        app.controls_for(node).levels_values = true;

        for index in 0..8 {
            app.run("file.new", json!({"name":format!("Other{index}"), "template":"empty", "newPackage":true})).unwrap();
            let document = app.session.document_id;
            let new = app.run("graph.node.add", json!({"def":"levels"})).unwrap();
            let other = NodeId(new["id"].as_u64().unwrap());

            assert!(!app.controls_for(other).levels_values);
            app.controls_for(other).metadata_keys = (0..512).collect();
            let data = Arc::new(craft_imaging::ui::histogram::HistogramData::tone(&[0_u32; 256], craft_imaging::ui::histogram::ChannelColor::default()));
            let histogram = Arc::downgrade(&data);
            app.levels_histograms.insert((index, 0, materialcraft_engine::HistogramChannel::Red), data);

            app.run("package.activate", json!({"document":original})).unwrap();
            app.run("package.close", json!({"document":document,"discard":true})).unwrap();

            assert!(app.controls_for(node).levels_values);
            assert!(app.node_controls.keys().all(|(target, _)| target.document == original));
            assert!(histogram.upgrade().is_none());
        }

        app.run("graph.select", json!({"ids":[node.0]})).unwrap();
        app.run("edit.delete", json!({})).unwrap();

        assert!(app.node_controls.is_empty());
    }

    /// Guards the grid snap size (review on #347): Preferences ▸ Graph's size reaches the engine, a node added with
    /// snapping on rounds to it, and `graph.grid.size` from an agent writes the preference back.
    #[test]
    fn the_grid_size_preference_sets_what_nodes_snap_to() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.ui.prefs.grid_size = 10;
        app.apply_prefs();
        assert_eq!(app.session.grid_size, 10);
        let id = app.run("graph.node.add", json!({"def": "uniform", "at": [19, -14]})).unwrap()["id"].as_u64().unwrap();
        let node = app.session.graph().unwrap().node(materialcraft_engine::core::NodeId(id)).unwrap();
        assert_eq!(node.pos, [20.0, -10.0]);
        app.run("graph.grid.size", json!({"size": 48})).unwrap();
        assert_eq!(app.ui.prefs.grid_size, 48);
    }

    /// Guards the Help menu's, Home's and About's links (review on #347): eframe is built without its `links` feature,
    /// so the desktop install hands URLs to the system's handler; the headless install leaves them in the output, so a
    /// test opens no browser.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_desktop_runtime_opens_links_and_the_headless_one_does_not() {
        let system = || std::sync::Arc::new(craft_window::system::NoWindows);
        assert!(MaterialCraftApp::install_spec(None, system(), true).links.is_some(), "the desktop install opens links");
        assert!(MaterialCraftApp::install_spec(None, system(), false).links.is_none(), "a headless install opens none");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn autosave_leaves_one_snapshot_worker_in_flight() {
        let mut app = MaterialCraftApp::headless(sample_session(), UiState::default());

        // The revision follows edits and undo, not selection.
        let start = app.session.revision();
        app.run("graph.node.add", json!({"def": "levels"})).unwrap();
        let edited = app.session.revision();
        assert_ne!(edited, start, "an edit advances the revision");
        app.run("edit.selectNone", json!({})).unwrap();
        assert_eq!(app.session.revision(), edited, "a selection is no edit");
        app.run("edit.undo", json!({})).unwrap();
        assert_ne!(app.session.revision(), edited, "an undo advances the revision");

        // Jobs that wait for the test: the first backup stays in flight.
        let jobs = std::sync::Arc::new(craft_host::ManualJobs::new());
        app.host = std::sync::Arc::new(MaterialCraftApp::host_builder().jobs(jobs.clone()).build());
        app.ui.prefs.autosave_minutes = 1;
        app.session.modified = true;
        let interval = std::time::Duration::from_secs(60);
        let now = std::time::Instant::now();
        crate::autosave::tick(&mut app, now);
        assert_eq!(jobs.waiting(), 0, "the first tick starts the clock");

        for passed in 1..=3 {
            // A new revision each interval, so only the job in flight holds the next write back.
            app.run("graph.node.add", json!({"def": "levels"})).unwrap();
            crate::autosave::tick(&mut app, now + interval * passed + std::time::Duration::from_secs(1));
            assert_eq!(jobs.waiting(), 1, "one backup write in flight after interval {passed}");
        }

        // Guards the idle window (review on #347): with the backup in flight the timer has no deadline, yet the
        // window keeps waking to take the job's answer.
        let later = now + interval * 3 + std::time::Duration::from_secs(2);
        assert!(app.autosave.deadline(later).is_some_and(|due| due <= later + std::time::Duration::from_secs(1)), "nothing wakes the window");
    }

    /// Guards a stopped agent link (review on #347): once the input an agent queued has run, the window is the
    /// person's again, also when the link that queued it is gone.
    #[test]
    fn agent_input_ends_when_nothing_it_queued_is_left_without_the_link() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let ctx = egui::Context::default();
        MaterialCraftApp::install_headless_runtime(&ctx, None).unwrap();
        app.agent_input = true;
        app.step(&ctx);
        assert!(!app.agent_driven(), "the agent's restriction outlived its input");
    }

    #[test]
    fn copy_and_cut_fill_the_system_clipboard_in_material_and_function_canvases() {
        use crate::function::{FunctionEditor, FunctionTarget};
        use materialcraft_engine::core::{FunctionGraph, NodeId, Value};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let owner = NodeId(app.run("graph.node.add", json!({"def": "pixel_processor"})).unwrap()["id"].as_u64().unwrap());
        let target = materialcraft_engine::FunctionGraphTarget::Parameter { node: owner, parameter: "function".into() };
        app.run("graph.function.set", json!({"target": target, "function": FunctionGraph::constant(Value::Float(0.5))})).unwrap();
        let context = egui::Context::default();

        // `invoke` asks the modality, which reads the window's dialog host
        MaterialCraftApp::install_headless_runtime(&context, None).unwrap();

        crate::menus::invoke(&mut app, &context, "edit.selectAll");
        crate::menus::invoke(&mut app, &context, "edit.copy");
        let material = app.system_clipboard.take().unwrap();
        app.function_editor = Some(FunctionEditor::new(app.session.graph, owner, FunctionTarget::Parameter("function".into())));
        crate::menus::invoke(&mut app, &context, "edit.selectAll");
        crate::menus::invoke(&mut app, &context, "edit.cut");
        let function = app.system_clipboard.take().unwrap();

        assert_eq!(serde_json::from_str::<serde_json::Value>(&material).unwrap()["nodes"].as_array().unwrap().len(), 1);
        assert_eq!(serde_json::from_str::<serde_json::Value>(&function).unwrap(), serde_json::to_value(&app.session.embedded_clipboard).unwrap());
        assert!(app.session.embedded_clipboard.is_some());
    }

    /// Guards the review of #443: a keyboard selection in an embedded editor does not reach `session.selection`, yet it
    /// ends a package inspection as a canvas press does.
    #[test]
    fn a_selection_in_an_embedded_editor_ends_the_package_inspection() {
        use crate::function::{FunctionEditor, FunctionTarget};
        use materialcraft_engine::core::{FunctionGraph, NodeId, Value};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let owner = NodeId(app.run("graph.node.add", json!({"def": "pixel_processor"})).unwrap()["id"].as_u64().unwrap());
        let target = materialcraft_engine::FunctionGraphTarget::Parameter { node: owner, parameter: "function".into() };
        app.run("graph.function.set", json!({"target": target, "function": FunctionGraph::constant(Value::Float(0.5))})).unwrap();
        let context = egui::Context::default();
        MaterialCraftApp::install_headless_runtime(&context, None).unwrap();
        app.session.selection.clear();
        app.function_editor = Some(FunctionEditor::new(app.session.graph, owner, FunctionTarget::Parameter("function".into())));

        let document = app.session.document_id;
        crate::explorer::select(&mut app, crate::explorer::ExplorerTarget::Package { document });
        app.end_inspection_on_selection();

        assert!(app.inspected_package.is_some(), "an unchanged selection keeps the inspection");

        crate::menus::invoke(&mut app, &context, "edit.selectAll");

        assert!(app.session.selection.is_empty(), "the editor's selection is its own");
        app.end_inspection_on_selection();

        assert!(app.inspected_package.is_none(), "the editor's selection ends the inspection");
    }

    #[test]
    fn explicit_reselection_ends_package_inspection() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let node = app.run("graph.node.add", json!({"def": "uniform"})).unwrap()["id"].clone();
        let selection = json!({"ids": [node]});
        app.run("graph.select", selection.clone()).unwrap();
        let document = app.session.document_id;
        crate::explorer::select(&mut app, crate::explorer::ExplorerTarget::Package { document });
        app.end_inspection_on_selection();

        assert_eq!(app.inspected_package, Some(document));

        app.run("graph.select", selection).unwrap();

        assert!(app.inspected_package.is_none());
    }

    #[test]
    fn explicit_pattern_reselection_ends_package_inspection() {
        use materialcraft_engine::core::{NodeId, PatternGraph, PatternNodeKind};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let owner = NodeId(app.run("graph.node.add", json!({"def": "fx_map"})).unwrap()["id"].as_u64().unwrap());
        let pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
        let id = pattern.nodes[0].id;
        app.run("graph.pattern.set", json!({"id": owner, "pattern": pattern})).unwrap();
        app.pattern_editor = Some(crate::pattern::PatternEditor::new(app.session.graph, owner));
        let selection = json!({"pattern": owner, "ids": [id]});
        app.run("graph.select", selection.clone()).unwrap();
        let document = app.session.document_id;
        crate::explorer::select(&mut app, crate::explorer::ExplorerTarget::Package { document });
        app.end_inspection_on_selection();

        assert_eq!(app.inspected_package, Some(document));

        app.run("graph.select", selection).unwrap();

        assert!(app.inspected_package.is_none());
    }

    #[test]
    fn explicit_function_reselection_ends_package_inspection() {
        use crate::function::{FunctionEditor, FunctionTarget};
        use materialcraft_engine::core::{FunctionGraph, NodeId, Value};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let owner = NodeId(app.run("graph.node.add", json!({"def": "pixel_processor"})).unwrap()["id"].as_u64().unwrap());
        let target = materialcraft_engine::FunctionGraphTarget::Parameter { node: owner, parameter: "function".into() };
        let function = FunctionGraph::constant(Value::Float(0.5));
        let id = function.nodes[0].id;
        app.run("graph.function.set", json!({"target": target, "function": function})).unwrap();
        let mut editor = FunctionEditor::new(app.session.graph, owner, FunctionTarget::Parameter("function".into()));
        editor.selection = vec![id];
        app.function_editor = Some(editor);
        let document = app.session.document_id;
        crate::explorer::select(&mut app, crate::explorer::ExplorerTarget::Package { document });
        app.end_inspection_on_selection();

        assert_eq!(app.inspected_package, Some(document));

        app.run("graph.select", json!({"function": target, "ids": [id]})).unwrap();

        assert!(app.inspected_package.is_none());
    }

    #[test]
    fn run_reports_errors_as_toasts_and_keeps_the_session() {
        let mut app = MaterialCraftApp::headless(sample_session(), UiState::default());
        assert!(app.run("no.such.command", json!({})).is_none());
        assert!(app.toasts.iter().any(|t| t.error));
        assert!(app.run("graph.node.add", json!({"def": "levels"})).is_some());
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod title_bar_tests {
    use crate::MaterialCraftApp;
    use crate::state::UiState;
    use craft_window::policy::{Backend, Decision, Desktop, Frame, Os, Runtime, TitleBarPref, WindowKind, decide};

    /// The frame Windows gets for `pref`: the system's, or the app's bar with Windows captions.
    fn decision(pref: TitleBarPref) -> Decision {
        decide(Os::Windows, Runtime::Native, Backend::X11, &Desktop::detect(Backend::X11), WindowKind::Main, pref, None)
    }

    fn nodes(frame: Decision) -> Vec<(egui::accesskit::Role, String)> {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.ui.library_category = "Graph items".into();
        let ctx = egui::Context::default();
        MaterialCraftApp::install_headless_runtime(&ctx, Some(frame.clone())).unwrap();
        app.frame = Some(frame);
        ctx.enable_accesskit();
        let mut labels = Vec::new();
        for _ in 0..2 {
            // Bound the window so inline preview jobs do not cook every library tile
            let mut raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 960.0))), ..Default::default() };
            eframe::App::raw_input_hook(&mut app, &ctx, &mut raw);
            let mut output = ctx.run_ui(raw, |ui| app.draw(ui));
            output.textures_delta.clear();
            app.step(&ctx);
            labels = output
                .platform_output
                .accesskit_update
                .map(|update| update.nodes.iter().filter_map(|(_, node)| node.label().map(|label| (node.role(), label.to_string()))).collect())
                .unwrap_or_default();
        }
        labels
    }

    #[test]
    fn the_title_bar_shows_window_buttons_only_when_the_app_draws_the_frame() {
        use egui::accesskit::Role;

        let native = decision(TitleBarPref::System);
        assert_eq!(native.frame, Frame::Native);
        let integrated = decision(TitleBarPref::Integrated);
        assert!(matches!(integrated.frame, Frame::Integrated(_)));

        for (frame, draws_window_buttons) in [(native, false), (integrated, true)] {
            let shown = nodes(frame);
            let has_button = |name| shown.iter().any(|(role, label)| *role == Role::Button && label == name);

            for caption in ["Minimize", "Maximize", "Close"] {
                assert_eq!(has_button(caption), draws_window_buttons, "window button {caption}: {shown:?}");
            }

            for dock_button in ["Maximize Explorer", "Close Explorer"] {
                assert!(has_button(dock_button), "dock button {dock_button}: {shown:?}");
            }
            assert!(
                shown.iter().any(|(role, label)| *role == Role::Button && label.starts_with("Close ") && label.ends_with("3D View")),
                "the 3D view has its own close button"
            );
        }
    }
}

#[cfg(test)]
mod unsaved_state_tests {
    use crate::unsaved::{Guarded, guard};
    use crate::{MaterialCraftApp, state::UiState};

    fn app(modified: bool) -> MaterialCraftApp {
        let mut s = materialcraft_engine::sample_session();
        s.modified = modified;
        MaterialCraftApp::headless(s, UiState::default())
    }

    #[test]
    fn closing_all_over_unsaved_work_waits_for_an_answer() {
        let mut a = app(false);
        a.run("graph.node.add", serde_json::json!({"def": "levels"})).unwrap();
        assert!(a.session.modified, "the edit modified the package");
        let before = a.session.pkg.name.clone();
        let graphs = a.session.pkg.graphs.len();

        guard(&mut a, Guarded::Menu { id: "ui.closeAll".into() });
        assert!(a.unsaved.is_some(), "the prompt holds the close");
        assert_eq!((a.session.pkg.name.clone(), a.session.pkg.graphs.len()), (before.clone(), graphs), "nothing was replaced yet");

        a.unsaved = None;
        assert!(a.session.modified);
        assert_eq!(a.session.pkg.name, before);
    }

    #[test]
    fn closing_all_over_a_clean_package_just_happens() {
        let mut a = app(false);
        guard(&mut a, Guarded::Menu { id: "ui.closeAll".into() });

        assert!(a.unsaved.is_none());
        assert!(a.session.pkg.graphs.is_empty());
        assert!(a.session.open_packages().is_empty());
        for (panel, action) in [("properties", "pin"), ("view2d", "pin"), ("graph", "undock")] {
            assert!(crate::docking::title_actions::request(&mut a, &serde_json::json!({"panel": panel, "action": action})).is_err());
        }
    }
}

#[cfg(test)]
mod quit_fallback_tests {
    use super::super::menu_or_quit_fallback;

    /// Guards ⌘Q's unsaved-changes check (review on #347): when AppKit refuses the menu bar, the minimal app menu
    /// whose Quit asks first is installed instead; an installed menu bar needs none, and a failed fallback is no crash.
    #[test]
    fn a_refused_menu_bar_installs_the_asking_quit() {
        let mut calls = 0;
        assert_eq!(
            menu_or_quit_fallback(None::<u8>, || -> Result<(), String> {
                calls += 1;
                Ok(())
            }),
            None
        );
        assert_eq!(calls, 1, "the fallback app menu is installed");
        assert_eq!(menu_or_quit_fallback(Some(7u8), || -> Result<(), String> { panic!("the menu bar has its own Quit") }), Some(7));
        assert_eq!(menu_or_quit_fallback(None::<u8>, || Err("AppKit refused")), None);
    }
}

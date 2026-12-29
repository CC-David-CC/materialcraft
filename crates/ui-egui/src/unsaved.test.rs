use craft_ui::shell::embed::CloseDecision;
use egui_kittest::kittest::Queryable as _;

use crate::MaterialCraftApp;
use crate::unsaved::{Guarded, close_requested, guard, held};

/// The prompt drawn on its own, answered by its buttons
fn prompt(app: MaterialCraftApp) -> egui_kittest::Harness<'static, MaterialCraftApp> {
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(700.0, 350.0))
        .with_context_setup(|ctx| {
            MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
        })
        .build_ui_state(|ui, app: &mut MaterialCraftApp| crate::unsaved::show(app, ui), app);
    harness.run();
    harness
}

fn answer(harness: &mut egui_kittest::Harness<'static, MaterialCraftApp>, button: &str) {
    harness.get_by_label(button).click();
    harness.run();
}

#[test]
fn opening_packages_preserves_the_existing_unsaved_document() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
    app.session.modified = true;
    let bytes = |name: &str| materialcraft_engine::formats::sbs::write_sbs(&materialcraft_engine::core::Package::new(name)).unwrap();
    crate::web_files::load(&mut app, "first.sbs", bytes("First"), false);
    crate::web_files::load(&mut app, "second.sbs", bytes("Second"), false);
    assert!(app.unsaved.is_none());
    assert_eq!(app.session.open_packages().len(), 3);
    let result = crate::control::handle(&mut app, &egui::Context::default(), "ui.set", &serde_json::json!({"prefs": {"snapToGrid": false}}));
    assert_eq!(result["ok"], true);
    app.run("package.activate", serde_json::json!({"document": 0})).unwrap();
    assert!(app.session.modified);
    assert_ne!(app.session.pkg.name, "First");
    assert_ne!(app.session.pkg.name, "Second");
}

#[test]
fn quitting_asks_about_each_modified_package() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
    app.session.modified = true;
    app.run("file.newPackage", serde_json::json!({"name": "Second"})).unwrap();
    app.session.modified = true;
    guard(&mut app, Guarded::Quit);
    assert_eq!(held(&app), Some(&Guarded::Quit));
    assert_eq!(app.session.document_id, 0, "the prompt names the first modified package and makes it active");

    let mut harness = prompt(app);

    assert!(harness.query_by_label("Apply to All").is_none());
    answer(&mut harness, "Don't Save");
    let app = harness.state_mut();

    assert_eq!(app.session.pkg.name, "Second", "the prompt moves to the next modified package and makes it active");
    assert_eq!(held(app), Some(&Guarded::Quit));
    assert!(!app.quit_confirmed);

    answer(&mut harness, "Don't Save");
    assert_eq!(close_requested(harness.state_mut()), CloseDecision::Close);
}

#[test]
fn a_pending_action_is_kept_even_if_the_package_was_saved_elsewhere() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
    app.session.modified = true;
    guard(&mut app, Guarded::Quit);

    guard(&mut app, Guarded::Menu { id: "ui.closeAll".into() });
    assert_eq!(held(&app), Some(&Guarded::Quit));

    app.session.modified = false;
    guard(&mut app, Guarded::Menu { id: "ui.closeAll".into() });
    assert_eq!(held(&app), Some(&Guarded::Quit), "a package saved elsewhere does not let another action replace the held one");
    assert!(!app.quit_confirmed);
}

#[test]
fn closing_one_package_only_prompts_for_that_packages_edits() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    app.session.modified = true;
    app.run("file.newPackage", serde_json::json!({"name": "Second"})).unwrap();
    let second = app.session.document_id;
    guard(&mut app, Guarded::Package { document: second, reload: false });
    assert!(app.unsaved.is_none());
    assert_eq!(app.session.document_id, 0);
    assert!(app.session.modified);

    app.run("file.newPackage", serde_json::json!({"name": "Third"})).unwrap();
    let third = app.session.document_id;
    guard(&mut app, Guarded::Package { document: 0, reload: false });
    assert_eq!(held(&app), Some(&Guarded::Package { document: 0, reload: false }));

    let mut harness = prompt(app);
    answer(&mut harness, "Don't Save");
    let app = harness.state();
    assert!(app.unsaved.is_none());
    assert_eq!(app.session.document_id, third);
    assert_eq!(app.session.open_packages().len(), 1);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn agent_command_cannot_discard_a_single_package() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    app.session.modified = true;
    let scope = crate::agents::AgentScope::new(craft_control::agents::AgentFolders::default(), None).unwrap();
    let before = app.session.inspect_documents();

    let reply = crate::control::handle_agent(
        &mut app,
        &egui::Context::default(),
        "command.run",
        &serde_json::json!({"id": "package.close", "params": {"discard": true}}),
        &scope,
    );

    assert_eq!(reply["ok"], false);
    assert!(reply["error"].as_str().is_some_and(|error| error.contains("discarding a single package")));
    assert_eq!(app.session.inspect_documents(), before);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn agent_input_can_close_a_clean_package() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    let document = app.session.document_id;
    app.agent_input = true;

    guard(&mut app, Guarded::Package { document, reload: false });

    assert!(!app.session.has_package());
    assert!(app.unsaved.is_none());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn refused_agent_discard_stops_the_close_guard() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    app.session.modified = true;
    let before = app.session.inspect_documents();
    guard(&mut app, Guarded::Menu { id: "ui.closeAll".into() });
    let mut harness = prompt(app);
    harness.state_mut().agent_input = true;

    answer(&mut harness, "Don't Save");

    let app = harness.state();
    assert_eq!(app.session.inspect_documents(), before);
    assert!(app.unsaved.is_none());
}

/// Close All asks to close, not to quit (review on #347): the prompt's words follow the scope.
#[test]
fn close_all_asks_the_close_question() {
    for (action, scope) in [(Guarded::Menu { id: "ui.closeAll".into() }, craft_quit::CloseScope::Close), (Guarded::Quit, craft_quit::CloseScope::Quit)] {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        app.session.modified = true;
        guard(&mut app, action);
        assert_eq!(app.unsaved.as_ref().map(|pending| pending.guard.scope()), Some(scope));
        if scope == craft_quit::CloseScope::Close {
            assert_eq!(close_requested(&mut app), CloseDecision::Hold);
            assert_eq!(app.unsaved.as_ref().map(|pending| pending.guard.scope()), Some(scope));
            super::answer_prompt(&mut app, craft_quit::CloseAnswer::DontSave);
            assert!(!app.quit_confirmed);
        }
    }
}

#[test]
fn unsaved_keyboard_answers_agree_across_themes() {
    use craft_quit::{CloseAnswer, CloseScope};
    use craft_ui::runtime::{env::RootEnv, frame::FrameInput};
    use egui::{Key, Modifiers};

    for graphite in [true, false] {
        for scope in [CloseScope::Close, CloseScope::Quit, CloseScope::Revert] {
            let can_save = scope != CloseScope::Revert;
            for (key, expected) in [
                (Key::Enter, can_save.then_some(CloseAnswer::Save)),
                (Key::Escape, Some(CloseAnswer::Cancel)),
                (Key::D, can_save.then_some(CloseAnswer::DontSave)),
            ] {
                let mut harness = egui_kittest::Harness::builder()
                    .with_size(egui::vec2(700.0, 350.0))
                    .with_context_setup(move |ctx| {
                        MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
                        craft_ui::shell::embed::before_input(ctx, move |_| {
                            FrameInput::new(if graphite { crate::appearance::root_env(&Default::default()) } else { RootEnv::new() })
                        });
                    })
                    .build_ui_state(
                        move |ui, answer: &mut Option<CloseAnswer>| {
                            if answer.is_none() {
                                *answer = super::question(ui, scope, "Test", None);
                            }
                        },
                        None,
                    );
                harness.run();

                let modifiers = if key == Key::D { Modifiers::COMMAND | Modifiers::CTRL } else { Modifiers::NONE };
                harness.key_press_modifiers(modifiers, key);
                harness.run();

                assert_eq!(*harness.state(), expected, "graphite={graphite}, {scope:?} {key:?}");
            }
        }
    }
}

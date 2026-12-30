use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft_ui::dialog::{Alert, HostedAlert};
use craft_ui::runtime::env::WindowKey;
use craft_ui::shell::WindowDialogs;

use super::{Blocker, Modality};
use crate::{MaterialCraftApp, UiState};

fn app() -> MaterialCraftApp {
    MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default())
}

fn capture(app: &MaterialCraftApp) -> Modality {
    Modality::capture(app, &egui::Context::default())
}

/// The unsaved-changes prompt as a user opens it: an edit, then Quit.
fn prompt(app: &mut MaterialCraftApp) {
    app.run("edit.selectAll", serde_json::json!({}));
    app.run("edit.delete", serde_json::json!({}));
    crate::unsaved::guard(app, crate::unsaved::Guarded::Quit);
}

/// A native file dialog asked for and waiting.
fn file_dialog(app: &mut MaterialCraftApp) {
    crate::native_dialogs::ask(app, crate::windows::package_dialog(true), crate::native_dialogs::Then::OpenPackage);
}

/// A modal alert open on the main window's dialog host of `ctx`.
fn host_modal(ctx: &egui::Context) {
    WindowDialogs::of(ctx, &WindowKey::main()).with(|host| {
        host.open(HostedAlert::new(Alert::new("Could not open", "The file is damaged.")));
    });
}

/// The Expose Parameter dialog as the parameter menu opens it, on a blur's intensity.
fn expose_parameter(app: &mut MaterialCraftApp) {
    let added = app.run("graph.node.add", serde_json::json!({"def": "blur"}));
    if let Some(id) = added.and_then(|added| added["id"].as_u64()) {
        let _ = crate::properties::expose(app, materialcraft_engine::core::NodeId(id), "intensity");
    }
}

#[test]
fn home_leaves_input_free() {
    let mut app = app();

    assert_eq!(capture(&app), Modality::Free);
    app.ui.windows.home = true;

    assert_eq!(capture(&app), Modality::Free, "Home is modeless");
}

#[test]
fn every_blocking_source_blocks() {
    type Open = fn(&mut MaterialCraftApp);
    let cases: [(&str, Open, Blocker); 10] = [
        ("expose parameter", expose_parameter, Blocker::Dialog),
        ("new graph", |app| app.ui.windows.new_graph = true, Blocker::Dialog),
        ("export", |app| app.ui.windows.export = true, Blocker::Dialog),
        ("preferences", |app| app.ui.windows.preferences = true, Blocker::Dialog),
        ("about", |app| app.ui.windows.about = true, Blocker::Dialog),
        ("web save", |app| crate::web_files::PackageSave::request(app, false), Blocker::Dialog),
        (
            "shortcut preferences",
            |app| {
                app.ui.preferences_page = "shortcuts".into();
                app.ui.windows.preferences = true;
            },
            Blocker::Dialog,
        ),
        ("unsaved prompt", prompt, Blocker::UnsavedPrompt),
        ("queued file dialog", file_dialog, Blocker::FileDialog),
        ("update prompt", |app| crate::updates_ui::open_prompt_for_test(app), Blocker::Update),
    ];

    let mut wrong: Vec<_> = cases
        .into_iter()
        .filter_map(|(name, open, blocker)| {
            let mut app = app();
            open(&mut app);
            (capture(&app) != Modality::Blocked(blocker)).then_some(name)
        })
        .collect();

    let free = app();
    let ctx = egui::Context::default();
    host_modal(&ctx);
    if Modality::capture(&free, &ctx) != Modality::Blocked(Blocker::Dialog) {
        wrong.push("a modal on the window's dialog host");
    }
    assert!(wrong.is_empty(), "not reported as blocking: {wrong:?}");
}

#[test]
fn a_blocker_lets_only_its_own_commands_through() {
    assert!(Modality::Free.allows("edit.delete"));
    for id in ["edit.delete", "file.open", "file.save"] {
        assert!(!Modality::Blocked(Blocker::UnsavedPrompt).allows(id), "{id}");
        assert!(!Modality::Blocked(Blocker::Dialog).allows(id), "{id}");
        assert!(!Modality::Blocked(Blocker::Update).allows(id), "{id}");
    }

    let file_dialog = Modality::Blocked(Blocker::FileDialog);
    for id in ["file.open", "file.saveAs", "file.saveCopyAs", "file.importBitmap", "file.importVector"] {
        assert!(file_dialog.allows(id), "{id}");
    }
    assert!(!file_dialog.allows("file.exportMaterial"), "Export material opens the Export window, which waits for the file dialog");
    assert!(!file_dialog.allows("file.save"), "File > Save writes without showing a dialog when the package has a path");
    assert!(!file_dialog.allows("edit.delete"));
}

#[test]
fn a_file_dialog_frees_its_commands_only_when_nothing_else_blocks() {
    let mut alone = app();
    file_dialog(&mut alone);
    assert!(capture(&alone).allows("file.open"), "the dialog alone lets Open bring it forward");

    let mut preferences = app();
    file_dialog(&mut preferences);
    preferences.ui.windows.preferences = true;
    assert_eq!(capture(&preferences), Modality::Blocked(Blocker::Dialog));
    assert!(!capture(&preferences).allows("file.open"));

    let mut update = app();
    file_dialog(&mut update);
    crate::updates_ui::open_prompt_for_test(&mut update);
    assert_eq!(capture(&update), Modality::Blocked(Blocker::Update));
    assert!(!capture(&update).allows("file.open"));

    let mut modal = app();
    file_dialog(&mut modal);
    let ctx = egui::Context::default();
    host_modal(&ctx);
    assert_eq!(Modality::capture(&modal, &ctx), Modality::Blocked(Blocker::Dialog));
    assert!(!Modality::capture(&modal, &ctx).allows("file.open"));
}

#[derive(Debug)]
struct Dropped(PathBuf, Vec<u8>);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        Ok(self.1.clone())
    }
}

#[test]
fn a_file_dropped_behind_a_prompt_does_not_reach_the_package() {
    use materialcraft_engine::formats::{Depth, encode};
    use materialcraft_engine::image::{Image, Kind};

    let mut harness = egui_kittest::Harness::builder().build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app()
    });
    harness.step();
    harness.step();
    let png = encode(&Image::filled(2, 2, Kind::Gray, [0.5; 4]), "png", Depth::U8, false).unwrap();
    // An OS drop lands where the pointer is, and its target takes it once the pass after the drop has resolved it.
    let drop = |harness: &mut egui_kittest::Harness<'_, MaterialCraftApp>| {
        harness.input_mut().events.push(egui::Event::PointerMoved(egui::pos2(400.0, 300.0)));
        harness.step();
        harness.input_mut().dropped_files.push(Arc::new(Dropped("dropped.png".into(), png.clone())));
        harness.run_steps(3);
    };

    prompt(harness.state_mut());
    let nodes = harness.state().session.graph().unwrap().nodes.len();
    drop(&mut harness);
    assert_eq!(harness.state().session.graph().unwrap().nodes.len(), nodes, "the drop behind the prompt is refused");

    harness.state_mut().unsaved = None;
    // The next passes must not replay the earlier refused drop after the prompt closes.
    let mut seen = Vec::new();
    for pass in 0..2 {
        harness.step();
        let graph = harness.state().session.graph().unwrap();
        seen.push((pass, graph.nodes.iter().map(|node| node.def.clone()).collect::<Vec<_>>()));
    }
    assert_eq!(
        harness.state().session.graph().unwrap().nodes.len(),
        nodes,
        "the refused drop stays refused once the prompt is answered; nodes by pass: {seen:?}"
    );
    drop(&mut harness);
    assert_eq!(harness.state().session.graph().unwrap().nodes.len(), nodes + 1, "the drop works once the prompt is answered");
}

/// The shell's own file target covers the window too, and must not hide the card.
#[test]
fn files_held_over_the_window_show_the_drop_card() {
    let mut harness = egui_kittest::Harness::builder().build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app()
    });
    harness.run_steps(2);
    let shows_card = |harness: &egui_kittest::Harness<'_, MaterialCraftApp>| {
        let shapes = &harness.output().shapes;
        shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Drop files to open"))
    };
    assert!(!shows_card(&harness));
    harness.input_mut().events.push(egui::Event::PointerMoved(egui::pos2(400.0, 300.0)));
    for _ in 0..3 {
        harness.input_mut().hovered_files = vec![egui::HoveredFile { path: Some("dropped.png".into()), mime: String::new() }];
        harness.step();
    }
    assert!(shows_card(&harness));
}

/// Guards a drop refused when it arrives (review on #347): the web reads a dropped file after the drop, so its files can
/// be delivered after the prompt open at the drop has closed; they stay refused, and a fresh drop then works.
#[test]
fn a_drop_received_behind_a_prompt_stays_refused_when_its_files_arrive_later() {
    use materialcraft_engine::formats::{Depth, encode};
    use materialcraft_engine::image::{Image, Kind};

    let mut harness = egui_kittest::Harness::builder().build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app()
    });
    harness.step();
    harness.step();
    let png = encode(&Image::filled(2, 2, Kind::Gray, [0.5; 4]), "png", Depth::U8, false).unwrap();
    let receive = |harness: &mut egui_kittest::Harness<'_, MaterialCraftApp>| {
        harness.input_mut().events.push(egui::Event::PointerMoved(egui::pos2(400.0, 300.0)));
        harness.step();
        harness.input_mut().dropped_files.push(Arc::new(Dropped("dropped.png".into(), png.clone())));
        harness.step();
    };

    prompt(harness.state_mut());
    let nodes = harness.state().session.graph().unwrap().nodes.len();
    // The drop arrives behind the prompt; the prompt closes before the passes that deliver its files.
    receive(&mut harness);
    harness.state_mut().unsaved = None;
    harness.run_steps(3);
    assert_eq!(harness.state().session.graph().unwrap().nodes.len(), nodes, "the drop received behind the prompt is refused");

    receive(&mut harness);
    harness.run_steps(3);
    assert_eq!(harness.state().session.graph().unwrap().nodes.len(), nodes + 1, "a fresh drop works once the prompt is answered");
}

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use craft_keymap::{CommandRef, Keymap, Platform, Scopes};
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;
use crate::UiState;

fn sample_app() -> MaterialCraftApp {
    MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default())
}

/// The whole window around `app`, with the runtime installed, as the eframe driver runs it (sh.A31).
fn harness_of(mut app: MaterialCraftApp) -> Harness<'static, MaterialCraftApp> {
    // Graph items need no background preview jobs while the menu is open.
    app.ui.library_category = "Graph items".into();
    let mut harness = Harness::builder().with_size(egui::vec2(1600.0, 960.0)).build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    harness.run_steps(4);
    harness
}

/// The unsaved-changes prompt as a user opens it: an edit, then Quit.
fn prompt(app: &mut MaterialCraftApp) {
    app.run("graph.node.add", json!({"def": "uniform", "at": [0, 0]}));
    crate::unsaved::guard(app, crate::unsaved::Guarded::Quit);
    assert!(app.unsaved.is_some(), "an edited package asks before quitting");
}

/// A native file dialog asked for and waiting: the host's file service holds the pick unanswered.
fn file_dialog(app: &mut MaterialCraftApp) {
    app.host = Arc::new(app.host.with_files(Arc::new(craft_host::ScriptedFiles::held())));
    crate::native_dialogs::ask(app, crate::windows::package_dialog(true), crate::native_dialogs::Then::OpenPackage);
}

fn press(harness: &mut Harness<'static, MaterialCraftApp>, modifiers: Modifiers, key: Key) {
    harness.key_press_modifiers(modifiers, key);
    harness.run_steps(2);
}

/// A key held down: its press, one repeat, then its release.
fn hold(harness: &mut Harness<'static, MaterialCraftApp>, modifiers: Modifiers, key: Key) {
    for repeat in [false, true] {
        harness.event(Event::Key { key, physical_key: None, pressed: true, repeat, modifiers });
        harness.step();
    }
    harness.event(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
    harness.run_steps(2);
}

fn nodes(harness: &Harness<'static, MaterialCraftApp>) -> usize {
    harness.state().session.graph().unwrap().nodes.len()
}

/// Whether the command board holds `id` (no parameters) as enabled this frame.
fn board_enabled(harness: &Harness<'static, MaterialCraftApp>, id: &str) -> bool {
    harness.state().command_states.get(&CommandRef::new(id)).is_some_and(|state| state.is_enabled())
}

#[test]
fn menu_command_ids_are_unique() {
    let mut seen = BTreeSet::new();
    for i in CATALOG.iter().filter(|i| i.label != "-") {
        assert!(seen.insert(i.id), "duplicate menu id {}", i.id);
    }
}

#[test]
fn every_shortcut_is_a_chord_and_the_catalog_wins_a_shared_chord() {
    let library = materialcraft_engine::NodeLibrary::default();
    for platform in [Platform::Mac, Platform::Windows, Platform::Linux] {
        let catalog = crate::commands::catalog(platform, &library.entries(&library.packages), 0);
        let map = Keymap::new(catalog.defs().to_vec(), Scopes::new(), platform);
        let mut owners = BTreeMap::new();
        for (id, text) in shortcut_table() {
            let chord = parse_shortcut(text).unwrap_or_else(|| panic!("{id}: {text}"));
            owners.entry(chord.effective(platform)).or_insert((id, chord));
        }
        for (id, chord) in owners.into_values() {
            assert_eq!(map.holder(&chord), Some(CommandRef::new(id)), "{chord} on {platform:?}");
        }
    }
}

/// Shortcut dispatch through the runtime: the app's own gating of each chord.
#[test]
fn cleared_shortcuts_do_not_fall_back_to_framework_defaults() {
    let mut harness = harness_of(MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default()));
    let map = craft_ui::runtime::commands::keymap(&harness.ctx).unwrap();
    for old in ["Ctrl+Shift+Z", "Ctrl+X", "Ctrl+Q"] {
        assert_eq!(map.holder(&parse_shortcut(old).unwrap()), None, "{old} should be free");
    }

    for id in ["edit.selectAll", "edit.copy", "edit.paste"] {
        harness.state_mut().ui.shortcut_overrides.insert(id, Vec::new());
    }
    harness.state_mut().apply_prefs();
    harness.run_steps(3);

    let map = craft_ui::runtime::commands::keymap(&harness.ctx).unwrap();
    for key in ["Ctrl+A", "Ctrl+C", "Ctrl+V"] {
        assert_eq!(map.holder(&parse_shortcut(key).unwrap()), None, "cleared {key} should stay free");
    }
}

#[test]
fn command_e_follows_a_selected_linked_graph_by_default() {
    let mut app = sample_app();
    let (document, graph) = (app.session.document_id, app.session.graph().unwrap().sbs_path());
    app.run("file.new", json!({"template": "empty", "name": "Second"})).unwrap();
    assert_ne!(app.session.graph().unwrap().sbs_path(), graph);
    let instance = app.run("graph.instance.add", json!({"document": document, "graph": graph})).unwrap()["id"].as_u64().unwrap();
    app.run("graph.select", json!({"ids": [instance]})).unwrap();
    let mut harness = harness_of(app);
    press(&mut harness, Modifiers::COMMAND, Key::E);
    assert_eq!(harness.state().session.document_id, document, "the shortcut follows the source package");
    assert_eq!(harness.state().session.graph().unwrap().sbs_path(), graph);
}

/// Blocked commands: a blocker and a command give runs or waits, by key and through `invoke`.
#[test]
fn delete_waits_behind_the_unsaved_prompt() {
    // The unsaved prompt: Delete, wire Delete and Export wait
    let mut app = sample_app();
    // The prompt's edit selects the node it adds, so the selections are made after it; the first frame's fit to the
    // graph drops a wire selection, so the wire is selected once the window is up
    prompt(&mut app);
    app.run("edit.selectAll", json!({}));
    let wire = app.session.graph().unwrap().connections.first().map(|wire| (wire.to, wire.to_port.clone())).unwrap();
    let mut harness = harness_of(app);
    harness.state_mut().graph.selected_wires = craft_behavior::Selection::single(crate::graph::wire_id(&wire));
    harness.run_steps(2);
    let (count, wires) = (nodes(&harness), harness.state().session.graph().unwrap().connections.len());
    press(&mut harness, Modifiers::NONE, Key::Delete);
    assert_eq!(nodes(&harness), count, "Delete does not edit the package behind the prompt");
    assert_eq!(harness.state().session.graph().unwrap().connections.len(), wires, "nor does it delete the selected wire");
    press(&mut harness, Modifiers::COMMAND, Key::B);
    assert!(!harness.state().ui.windows.export, "Export waits");
    let ctx = harness.ctx.clone();
    invoke(harness.state_mut(), &ctx, "ui.export");
    assert!(!harness.state().ui.windows.export, "invoke waits too");

    harness.state_mut().unsaved = None;
    harness.run_steps(2);
    // A selected wire takes Delete before the nodes do
    press(&mut harness, Modifiers::NONE, Key::Delete);
    assert!(harness.state().session.graph().unwrap().connections.len() < wires, "Delete works once the prompt is answered");
    press(&mut harness, Modifiers::NONE, Key::Delete);
    assert!(nodes(&harness) < count, "and then deletes the selected nodes");
    invoke(harness.state_mut(), &ctx, "ui.export");
    assert!(harness.state().ui.windows.export);

    // A file dialog: the commands that show one run, the rest wait
    let mut app = sample_app();
    file_dialog(&mut app);
    let mut harness = harness_of(app);
    assert!(board_enabled(&harness, "file.open"), "Ctrl+O brings the open dialog forward");
    assert!(!board_enabled(&harness, "ui.newGraph"));
    press(&mut harness, Modifiers::COMMAND, Key::N);
    assert!(!harness.state().ui.windows.new_graph, "Ctrl+N waits");
    let ctx = harness.ctx.clone();
    invoke(harness.state_mut(), &ctx, "ui.export");
    assert!(!harness.state().ui.windows.export, "ui.export waits");
    invoke(harness.state_mut(), &ctx, "file.open");
    assert!(crate::native_dialogs::pending(harness.state()), "file.open runs and the dialog stays the one asked for");
}

#[test]
fn backspace_reconnects_the_selected_filters_input_and_output() {
    use materialcraft_engine::core::NodeId;
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let mut add = |name, source: Option<u64>| {
        let mut params = json!({"def": name});
        if let Some(source) = source {
            params["connectFrom"] = json!({"node": source});
        }
        app.run("graph.node.add", params).unwrap()["id"].as_u64().unwrap()
    };
    let source = add("uniform", None);
    let filter = add("blur", Some(source));
    let output = add("output", Some(filter));
    let mut harness = harness_of(app);
    harness.state_mut().run("graph.select", json!({"ids":[filter]})).unwrap();
    harness.run_steps(2);
    press(&mut harness, Modifiers::NONE, Key::Backspace);
    let graph = harness.state().session.graph().unwrap();
    assert!(graph.node(NodeId(filter)).is_err());
    assert_eq!(graph.input_of(NodeId(output), "input").map(|wire| wire.from), Some(NodeId(source)));
}

#[test]
fn clipboard_events_with_nothing_to_copy_or_paste_stay_with_egui() {
    let mut app = sample_app();
    app.run("edit.selectNone", json!({}));
    app.session.clipboard = None;
    let mut harness = harness_of(app);
    let count = nodes(&harness);
    for id in ["edit.copy", "edit.cut", "edit.paste"] {
        assert!(!board_enabled(&harness, id), "{id} runs nothing, so it is off and its chord stays with egui");
    }

    for event in [Event::Copy, Event::Cut, Event::Paste("text from another app".into())] {
        harness.event(event);
        harness.step();
        assert!(harness.state().toasts.is_empty(), "no error toast for a chord that runs nothing");
    }
    harness.step();
    assert!(harness.state().session.clipboard.is_none());
    assert_eq!(nodes(&harness), count, "no command ran");
}

#[test]
fn a_web_copy_press_runs_edit_copy() {
    // `install_runtime` picks the clipboard setting of `InstallSpec` by build target, so a native test sends the web's
    // press and its Copy event through the native install; the runtime's one-fire rule has its own trial.
    let mut app = sample_app();
    app.run("edit.selectAll", json!({}));
    let mut harness = harness_of(app);
    harness.input_mut().events.extend([
        Event::ModifiersChanged(Modifiers::COMMAND),
        Event::Key { key: Key::C, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND },
        Event::Copy,
    ]);
    // The runtime hands the frame's fires to the app at the next frame's start
    harness.run_steps(2);
    let offers = harness.output().platform_output.commands.iter().filter(|command| matches!(command, egui::OutputCommand::CopyText(_))).count();
    assert!(harness.state().session.clipboard.is_some(), "the press runs edit.copy");
    assert_eq!(offers, 1, "the press and its Copy event copy once");
}

/// A hidden Explorer must not delete its selection.
#[test]
fn review_hidden_explorer_ignores_delete() {
    let mut app = sample_app();
    let graphs = app.session.pkg.graphs.len();
    app.ui.explorer.selected = Some(crate::explorer::ExplorerTarget::Graph { document: app.session.document_id, index: 0 });
    app.ui.dock.close(crate::docking::Panel::Explorer);
    let mut harness = harness_of(app);

    press(&mut harness, Modifiers::NONE, Key::Delete);

    assert_eq!(harness.state().session.pkg.graphs.len(), graphs);
}

/// Guards the Help menu's and Home's links (review on #347): each link row asks the platform to open its page.
#[test]
fn every_help_link_row_asks_to_open_its_page() {
    let mut harness = harness_of(sample_app());
    for (id, url) in crate::help_links::HELP_LINKS {
        assert!(board_enabled(&harness, id), "{id} is enabled");
        let ctx = harness.ctx.clone();
        invoke(harness.state_mut(), &ctx, id);
        harness.step();
        let opened: Vec<_> = harness
            .output()
            .platform_output
            .commands
            .iter()
            .filter_map(|command| match command {
                egui::OutputCommand::OpenUrl(open) => Some(open.url.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(opened, vec![url.to_string()], "{id}");
    }
}
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn workspace_help_keeps_local_controls_and_omits_project_destinations() {
    let mut harness =
        egui_kittest::Harness::builder().build_eframe(|cc| MaterialCraftApp::new_for_account(cc, materialcraft_engine::new_session(), |_| Ok(())));
    let ctx = harness.ctx.clone();
    let app = harness.state_mut();
    let items = list(app, &ctx);
    let ids: Vec<_> = items.as_array().unwrap().iter().filter(|item| item["menu"] == "Help").map(|item| item["id"].as_str().unwrap()).collect();
    assert!(ids.contains(&"ui.about") && ids.contains(&"ui.help.shortcuts"));
    assert!(!ids.iter().any(|id| crate::help_links::url(id).is_some()));
    invoke(app, &ctx, "ui.help.shortcuts");
    assert!(app.ui.windows.shortcuts);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn account_package_file_menu_holds_the_document_until_the_host_responds() {
    use crate::AccountPackageRequest as Request;
    use std::{cell::RefCell, rc::Rc};

    let session = materialcraft_engine::new_session();
    let document = session.document_id;
    let requests = Rc::new(RefCell::new(Vec::new()));
    let received = requests.clone();
    let mut harness = egui_kittest::Harness::builder().build_eframe(move |cc| {
        MaterialCraftApp::new_for_account(cc, session, move |request| {
            received.borrow_mut().push(request);
            Ok(())
        })
    });
    let ctx = harness.ctx.clone();
    let app = harness.state_mut();
    app.run("graph.node.add", serde_json::json!({"def":"uniform"})).unwrap();
    invoke(app, &ctx, "file.newPackage");
    invoke(app, &ctx, "file.open");
    press(&mut harness, egui::Modifiers::COMMAND, egui::Key::S);
    press(&mut harness, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::S);
    let app = harness.state_mut();
    invoke(app, &ctx, "ui.closeAll");
    assert_eq!(*requests.borrow(), [Request::New, Request::Open, Request::Save, Request::SaveAs, Request::Close]);
    assert!(app.run("package.close", serde_json::json!({"discard":true})).is_none());
    assert_eq!(app.session.document_id, document);
    assert!(app.session.modified && app.session.path.is_none());
    assert_eq!(app.session.graph().unwrap().nodes.len(), 1);
}


#[test]
fn graph_alignment_keys_move_only_the_selection_and_undo_as_one_edit() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let mut ids = Vec::new();
    for at in [[13, 25], [247, 221], [490, 379]] {
        ids.push(app.run("graph.node.add", json!({"def": "uniform", "at": at})).unwrap()["id"].as_u64().unwrap());
    }
    app.run("graph.select", json!({"ids": &ids[..2]})).unwrap();
    let mut harness = harness_of(app);
    let positions = |h: &Harness<'_, MaterialCraftApp>| h.state().session.graph().unwrap().nodes.iter().map(|node| node.pos).collect::<Vec<_>>();
    let before = positions(&harness);

    press(&mut harness, Modifiers::NONE, Key::H);
    let horizontal = positions(&harness);
    assert_eq!(horizontal[0][1], horizontal[1][1]);
    assert_eq!(horizontal[0][0], before[0][0]);
    assert_eq!(horizontal[2], before[2]);
    press(&mut harness, Modifiers::COMMAND, Key::Z);
    assert_eq!(positions(&harness), before);

    press(&mut harness, Modifiers::NONE, Key::S);
    let snapped = positions(&harness);
    let grid = harness.state().session.grid_size;
    for i in 0..2 {
        assert_eq!(snapped[i], materialcraft_engine::graph_grid::snap_position(before[i], Some(grid)));
    }
    assert_eq!(snapped[2], before[2]);
}

#[test]
fn reset_layout_brings_back_detached_graphs_and_does_not_reopen_image_tools() {
    use crate::{docking::Panel, graph::view_tabs};
    use egui::accesskit::Role;

    let ui = serde_json::from_value(json!({
        "graphToolbars": {"nodes": [70, 40]},
        "functionToolbars": {"parent": [80, 50]},
        "viewToolbars": {"image": "Top"},
        "libraryTreeWidth": 130
    }))
    .unwrap();
    let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), ui);
    app.ui.dock.close(Panel::Explorer);
    app.run("view.2d", json!({"information": true, "histogram": true, "tiled": true})).unwrap();
    let first = app.view_tabs.active_id();
    assert!(app.view_tabs.toggle_pin(first));
    assert!(view_tabs::duplicate_current(&mut app));
    let active = app.view_tabs.active_id();
    assert!(view_tabs::toggle_float(&mut app, first) && view_tabs::toggle_float(&mut app, active));
    let mut h = harness_of(app);
    assert!(!h.state().ui.dock.is_open(Panel::Graph));
    assert!(h.state().ui.dock.is_open(Panel::Histogram));

    h.get_by_role_and_label(Role::MenuItem, "Windows").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::MenuItem, "Reset layout").click();
    h.run_steps(5);

    let app = h.state();
    assert!(view_tabs::floating_ids(app).is_empty());
    assert_eq!(view_tabs::docked_id(app), Some(active));
    assert!(app.view_tabs.pinned(first));
    assert!(app.session.view2d.tiled);
    let defaults = UiState::default();
    assert_eq!(app.ui.dock, defaults.dock);
    assert_eq!(app.ui.graph_toolbars, defaults.graph_toolbars);
    assert_eq!(app.ui.function_toolbars, defaults.function_toolbars);
    assert_eq!(app.ui.view_toolbars, defaults.view_toolbars);
    assert_eq!(app.ui.library_tree_width, defaults.library_tree_width);
}

#[test]
fn maximizing_the_panel_under_the_pointer_preserves_the_layout() {
    let mut harness = harness_of(sample_app());
    let before = harness.state().graph.view;
    let saved = serde_json::to_value(&harness.state().ui.dock).unwrap();
    harness.event(Event::PointerMoved(before.center()));
    harness.run_steps(2);

    hold(&mut harness, Modifiers::SHIFT, Key::Space);
    harness.run_steps(2);

    assert!(harness.state().graph.view.height() > before.height());
    assert_eq!(serde_json::to_value(&harness.state().ui.dock).unwrap(), saved);
    press(&mut harness, Modifiers::SHIFT, Key::Space);
    harness.run_steps(2);
    assert_eq!(harness.state().graph.view, before);
}

/// The opacity the title `text` of a node card was last drawn with, 0 to 255.
fn title_alpha(harness: &Harness<'static, MaterialCraftApp>, text: &str) -> u8 {
    fn titles(shape: &egui::Shape, text: &str, found: &mut Vec<u8>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| titles(shape, text, found)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| titles(&clipped.shape, text, found)),
            egui::Shape::Text(shape) if shape.galley.text() == text => {
                let drawn = shape.galley.rows.iter().flat_map(|row| &row.visuals.mesh.vertices).map(|vertex| vertex.color.a()).max();
                let color = shape.override_text_color.map(|color| color.a()).or(drawn).unwrap_or(0);
                found.push((f32::from(color) * shape.opacity_factor) as u8);
            }
            _ => {}
        }
    }

    let mut found = Vec::new();
    let view = harness.state().graph.view;
    for clipped in harness.output().shapes.iter().filter(|clipped| view.intersects(clipped.clip_rect)) {
        titles(&clipped.shape, text, &mut found);
    }
    found.into_iter().max().unwrap_or_else(|| panic!("no title {text}"))
}

/// Guards the search's two halves: the nodes that do not match fade with each letter and come back, and neither the
/// view nor the selection moves.
#[test]
fn graph_search_fades_the_other_nodes_while_typing_and_leaves_the_view() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    for (label, at) in [("Dither", [0, 0]), ("Disc", [200, 0]), ("Moss", [400, 0])] {
        let id = app.run("graph.node.add", json!({"def": "uniform", "at": at})).unwrap()["id"].as_u64().unwrap();
        app.run("graph.node.rename", json!({"id": id, "label": label})).unwrap();
    }

    app.run("graph.select", json!({"ids": []})).unwrap();
    let mut harness = harness_of(app);
    let (before, camera) = (nodes(&harness), harness.state().ui.graph_camera);
    let plain = title_alpha(&harness, "Moss");
    let faded = |harness: &Harness<'static, MaterialCraftApp>| ["Dither", "Disc", "Moss"].map(|title| title_alpha(harness, title) < plain);

    press(&mut harness, Modifiers::COMMAND, Key::F);

    // The material graph finds with row 1's search field
    assert!(harness.get_by_label("Search in the graph").accesskit_node().is_focused());
    harness.event(Event::Text("di".into()));
    harness.run_steps(3);

    assert_eq!(faded(&harness), [false, false, true]);
    harness.event(Event::Text("s".into()));
    harness.run_steps(3);

    assert_eq!(faded(&harness), [true, false, true]);
    press(&mut harness, Modifiers::NONE, Key::Enter);
    harness.run_steps(3);

    assert!(harness.state().session.selection.is_empty());
    assert_eq!(harness.state().ui.graph_camera, camera);
    assert_eq!(nodes(&harness), before);

    harness.state_mut().graph.filter.text.clear();
    harness.run_steps(3);

    assert_eq!(faded(&harness), [false; 3]);
}

/// Guards the search field's arrow and options: a pick from the variable list becomes the search, and fuzzy mode, once
/// ticked, widens the matches of the text already there.
#[test]
fn graph_search_takes_a_listed_variable_and_its_options() {
    use egui_kittest::kittest::By;
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let blend = app.run("graph.node.add", json!({"def": "blend"})).unwrap()["id"].clone();
    app.run("graph.node.add", json!({"def":"pixel_processor"})).unwrap();
    app.run("graph.exposed.add", json!({"id":"brightness", "bind":{"node":blend,"param":"opacity"}})).unwrap();
    app.graph.filter.text = "prior query".into();
    let mut harness = harness_of(app);
    let matches = |harness: &Harness<'static, MaterialCraftApp>| harness.state().graph.filter.matches().unwrap().len();

    harness.get(By::new().role(egui::accesskit::Role::Button).label("Variables")).click();
    harness.run_steps(3);
    assert_finder_variables(&harness, "material");
    let search = harness.get_by_label("Search in the graph").rect();
    let arrow = harness.get(By::new().role(egui::accesskit::Role::Button).label("Variables")).rect();
    let menu = harness.get(By::new().role(egui::accesskit::Role::Dialog).label("Variables")).rect();
    assert!(search.contains_rect(arrow), "the Variables button {arrow:?} belongs inside Graph Search {search:?}");
    assert!((menu.left() - search.left()).abs() < 2.0 && (menu.right() - arrow.right()).abs() < 2.0, "menu {menu:?}, search {search:?}, arrow {arrow:?}");
    harness.get(By::new().role(egui::accesskit::Role::MenuItem).label("$size")).click();
    harness.run_steps(3);

    assert_eq!(harness.state().graph.filter.text, "$size");
    assert_eq!(matches(&harness), 0);
    assert!(harness.get_by_label("Search in the graph").accesskit_node().is_focused());
    harness.event(Event::Text("log2".into()));
    harness.run_steps(3);
    assert_eq!(harness.state().graph.filter.text, "$sizelog2");
    press(&mut harness, Modifiers::ALT, Key::ArrowDown);
    let first = harness.get(By::new().role(egui::accesskit::Role::MenuItem).label("$normalformat"));
    assert!(
        first.is_focused(),
        "first variable {:?}; focused widget {:?}; egui focus {:?}",
        first.accesskit_node().id(),
        harness.query_all(By::new()).find(|node| node.is_focused()).map(|node| (node.accesskit_node().role(), node.accesskit_node().label())),
        harness.ctx.memory(|memory| memory.focused())
    );
    press(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(harness.state().graph.filter.text, "$normalformat", "Enter picks the first variable");
    harness.state_mut().graph.filter.text = "brightness".into();
    harness.run_steps(2);
    assert_eq!(matches(&harness), 1, "a typed exposed variable still finds the node that reads it");

    harness.state_mut().graph.filter.text = "bld".into();
    harness.run_steps(2);

    assert_eq!(matches(&harness), 0);
    harness.get(By::new().role(egui::accesskit::Role::Button).label("Search options")).click();
    harness.run_steps(3);
    harness.get(By::new().role(egui::accesskit::Role::MenuItemCheckBox).label("Search in fuzzy mode")).click();
    harness.run_steps(3);

    assert_eq!(matches(&harness), 1);
    for (query, count) in [("Belnd", 1), ("Pexel", 1), ("Poxel processor", 1), ("Pxiel processor", 1), ("pxprc", 0)] {
        harness.state_mut().graph.filter.text = query.into();
        harness.run_steps(2);
        assert_eq!(matches(&harness), count, "toolbar fuzzy query {query}");
    }
}

fn assert_finder_variables(harness: &Harness<'static, MaterialCraftApp>, canvas: &str) {
    use egui_kittest::kittest::By;
    let mut expected = vec!["$normalformat", "$physicalsize", "$pixelratio", "$size", "$sizelog2", "$tiling", "$time", "$uvtile"];
    if matches!(canvas, "pixel_processor" | "fx_map") {
        expected.push("$pos");
    }

    if canvas == "fx_map" {
        expected.extend(["$depth", "$depthpow2", "$number"]);
    }
    expected.sort_unstable();
    let rows = By::new().role(egui::accesskit::Role::MenuItem);
    let menu = harness.get(rows.clone().label("$size")).parent().expect("Variables menu");
    let names: Vec<_> = menu.query_all(rows).filter_map(|row| row.accesskit_node().label()).collect();
    assert_eq!(names, expected, "{canvas} finder variables");
}

#[test]
fn the_material_type_menu_offers_absent_nodes_and_groups_input_types() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::By;
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    for def in ["input_color", "input_grayscale", "input_value", "output"] {
        app.run("graph.node.add", json!({"def": def})).unwrap();
    }
    let mut harness = harness_of(app);
    harness.get(By::new().role(Role::Button).label("Node type")).click();
    harness.run_steps(3);

    let choice = |label| By::new().role(Role::MenuItemCheckBox).label(label);
    assert_eq!(harness.get(choice("All")).accesskit_node().data().toggled(), Some(egui::accesskit::Toggled::True));
    assert!(harness.query(choice("Blend")).is_some() && harness.query(choice("Instance")).is_some());
    assert!(harness.query(choice("Dot")).is_none() && harness.query(choice("Input color")).is_none());
    harness.get(choice("Input")).click();
    harness.run_steps(3);
    assert_eq!(harness.state().graph.filter.matches().unwrap().len(), 3);
}

/// Typing filters the active editor, while submitting navigates to the matched card.
#[test]
fn graph_search_finds_and_frames_nodes_in_each_subgraph_editor() {
    use crate::function::{FunctionEditor, FunctionTarget, library};
    use egui_kittest::kittest::By;
    use materialcraft_engine::core::{NodeId, PatternNodeKind};

    for canvas in ["function", "pixel_processor", "value_processor", "fx_map"] {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        if canvas == "function" {
            app.run("file.new", json!({"kind": "function"})).unwrap();
            app.function_editor = Some(FunctionEditor::standalone(app.session.graph));
        } else {
            let owner = NodeId(app.run("graph.node.add", json!({"def": canvas})).unwrap()["id"].as_u64().unwrap());
            if canvas == "fx_map" {
                app.pattern_editor = Some(crate::pattern::PatternEditor::new(app.session.graph, owner));
            } else {
                app.function_editor = Some(FunctionEditor::new(app.session.graph, owner, FunctionTarget::Parameter("function".into())));
            }
        }

        let (label, other_label, matched) = if canvas == "fx_map" {
            crate::pattern::library::add_at(&mut app, PatternNodeKind::Switch, [0.0; 2]);
            let added = app.pattern_editor.as_ref().unwrap().selection[0];
            crate::pattern::library::add_at(&mut app, PatternNodeKind::Iterate, [250.0, 0.0]);
            ("Switch", "Iterate", added)
        } else {
            library::add(&mut app, &library::FunctionLibraryDrag::Operation("add".into()));
            let added = app.function_editor.as_ref().unwrap().selection[0];
            library::add(&mut app, &library::FunctionLibraryDrag::Operation("abs".into()));
            let definition = materialcraft_engine::nodes::function::definition;
            (definition("add").unwrap().label, definition("abs").unwrap().label, added)
        };

        let picked = |app: &MaterialCraftApp| {
            app.function_editor
                .as_ref()
                .map(|editor| &editor.selection)
                .or_else(|| app.pattern_editor.as_ref().map(|editor| &editor.selection))
                .unwrap()
                .clone()
        };

        let mut harness = harness_of(app);
        harness.get(By::new().role(egui::accesskit::Role::Button).label("Variables")).click();
        harness.run_steps(3);
        assert_finder_variables(&harness, canvas);
        press(&mut harness, Modifiers::NONE, Key::Escape);
        let before = picked(harness.state());
        let plain = title_alpha(&harness, other_label);
        press(&mut harness, Modifiers::COMMAND, Key::F);
        assert!(harness.get_by_label("Search in the graph").accesskit_node().is_focused(), "{canvas}");
        harness.event(Event::Text(label.into()));
        harness.run_steps(3);

        assert!(harness.state().graph.filter.matches().unwrap().contains(&NodeId(u64::from(matched))), "{canvas}");
        assert!(!harness.state().graph.filter.matches().unwrap().contains(&NodeId(u64::from(before[0]))), "{canvas}");
        assert_eq!(picked(harness.state()), before, "{canvas}");
        assert!(title_alpha(&harness, other_label) < plain, "{canvas} fades {other_label}");

        press(&mut harness, Modifiers::NONE, Key::Enter);
        assert_eq!(picked(harness.state()), [matched], "{canvas}");
        let kinds = || By::new().role(egui::accesskit::Role::Button).label("Node type");
        let choice = |label| By::new().role(egui::accesskit::Role::MenuItemCheckBox).label(label);
        harness.get(kinds()).click();
        harness.run_steps(3);
        harness.get(choice(other_label)).click();
        harness.run_steps(3);

        assert!(harness.state().graph.filter.matches().unwrap().is_empty(), "{canvas} combines the text and type filters");
        harness.state_mut().graph.filter.text.clear();
        harness.run_steps(3);

        assert!(harness.state().graph.filter.matches().unwrap().contains(&NodeId(u64::from(before[0]))), "{canvas}");
        harness.get(kinds()).click();
        harness.run_steps(3);
        assert_eq!(harness.get(choice(other_label)).accesskit_node().data().toggled(), Some(egui::accesskit::Toggled::True));
        if canvas == "fx_map" {
            let menu = harness.get(choice("Multi-switch")).parent().expect("FX-Map Node type menu");
            let labels: Vec<_> =
                menu.query_all(By::new().role(egui::accesskit::Role::MenuItemCheckBox)).filter_map(|row| row.accesskit_node().label()).collect();
            assert_eq!(labels, ["All", "Dot", "Iterate", "Multi-switch", "Quadrant", "Switch"]);
            harness.get(choice("Multi-switch")).click();
            harness.run_steps(3);
            assert!(harness.state().graph.filter.matches().unwrap().is_empty());
        } else {
            // The whole catalog can be searched even when the target graph contains only Add and Absolute.
            for label in ["Dot", "Dot product", "Instance", "Sample gray", "Sample color"] {
                assert!(harness.query(choice(label)).is_some(), "{canvas} has {label}");
            }
            press(&mut harness, Modifiers::NONE, Key::End);
            press(&mut harness, Modifiers::NONE, Key::Enter);
            assert_eq!(harness.state().graph.filter.kind.as_deref(), Some("while"), "{canvas}: keyboard reaches the final type");
            assert!(harness.state().graph.filter.matches().unwrap().is_empty());
        }

        harness.get(kinds()).click();
        harness.run_steps(3);
        press(&mut harness, Modifiers::NONE, Key::Home);
        press(&mut harness, Modifiers::NONE, Key::Enter);
        assert!(harness.state().graph.filter.matches().is_none(), "{canvas} All clears the filter");
        if canvas == "function" {
            for (op, label) in [("dot", "Dot product"), ("passthrough", "Dot")] {
                library::add(harness.state_mut(), &library::FunctionLibraryDrag::Operation(op.into()));
                let added = picked(harness.state())[0];
                harness.run_steps(2);
                harness.get(kinds()).click();
                harness.run_steps(3);
                harness.get(choice(label)).click();
                harness.run_steps(3);
                assert_eq!(harness.state().graph.filter.matches().unwrap(), &std::collections::HashSet::from([NodeId(u64::from(added))]), "{label}");
            }
        }
    }
}

/// Node ids are local to a graph, even when two graphs belong to the same package.
#[test]
fn graph_search_matches_the_graph_open_in_the_view() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let first = app.run("graph.node.add", json!({"def": "uniform"})).unwrap()["id"].as_u64().unwrap();
    app.run("graph.node.rename", json!({"id": first, "label": "Violet"})).unwrap();

    // The copy has the same node id under another name
    app.run("graph.duplicate", json!({})).unwrap();
    app.run("graph.select", json!({"ids": [first]})).unwrap();
    app.run("graph.node.rename", json!({"id": first, "label": "Green"})).unwrap();
    app.run("graph.open", json!({"graph": 0})).unwrap();
    let mut harness = harness_of(app);
    let matches = |harness: &Harness<'static, MaterialCraftApp>| harness.state().graph.filter.matches().unwrap().len();

    press(&mut harness, Modifiers::COMMAND, Key::F);
    harness.event(Event::Text("violet".into()));
    harness.run_steps(2);

    assert_eq!(matches(&harness), 1);

    harness.state_mut().run("graph.open", json!({"graph": 1})).unwrap();
    harness.run_steps(2);

    assert_eq!(matches(&harness), 0);
}

#[test]
fn panning_over_a_graph_frame_moves_the_view_without_editing_or_selecting_the_frame() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let node = app.run("graph.node.add", json!({"def":"uniform", "at":[32,32]})).unwrap()["id"].clone();
    app.run("graph.frame.add", json!({"rect":[0,0,512,320]})).unwrap();
    app.run("graph.annotation.select", json!({})).unwrap();
    app.run("graph.select", json!({"ids":[node]})).unwrap();
    app.ui.frame_all = true;
    let mut h = harness_of(app);
    let original = h.state().session.pkg.clone();
    let selection = h.state().session.selection.clone();
    let delta = egui::vec2(42.0, -24.0);
    for (button, modifiers) in [(egui::PointerButton::Middle, Modifiers::NONE), (egui::PointerButton::Secondary, Modifiers::COMMAND)] {
        let before = h.state().graph.frames[0].1;
        let card = h.state().graph.rects[0].1;
        let start = before.center().lerp(before.right_center(), 0.5);

        assert!(h.state().graph.view.contains(start) && !card.contains(start));
        h.hover_at(start);
        h.run_steps(2);
        h.event(Event::PointerButton { pos: start, button, pressed: true, modifiers });
        h.step();
        for step in 1..=4 {
            h.event(Event::PointerMoved(start + delta * (step as f32 / 4.0)));
            h.step();
        }
        h.event(Event::PointerButton { pos: start + delta, button, pressed: false, modifiers: Modifiers::NONE });
        h.run_steps(3);
        let state = h.state();

        assert!(state.graph.frames[0].1.center().distance(before.center() + delta) < 1.0, "{button:?} should pan the frame");
        assert!(state.graph.rects[0].1.center().distance(card.center() + delta) < 1.0, "{button:?} should pan the node");
        assert_eq!(state.session.pkg, original);
        assert_eq!(state.session.selection, selection);
        assert_eq!(state.session.annotation_selection, None);
    }
}

#[test]
fn modified_right_drags_zoom_and_pan_without_opening_the_menu() {
    let mut harness = harness_of(sample_app());
    let at = harness.state().graph.view.center();
    let drag = |harness: &mut Harness<'static, MaterialCraftApp>, modifiers| {
        harness.event(Event::PointerMoved(at));
        harness.run_steps(2);
        let to = at - egui::vec2(30.0, 45.0);
        harness.event(Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: true, modifiers });
        harness.step();
        for step in 1..=6 {
            harness.event(Event::PointerMoved(at.lerp(to, step as f32 / 6.0)));
            harness.step();
        }
        harness.event(Event::PointerButton { pos: to, button: egui::PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE });
        harness.run_steps(3);
    };
    let before = harness.state().ui.graph_camera;
    drag(&mut harness, Modifiers::ALT);
    let zoomed = harness.state().ui.graph_camera;
    assert!(zoomed.zoom > before.zoom);
    drag(&mut harness, Modifiers::COMMAND);
    let panned = harness.state().ui.graph_camera;
    assert_ne!(zoomed.pan, panned.pan);
    assert_eq!(zoomed.zoom, panned.zoom);

    // The gesture follows its saved modifier, including a combination previously used by Zoom
    let prefs = &mut harness.state_mut().ui.prefs;
    use crate::gesture::{Button, Pointer};
    let right = Pointer { mods: craft_keymap::Mods::ALT, ..Pointer::plain(Button::Right) };
    let left = Pointer { mods: craft_keymap::Mods::SHIFT, ..Pointer::plain(Button::Left) };
    prefs.pointer_shortcuts.insert("ui.newGraph".into(), vec![left, right]);
    prefs.pointer_shortcuts.insert("ui.explorer.openRow".into(), vec![right]);
    crate::gesture::Gesture::Pan.assign(prefs, Platform::current(), 0, Some(right));
    assert_eq!(prefs.pointer_shortcuts["ui.newGraph"], [left]);
    assert_eq!(prefs.pointer_shortcuts["ui.explorer.openRow"], [right]);
    drag(&mut harness, Modifiers::ALT);
    let rebound = harness.state().ui.graph_camera;
    assert_ne!(rebound.pan, panned.pan);
    assert_eq!(rebound.zoom, panned.zoom);

    let prefs = &mut harness.state_mut().ui.prefs;
    prefs.pointer_shortcuts.insert("ui.newFunctionGraph".into(), vec![right]);
    crate::gesture::Gesture::Zoom.reset(prefs, Platform::current());
    assert!(!prefs.pointer_shortcuts.contains_key("ui.newFunctionGraph"));
    drag(&mut harness, Modifiers::ALT);
    assert!(harness.state().ui.graph_camera.zoom > rebound.zoom, "reset restores zoom and releases Pan's conflicting alternative");
}

#[test]
fn a_saved_node_key_precedes_alignment_with_two_nodes_selected() {
    let mut ui = UiState::default();
    ui.shortcut_overrides.insert("node.add.node:blur", vec!["H".into()]);
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), ui);
    let ids: Vec<_> =
        [[0, 0], [250, 150]].into_iter().map(|at| app.run("graph.node.add", json!({"def": "uniform", "at": at})).unwrap()["id"].as_u64().unwrap()).collect();
    let mut harness = harness_of(app);
    let pos = harness.state().graph.view.left_bottom() + egui::vec2(28.0, -28.0);
    harness.hover_at(pos);
    for pressed in [true, false] {
        harness.event(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        harness.step();
    }
    harness.state_mut().run("graph.select", json!({"ids": ids})).unwrap();
    harness.run_steps(2);
    assert_eq!(harness.state().session.selection.len(), 2);
    press(&mut harness, Modifiers::NONE, Key::H);
    assert_eq!(harness.state().session.graph().unwrap().nodes.last().unwrap().def, "blur");
}

#[test]
fn graph_toggle_uses_the_configured_chord_for_the_whole_click() {
    use crate::gesture::{Button, Gesture, Pointer};

    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let id = app.run("graph.node.add", json!({"def": "uniform", "at": [0, 0]})).unwrap()["id"].as_u64().unwrap();
    Gesture::Toggle.assign(&mut app.ui.prefs, Platform::current(), 0, Some(Pointer { mods: craft_keymap::Mods::SHIFT, ..Pointer::plain(Button::Left) }));
    let mut h = harness_of(app);
    let pos = h.state().graph.rects.iter().find(|(key, _)| key.0 == id).unwrap().1.center();
    h.hover_at(pos);
    let click = |h: &mut Harness<'static, MaterialCraftApp>, modifiers| {
        h.event(Event::ModifiersChanged(modifiers));
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers });
            h.run_steps(2);
        }
        h.event(Event::ModifiersChanged(Modifiers::NONE));
        h.run_steps(2);
    };
    click(&mut h, Modifiers::NONE);
    assert_eq!(h.state().session.selection.len(), 1);
    click(&mut h, Modifiers::COMMAND);
    assert_eq!(h.state().session.selection.len(), 1, "the old binding no longer toggles");
    click(&mut h, Modifiers::SHIFT);
    assert!(h.state().session.selection.is_empty());
}

#[test]
fn a_function_dot_uses_the_press_position_and_stays_selected() {
    use crate::gesture::{Button, Pointer};

    let mut ui = UiState::default();
    ui.prefs.pointer_shortcuts.insert("node.function.node:dot".into(), vec![Pointer::plain(Button::Middle)]);
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), ui);
    app.run("file.new", json!({"kind":"function"})).unwrap();
    let mut h = harness_of(app);
    let pos = crate::annotation::camera(h.state()).rect.center();
    h.hover_at(egui::pos2(20.0, 20.0));
    h.run_steps(2);
    let count = h.state().session.graph().unwrap().function.as_ref().unwrap().nodes.len();
    h.input_mut().events.push(Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: egui::PointerButton::Middle, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    let app = h.state();
    let graph = app.session.graph().unwrap().function.as_ref().unwrap();
    assert_eq!(graph.nodes.len(), count + 1);
    let added = graph.nodes.last().unwrap().id;
    assert_eq!(app.function_editor.as_ref().unwrap().selection, [added]);
    assert_eq!(app.session.selection, [materialcraft_engine::core::NodeId(u64::from(added))]);
}

#[test]
fn the_same_node_key_follows_the_focused_graph() {
    use materialcraft_engine::core::NodeId;
    for kind in ["material", "function", "pixel_processor", "fx_map"] {
        let mut ui = UiState::default();
        for id in ["node.add.node:blur", "node.function.function:add", "node.pattern.pattern:markov2"] {
            ui.shortcut_overrides.insert(id, vec!["B".into()]);
        }
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), ui);
        if kind == "function" {
            app.run("file.new", json!({"kind":"function"})).unwrap();
            app.function_editor = Some(crate::function::FunctionEditor::standalone(app.session.graph));
        } else if kind != "material" {
            let owner = NodeId(app.run("graph.node.add", json!({"def": kind})).unwrap()["id"].as_u64().unwrap());
            if kind == "fx_map" {
                app.pattern_editor = Some(crate::pattern::PatternEditor::new(app.session.graph, owner));
            } else {
                app.function_editor =
                    Some(crate::function::FunctionEditor::new(app.session.graph, owner, crate::function::FunctionTarget::Parameter("function".into())));
            }
        }
        let mut harness = harness_of(app);
        let counts = |app: &MaterialCraftApp| {
            [
                app.session.graph().unwrap().nodes.len(),
                app.function_editor.as_ref().and_then(|editor| editor.current(app)).map_or(0, |graph| graph.nodes.len()),
                app.pattern_editor.as_ref().and_then(|editor| editor.current(app)).map_or(0, |graph| graph.nodes.len()),
            ]
        };
        let mut expected = counts(harness.state());
        expected[match kind {
            "material" => 0,
            "fx_map" => 2,
            _ => 1,
        }] += 1;
        let pos = crate::annotation::camera(harness.state()).rect.left_bottom() + egui::vec2(28.0, -28.0);
        harness.hover_at(pos);
        for pressed in [true, false] {
            harness.event(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            harness.step();
        }
        hold(&mut harness, Modifiers::NONE, Key::B);

        assert_eq!(counts(harness.state()), expected, "one node in {kind} only");
    }
}

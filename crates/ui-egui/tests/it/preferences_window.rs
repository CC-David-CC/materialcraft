//! Edit ▸ Preferences: edits stay in the draft until Apply or OK, and the node creation shortcuts they set

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, Queryable};
use materialcraft_ui_egui::MaterialCraftApp;

fn app() -> MaterialCraftApp {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), super::input_test_ui());
    app.ui.windows.home = false;
    app
}

/// The window alone over the installed runtime; it is drawn while `ui.windows.preferences` is set, as the app's
/// window dispatcher does.
fn window_harness(app: MaterialCraftApp) -> Harness<'static, MaterialCraftApp> {
    let mut harness = Harness::builder()
        .with_size(vec2(1600.0, 960.0))
        .with_pixels_per_point(1.0)
        .with_context_setup(|ctx| {
            MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
        })
        .build_ui_state(
            |ui, app: &mut MaterialCraftApp| {
                if app.ui.windows.preferences {
                    materialcraft_ui_egui::preferences::show(app, ui);
                }
            },
            app,
        );
    harness.run_steps(4);
    harness
}

/// The whole app, for a test whose keys run app commands.
fn app_harness(app: MaterialCraftApp) -> Harness<'static, MaterialCraftApp> {
    let mut harness = Harness::builder().with_size(vec2(1600.0, 960.0)).with_pixels_per_point(1.0).build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    harness.run_steps(6);
    harness
}

fn open(harness: &mut Harness<'static, MaterialCraftApp>) {
    harness.state_mut().ui.windows.preferences = true;
    harness.run_steps(4);
}

fn open_shortcuts() -> Harness<'static, MaterialCraftApp> {
    let mut harness = app_harness(app());
    harness.state_mut().ui.preferences_page = "shortcuts".into();
    open(&mut harness);
    harness
}

fn click(harness: &mut Harness<'static, MaterialCraftApp>, role: Role, label: &str) {
    harness.get(By::new().role(role).label(label)).click();
    harness.run_steps(4);
}

/// Enter on the initial suggestion switches to the full results panel while Preferences stays open.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn inspect_preferences_search_overlays() {
    let Some(dir) = std::env::var_os("MC_SNAPSHOT_DIR").map(std::path::PathBuf::from) else { return };
    if std::env::var("MC_DIALOG_REVIEW").as_deref() != Ok("1") {
        return;
    }
    let capture = |h: &mut Harness<'static, MaterialCraftApp>, name: &str| {
        super::spacing::record(h, &dir, name);
        std::fs::write(dir.join(format!("{name}-accessibility.txt")), format!("{:#?}", h.root())).unwrap();
        h.render().unwrap().save(dir.join(format!("{name}.png"))).unwrap();
    };
    let mut h = Harness::builder().with_size(vec2(1360.0, 900.0)).with_pixels_per_point(1.0).with_render_cursor(false).wgpu().build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app()
    });
    h.run_steps(6);
    open(&mut h);
    click(&mut h, Role::TextInput, "Search settings");
    h.hover_at(egui::Pos2::ZERO);
    h.event(Event::Text("CPU".into()));
    h.run_steps(5);
    assert!(h.get_by_role_and_label(Role::ListBoxOption, "CPU - see all results").rect().is_positive());
    capture(&mut h, "dialog-preferences-search-suggestions");
    h.key_press(Key::Enter);
    h.run_steps(5);
    assert!(h.get_by_role_and_label(Role::List, "Results for \"CPU\"").rect().is_positive());
    capture(&mut h, "dialog-preferences-search-results");
}

/// Types `text` over the number field named `label` and commits it by moving the focus on with Tab (Enter would also
/// press the window's default button).
fn type_number(harness: &mut Harness<'static, MaterialCraftApp>, label: &str, text: &str) {
    let number = || By::new().role(Role::SpinButton).label(label);
    // General can scroll. A field outside its viewport has an empty clipped access rect.
    if !harness.get(number()).rect().is_positive() {
        harness.get(number()).scroll_to_me();
        harness.run_steps(5);
    }
    assert!(harness.get(number()).rect().is_positive(), "{label} did not scroll into view");
    harness.get(number()).click();
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.event(Event::Text(text.into()));
    harness.key_press(Key::Tab);
    harness.run_steps(4);
}

#[test]
fn accent_swatches_preview_the_applied_color() {
    use materialcraft_ui_egui::theme::{Accent, Tokens};

    let mut harness = app_harness(app());
    open(&mut harness);
    let swatch = |h: &Harness<'_, MaterialCraftApp>, role: Role, name: &str| {
        let row = h.get_by_role_and_label(role, name).rect();
        h.output()
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(r) if row.contains_rect(r.rect) && r.rect.width() == r.rect.height() && r.fill.is_opaque() && !r.stroke.is_empty() => {
                    Some(r.fill)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no swatch in {name}"))
    };
    let displayed = |h: &Harness<'_, MaterialCraftApp>| swatch(h, Role::ComboBox, "Accent color");
    let original = displayed(&harness);
    assert_eq!(original, Tokens::default().accent);
    click(&mut harness, Role::ComboBox, "Accent color");
    for color in Accent::ALL {
        let shown = swatch(&harness, Role::ListBoxOption, color.label());
        assert_eq!(shown == original, matches!(color, Accent::Graphite | Accent::Theme), "{color:?}");
    }
    let violet = swatch(&harness, Role::ListBoxOption, "Violet");
    click(&mut harness, Role::ListBoxOption, "Violet");
    assert_eq!(displayed(&harness), violet);
    assert_eq!(harness.state().ui.prefs.accent, Accent::Theme);
    click(&mut harness, Role::Button, "Apply");
    assert_eq!(harness.state().ui.prefs.accent, Accent::Violet);
    assert_eq!(Tokens::get(&harness.ctx).accent_strong, violet);

    click(&mut harness, Role::ComboBox, "Accent color");
    click(&mut harness, Role::ListBoxOption, "Graphite blue");
    click(&mut harness, Role::Button, "OK");
    assert_eq!(harness.state().ui.prefs.accent, Accent::Graphite);
    assert_eq!(Tokens::get(&harness.ctx).accent_strong, original);
}

#[test]
fn draft_limits_preserve_recents_and_undo_until_applied() {
    let mut harness = window_harness(app());
    for _ in 0..3 {
        harness.state_mut().run("graph.node.add", serde_json::json!({"def": "uniform"})).unwrap();
    }
    for path in ["first.sbs", "second.sbs", "third.sbs"] {
        harness.state_mut().ui.add_recent(path);
    }
    let history = harness.state().session.history();
    let undo_limit = harness.state().session.history_prefs.undo_limit;
    open(&mut harness);
    type_number(&mut harness, "Undo history (steps)", "1");
    type_number(&mut harness, "Recent packages list contains", "1");
    assert_eq!(harness.state().session.history(), history, "an edit reached the session before Apply");
    assert_eq!(harness.state().ui.recent.len(), 3, "an edit trimmed the recent list before Apply");

    click(&mut harness, Role::Button, "Cancel");
    assert_eq!(harness.state().session.history(), history);
    assert_eq!(harness.state().session.history_prefs.undo_limit, undo_limit);
    assert_eq!(harness.state().ui.recent.len(), 3);

    open(&mut harness);
    type_number(&mut harness, "Undo history (steps)", "1");
    type_number(&mut harness, "Recent packages list contains", "1");
    click(&mut harness, Role::Button, "Apply");
    assert_eq!(harness.state().session.history_prefs.undo_limit, 1);
    assert_eq!(harness.state().ui.recent, ["third.sbs"]);
}

#[test]
fn draft_cook_cache_budget_reaches_the_session_only_on_apply_or_ok() {
    let mut harness = window_harness(app());
    let initial = harness.state().session.cook_resources.cache_mib;
    assert_ne!(initial, 1024, "the trial picks a size the session does not have");
    open(&mut harness);
    type_number(&mut harness, "Cook cache limit (MiB, 0 = off)", "1024");
    assert_eq!(harness.state().session.cook_resources.cache_mib, initial, "the pick reached the session before Apply");
    click(&mut harness, Role::Button, "Cancel");
    assert_eq!(harness.state().session.cook_resources.cache_mib, initial);

    open(&mut harness);
    type_number(&mut harness, "Cook cache limit (MiB, 0 = off)", "1024");
    click(&mut harness, Role::Button, "Apply");
    assert_eq!(harness.state().session.cook_resources.cache_mib, 1024);

    type_number(&mut harness, "Cook cache limit (MiB, 0 = off)", "0");
    assert_eq!(harness.state().session.cook_resources.cache_mib, 1024, "a second pick reached the session before OK");
    click(&mut harness, Role::Button, "OK");
    assert_eq!(harness.state().session.cook_resources.cache_mib, 0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn draft_cpu_resources_are_searchable_staged_and_reset_with_general() {
    const WORKERS: &str = "CPU worker limit";
    const RESERVED: &str = "Cores reserved for the UI";
    let available = materialcraft_engine::CookResources::available_threads();
    let mut harness = window_harness(app());
    let initial = harness.state().session.cook_resources;
    open(&mut harness);
    click(&mut harness, Role::TextInput, "Search settings");
    harness.event(Event::Text("resources".into()));
    harness.run_steps(4);
    for label in [WORKERS, RESERVED] {
        assert!(harness.get_by_role_and_label(Role::Slider, label).rect().is_positive());
    }

    if available > 1 {
        type_number(&mut harness, WORKERS, "1");
    }
    type_number(&mut harness, RESERVED, "0");
    assert_eq!(harness.state().session.cook_resources, initial);
    click(&mut harness, Role::Button, "Apply");
    let applied = harness.state().session.cook_resources;
    assert_eq!(applied.work_threads, u32::from(available > 1));
    assert_eq!(applied.reserved_cores, 0);
    assert_eq!(harness.state().ui.prefs.cook_resources, applied);

    if available > 1 {
        type_number(&mut harness, WORKERS, &available.to_string());
    }
    assert_eq!(harness.state().session.cook_resources, applied);
    click(&mut harness, Role::Button, "OK");
    assert_eq!(harness.state().session.cook_resources.work_threads, 0, "the maximum follows available CPUs");

    open(&mut harness);
    harness.get_by_role_and_label(Role::Button, "Reset Section").scroll_to_me();
    harness.run_steps(4);
    click(&mut harness, Role::Button, "Reset Section");
    assert_eq!(harness.state().session.cook_resources.reserved_cores, 0, "reset stays in the draft");
    click(&mut harness, Role::Button, "OK");
    assert_eq!(harness.state().session.cook_resources, initial);
}

/// board-q151: in the whole app, Enter in a Preferences number field commits the typed value into the draft and the
/// window stays open, as production's windows never closed on Enter.
#[test]
fn enter_in_a_number_field_commits_and_keeps_preferences_open() {
    let mut harness = app_harness(app());
    let before = harness.state().session.history_prefs.undo_limit;
    let typed = if before == 7 { "8" } else { "7" };
    open(&mut harness);
    harness.get(By::new().role(Role::SpinButton).label("Undo history (steps)")).click();
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.event(Event::Text(typed.into()));
    harness.key_press(Key::Enter);
    harness.run_steps(4);
    assert!(harness.state().ui.windows.preferences, "Enter in the number field closed Preferences");
    assert_eq!(harness.state().session.history_prefs.undo_limit, before, "Enter applied the draft");
    click(&mut harness, Role::Button, "Apply");
    assert_eq!(harness.state().session.history_prefs.undo_limit.to_string(), typed, "Enter committed the typed value to the draft");
}

/// The applied node creation shortcuts, as (command key, binding texts).
fn node_overrides(harness: &Harness<'static, MaterialCraftApp>) -> Vec<(String, Vec<String>)> {
    harness.state().ui.shortcut_overrides.iter().filter(|(key, _)| key.starts_with("node.add.")).map(|(key, texts)| (key.to_owned(), texts.to_vec())).collect()
}

#[test]
fn a_shortcut_is_captured_refused_when_taken_and_adds_its_node_over_the_graph() {
    let mut harness = open_shortcuts();
    click(&mut harness, Role::Tab, "Node creation shortcuts");

    click(&mut harness, Role::Button, "Shortcut for Blur");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run_steps(3);
    // The app hands its toasts to the notice center each frame, which shows the refusal
    assert!(harness.query_all_by_label_contains("is already the shortcut of").next().is_some(), "a chord an app command holds is refused with an error notice");
    assert!(node_overrides(&harness).is_empty(), "the refused chord is not taken");

    click(&mut harness, Role::Button, "Shortcut for Blur");
    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::B);
    harness.run_steps(3);
    assert!(node_overrides(&harness).is_empty(), "the shortcut stays in the draft until OK");

    // The same keys on another entry move the shortcut there; the search brings it into view
    harness.get(By::new().label("Search")).click();
    harness.step();
    harness.event(Event::Text("levels".into()));
    harness.run_steps(3);
    click(&mut harness, Role::Button, "Shortcut for Levels");
    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::B);
    harness.run_steps(3);
    click(&mut harness, Role::Button, "OK");

    let applied = node_overrides(&harness);
    assert_eq!(applied.len(), 1, "the chord moved, so one node shortcut remains, not one per entry: {applied:?}");
    assert!(applied[0].0.ends_with("levels"), "the chord belongs to Levels: {applied:?}");
    assert!(!applied[0].1.is_empty());

    let nodes = harness.state().session.graph().unwrap().nodes.len();
    let blank = harness.state().graph.view.left_bottom() + vec2(12.0, -12.0);
    harness.hover_at(blank);
    for pressed in [true, false] {
        harness.event(Event::PointerButton { pos: blank, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        harness.step();
    }
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::B);
    harness.run_steps(3);
    let graph = harness.state().session.graph().unwrap();
    assert_eq!(graph.nodes.len(), nodes + 1, "the keys over the focused graph add a node");
    assert_eq!(graph.nodes.last().unwrap().def, "levels");
}

/// q162: F6 moves to the next pane by default, but a node shortcut on F6 in the user's overrides (an old node map
/// migrates there) takes the key: F6 over the focused graph adds the node and leaves the keyboard on the graph.
#[test]
fn a_users_f6_node_shortcut_wins_over_the_pane_move() {
    let mut app = app();
    let library = std::sync::Arc::clone(&app.session.library);
    let blur = library.entries(&library.packages).into_iter().find(|entry| entry.label == "Blur" && entry.missing.is_none()).expect("the library lists Blur");
    app.ui.shortcut_overrides.insert(format!("node.add.{}", blur.id), vec!["F6".to_owned()]);
    app.apply_prefs();
    let mut harness = app_harness(app);

    let nodes = harness.state().session.graph().unwrap().nodes.len();
    let blank = harness.state().graph.view.left_bottom() + vec2(12.0, -12.0);
    harness.hover_at(blank);
    for pressed in [true, false] {
        harness.event(Event::PointerButton { pos: blank, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        harness.step();
    }
    harness.run_steps(2);
    let focused = harness.ctx.memory(|memory| memory.focused());
    assert!(focused.is_some(), "a press on the graph gives it the keyboard");
    harness.key_press(Key::F6);
    harness.run_steps(3);
    let graph = harness.state().session.graph().unwrap();
    assert_eq!(graph.nodes.len(), nodes + 1, "F6 over the focused graph adds the node");
    assert_eq!(graph.nodes.last().unwrap().def, "blur");
    assert_eq!(harness.ctx.memory(|memory| memory.focused()), focused, "F6 moved no pane");
}

/// Apply commits only what the user changed: a grid size a command set while the window was open stays.
#[test]
fn apply_keeps_a_preference_a_command_changed_while_open() {
    let mut harness = window_harness(app());
    let initial = harness.state().session.cook_resources.cache_mib;
    assert_ne!(harness.state().ui.prefs.grid_size, 48, "the trial sets a size the preferences do not have");
    open(&mut harness);
    type_number(&mut harness, "Cook cache limit (MiB, 0 = off)", "1024");
    harness.state_mut().run("graph.grid.size", serde_json::json!({"size": 48})).unwrap();
    assert_eq!(harness.state().ui.prefs.grid_size, 48, "the command set the committed size");
    click(&mut harness, Role::Button, "Apply");
    assert_ne!(harness.state().session.cook_resources.cache_mib, initial, "the user's edit applied");
    assert_eq!(harness.state().ui.prefs.grid_size, 48, "Apply put back the grid size the window opened with");
    assert_eq!(harness.state().session.grid_size, 48);
}

/// `ui.set` on another field keeps the open window's staged edit, and closing the window through it drops the edit.
#[test]
fn ui_set_keeps_the_open_preferences_draft() {
    let mut harness = window_harness(app());
    let ctx = egui::Context::default();
    let set = |harness: &mut Harness<'static, MaterialCraftApp>, patch: serde_json::Value| {
        let reply = materialcraft_ui_egui::control::handle(harness.state_mut(), &ctx, "ui.set", &patch);
        assert!(reply.get("error").is_none(), "{reply}");
        harness.run_steps(4);
    };
    open(&mut harness);
    type_number(&mut harness, "Cook cache limit (MiB, 0 = off)", "1024");
    set(&mut harness, serde_json::json!({"preferencesPage": "graph"}));
    set(&mut harness, serde_json::json!({"preferencesPage": "general"}));
    click(&mut harness, Role::Button, "Apply");
    assert_eq!(harness.state().session.cook_resources.cache_mib, 1024, "the staged pick survived the patches");

    type_number(&mut harness, "Cook cache limit (MiB, 0 = off)", "0");
    set(&mut harness, serde_json::json!({"windows": {"preferences": false}}));
    open(&mut harness);
    click(&mut harness, Role::Button, "OK");
    assert_eq!(harness.state().session.cook_resources.cache_mib, 1024, "closing through ui.set dropped the staged pick");
}

#[test]
fn application_shortcuts_apply_cancel_persist_and_reset() {
    let mut harness = open_shortcuts();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::N);
    harness.run_steps(3);
    assert!(!harness.state().ui.windows.new_graph, "Preferences owns the keyboard even between recordings");
    let record = |harness: &mut Harness<'static, MaterialCraftApp>, key| {
        click(harness, Role::Button, "Shortcut for New graph");
        harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, key);
        harness.run_steps(3);
    };
    record(&mut harness, Key::K);
    assert!(harness.state().ui.shortcut_overrides.get("ui.newGraph").is_none());
    click(&mut harness, Role::Button, "Apply");
    let applied = harness.state().ui.shortcut_overrides.clone();
    assert!(applied.get("ui.newGraph").is_some());

    record(&mut harness, Key::J);
    click(&mut harness, Role::Button, "Cancel");
    assert_eq!(harness.state().ui.shortcut_overrides, applied);
    let mut restored = app();
    let stored = serde_json::to_vec(&harness.state().ui).unwrap();
    restored.ui = serde_json::from_slice(&stored).unwrap();
    restored.apply_prefs();
    let mut harness = app_harness(restored);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::N);
    harness.run_steps(3);
    assert!(!harness.state().ui.windows.new_graph);
    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::K);
    harness.run_steps(3);
    assert!(harness.state().ui.windows.new_graph);
    harness.state_mut().ui.windows.new_graph = false;
    harness.run_steps(3);
    open(&mut harness);
    click(&mut harness, Role::Button, "Reset shortcut for New graph");
    click(&mut harness, Role::Button, "OK");
    assert!(harness.state().ui.shortcut_overrides.get("ui.newGraph").is_none());
}

#[test]
fn legacy_bindings_for_removed_actions_do_not_return_to_shortcuts() {
    let pointer = serde_json::json!({"button": "Middle", "key": null, "mods": {"cmd": false, "ctrl": false, "alt": true, "shift": false}});
    let saved = serde_json::json!({
        "windows": {"preferences": true, "pluginManager": true, "shortcuts": true},
        "preferencesPage": "shortcuts",
        "prefs": {"invertZoom": true, "pointerShortcuts": {"ui.pluginManager": [pointer], "ui.help.shortcuts": [pointer], "ui.newGraph": [pointer]}},
        "shortcutOverrides": {"ui.pluginManager": ["Cmd+Shift+K"], "ui.help.shortcuts": ["Cmd+Shift+L"], "ui.newGraph": ["Cmd+Shift+J"]}
    });
    let app = MaterialCraftApp::headless(materialcraft_engine::new_session(), serde_json::from_value(saved).unwrap());
    let restored = serde_json::to_value(&app.ui).unwrap();
    assert!(app.ui.prefs.invert_zoom);
    assert!(restored["windows"].get("pluginManager").is_none());
    assert!(restored["windows"].get("shortcuts").is_none());
    for bindings in [&restored["shortcutOverrides"], &restored["prefs"]["pointerShortcuts"]] {
        assert!(bindings.get("ui.pluginManager").is_none());
        assert!(bindings.get("ui.help.shortcuts").is_none());
        assert!(bindings.get("ui.newGraph").is_some());
    }

    let mut harness = window_harness(app);
    open(&mut harness);
    assert!(harness.query_by_role_and_label(Role::Button, "Shortcut for New graph").is_some());
    harness.get(By::new().label("Search")).click();
    harness.step();
    harness.event(Event::Text("Plugin Manager".into()));
    harness.run_steps(3);
    assert!(harness.query_all_by_label("No matching shortcuts").next().is_some());
}

#[test]
fn creating_nodes_reuses_a_shortcut_across_graph_types() {
    let mut harness = open_shortcuts();
    click(&mut harness, Role::Tab, "Node creation shortcuts");
    for (kind, node) in [("Compositing graph", "Blur"), ("Function graph", "Add"), ("FX-Map graph", "Switch")] {
        click(&mut harness, Role::Tab, kind);
        harness.get(By::new().label("Search")).click();
        harness.step();
        harness.event(Event::Text(node.into()));
        harness.run_steps(3);
        click(&mut harness, Role::Button, &format!("Shortcut for {node}"));
        harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::B);
        harness.run_steps(3);
    }
    click(&mut harness, Role::Button, "Apply");
    let assigned = |harness: &Harness<'static, MaterialCraftApp>| {
        harness.state().ui.shortcut_overrides.iter().filter(|(key, texts)| key.starts_with("node.") && !texts.is_empty()).count()
    };
    assert_eq!(assigned(&harness), 3);
    click(&mut harness, Role::Button, "Remove all node shortcuts for this graph type");
    click(&mut harness, Role::Button, "OK");
    assert_eq!(assigned(&harness), 2, "only FX-Map assignments were cleared");
}

#[test]
fn an_unassigned_mouse_gesture_survives_reopening_and_can_be_reset() {
    let mut harness = app_harness(app());
    let original = harness.state().ui.prefs.clone();
    harness.state_mut().ui.preferences_page = "shortcuts".into();
    open(&mut harness);
    click(&mut harness, Role::Tab, "Mouse");
    click(&mut harness, Role::Button, "Remove shortcut 2 for Pan");
    click(&mut harness, Role::Button, "Shortcut for Pan");
    harness.key_press(Key::Backspace);
    harness.run_steps(3);
    assert_eq!(harness.state().ui.prefs, original, "the change is staged");
    click(&mut harness, Role::Button, "OK");
    assert_ne!(harness.state().ui.prefs, original);

    let saved = serde_json::to_vec(&harness.state().ui).unwrap();
    let restored = MaterialCraftApp::headless(materialcraft_engine::new_session(), serde_json::from_slice(&saved).unwrap());
    let mut harness = app_harness(restored);
    open(&mut harness);
    click(&mut harness, Role::Tab, "Mouse");
    click(&mut harness, Role::Button, "Reset shortcut for Pan");
    click(&mut harness, Role::Button, "OK");
    assert_eq!(harness.state().ui.prefs, original, "the stored override was removed");
}

#[test]
fn adding_an_alternative_keeps_the_original_until_only_that_slot_is_cleared() {
    let mut harness = open_shortcuts();
    click(&mut harness, Role::Button, "Add shortcut for New graph");
    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::K);
    harness.run_steps(3);
    click(&mut harness, Role::Button, "Apply");
    click(&mut harness, Role::Button, "Shortcut 2 for New graph");
    harness.key_press(Key::Backspace);
    harness.run_steps(3);
    click(&mut harness, Role::Button, "OK");
    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::K);
    harness.run_steps(4);
    assert!(!harness.state().ui.windows.new_graph);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::N);
    harness.run_steps(4);
    assert!(harness.state().ui.windows.new_graph);
}

#[test]
fn apply_refuses_a_conflicting_assignment_added_after_recording() {
    let mut h = open_shortcuts();
    click(&mut h, Role::Button, "Add shortcut for New graph");
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::K);
    h.run_steps(3);
    let patch = serde_json::json!({"shortcutOverrides": {"ui.newFunctionGraph": ["Cmd+Shift+K"]}});
    let reply = materialcraft_ui_egui::control::handle(h.state_mut(), &egui::Context::default(), "ui.set", &patch);
    assert!(reply.get("error").is_none(), "{reply}");
    h.run_steps(3);
    // Recording an unrelated key must not absorb the new holder into the draft
    click(&mut h, Role::Button, "Add shortcut for Save");
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::J);
    h.run_steps(3);
    click(&mut h, Role::Button, "OK");
    assert!(h.state().ui.windows.preferences);
    assert!(h.state().ui.shortcut_overrides.get("ui.newGraph").is_none());
    assert!(h.state().ui.shortcut_overrides.get("ui.newFunctionGraph").is_some());
    assert!(h.query_all_by_label_contains("is already the shortcut of").next().is_some());
    click(&mut h, Role::Button, "Remove shortcut 2 for New graph");
    click(&mut h, Role::Button, "OK");
    assert!(!h.state().ui.windows.preferences);
}

#[test]
fn a_mouse_conflict_added_by_automation_keeps_the_draft_and_both_committed_stores_intact() {
    let mut h = open_shortcuts();
    click(&mut h, Role::Button, "Shortcut for New graph");
    let pos = h.get_by_label("OK").rect().center();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::SHIFT });
        h.run_steps(2);
    }
    let pointer = serde_json::json!({"button": "Left", "key": null, "mods": {"cmd": false, "ctrl": false, "alt": false, "shift": true}});
    let patch = serde_json::json!({"prefs": {"pointerShortcuts": {"ui.newFunctionGraph": [pointer]}}});
    let reply = materialcraft_ui_egui::control::handle(h.state_mut(), &egui::Context::default(), "ui.set", &patch);
    assert!(reply.get("error").is_none(), "{reply}");
    h.run_steps(3);
    let saved = h.state().ui.prefs.clone();
    click(&mut h, Role::Button, "OK");
    assert!(h.state().ui.windows.preferences);
    assert!(h.query_all_by_label_contains("is already the shortcut of Function").next().is_some());
    assert_eq!(h.state().ui.prefs, saved);
    assert!(h.state().ui.shortcut_overrides.get("ui.newGraph").is_none());

    click(&mut h, Role::Button, "Shortcut for New graph");
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::K);
    h.run_steps(3);
    click(&mut h, Role::Button, "OK");
    assert!(!h.state().ui.windows.preferences);
    assert_eq!(h.state().ui.prefs, saved);
    assert!(h.state().ui.shortcut_overrides.get("ui.newGraph").is_some());
}

#[test]
fn deleting_a_displayed_pointer_shortcut_keeps_keys_added_by_automation() {
    let mut h = open_shortcuts();
    click(&mut h, Role::Button, "Add shortcut for New graph");
    let pos = h.get_by_label("OK").rect().center();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::SHIFT });
        h.run_steps(2);
    }
    click(&mut h, Role::Button, "Apply");
    let patch = serde_json::json!({"shortcutOverrides": {"ui.newGraph": ["Cmd+N", "Cmd+Shift+K"]}});
    let reply = materialcraft_ui_egui::control::handle(h.state_mut(), &egui::Context::default(), "ui.set", &patch);
    assert!(reply.get("error").is_none(), "{reply}");
    h.run_steps(3);
    click(&mut h, Role::Button, "Remove shortcut 2 for New graph");
    click(&mut h, Role::Button, "OK");
    assert_eq!(h.state().ui.shortcut_overrides.get("ui.newGraph").unwrap().len(), 2);
    let pos = h.state().graph.view.center();
    h.hover_at(pos);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::SHIFT });
        h.run_steps(2);
    }
    assert!(!h.state().ui.windows.new_graph);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::K);
    h.run_steps(3);
    assert!(h.state().ui.windows.new_graph);
}

#[test]
fn apply_refuses_competing_gestures_until_the_independent_edit_uses_a_different_button() {
    let mut h = open_shortcuts();
    click(&mut h, Role::Button, "Add shortcut for New graph");
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::K);
    h.run_steps(3);
    click(&mut h, Role::Tab, "Mouse");
    click(&mut h, Role::Button, "Shortcut 2 for Pan");
    let pos = h.get_by_label("OK").rect().center();
    let modifiers = Modifiers::SHIFT | Modifiers::ALT;
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers });
        h.run_steps(2);
    }

    let set_zoom = |h: &mut Harness<'static, MaterialCraftApp>, button: &str| {
        let input = serde_json::json!({"button": button, "key": null, "mods": {"cmd": false, "ctrl": false, "alt": true, "shift": true}});
        let patch = serde_json::json!({"prefs": {"gestures": {"zoom": [input]}}});
        let reply = materialcraft_ui_egui::control::handle(h.state_mut(), &egui::Context::default(), "ui.set", &patch);
        assert!(reply.get("error").is_none(), "{reply}");
        h.run_steps(3);
    };
    set_zoom(&mut h, "Left");
    let saved = h.state().ui.prefs.clone();
    click(&mut h, Role::Button, "OK");

    assert!(h.state().ui.windows.preferences);
    assert!(h.query_all_by_label_contains("is already the shortcut of Zoom").next().is_some());
    assert_eq!(h.state().ui.prefs, saved);
    assert!(h.state().ui.shortcut_overrides.get("ui.newGraph").is_none());

    set_zoom(&mut h, "Right");
    click(&mut h, Role::Button, "OK");
    assert!(!h.state().ui.windows.preferences);
    let prefs = serde_json::to_value(&h.state().ui.prefs).unwrap();
    assert_eq!(prefs["gestures"]["pan"][1]["button"], "Left");
    assert_eq!(prefs["gestures"]["zoom"][0]["button"], "Right");
    assert!(h.state().ui.shortcut_overrides.get("ui.newGraph").is_some());
}

#[test]
fn a_recorded_mouse_alternative_pans_without_clicking_through_preferences() {
    let mut harness = open_shortcuts();
    click(&mut harness, Role::Tab, "Mouse");
    click(&mut harness, Role::Button, "Shortcut 2 for Pan");
    let pos = harness.get_by_label("OK").rect().center();
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::SHIFT | Modifiers::ALT };
    for key in [Key::AltLeft, Key::ShiftLeft] {
        harness.event(Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: Modifiers::ALT | Modifiers::SHIFT });
    }
    for pressed in [true, false] {
        harness.event(button(pos, pressed));
        harness.run_steps(3);
    }
    assert!(harness.state().ui.windows.preferences);
    click(&mut harness, Role::Button, "OK");
    let start = harness.state().graph.view.center();
    let end = start + vec2(40.0, 25.0);
    harness.hover_at(start);
    harness.run_steps(3);
    let before = harness.state().ui.graph_camera;
    harness.event(button(start, true));
    harness.step();
    harness.hover_at(end);
    harness.step();
    harness.event(button(end, false));
    harness.run_steps(4);
    assert_ne!(harness.state().ui.graph_camera.pan, before.pan);
    assert_eq!(harness.state().ui.graph_camera.zoom, before.zoom);
}

fn click_primary(harness: &mut Harness<'static, MaterialCraftApp>, pos: egui::Pos2, modifiers: Modifiers) {
    for pressed in [true, false] {
        harness.event(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers });
        harness.run_steps(2);
    }
}

#[test]
fn clicking_ok_while_recording_keeps_plain_clicks_and_the_original_shortcut() {
    let mut harness = open_shortcuts();
    click(&mut harness, Role::Button, "Shortcut for New graph");
    let ok = harness.get_by_label("OK").rect().center();
    click_primary(&mut harness, ok, Modifiers::NONE);
    assert!(!harness.state().ui.windows.preferences, "OK should work on the first click");

    let canvas = harness.state().graph.view.center();
    harness.hover_at(canvas);
    harness.run_steps(2);
    click_primary(&mut harness, canvas, Modifiers::NONE);
    assert!(!harness.state().ui.windows.new_graph, "a canvas click must still select");

    harness.key_press_modifiers(Modifiers::COMMAND, Key::N);
    harness.run_steps(4);
    assert!(harness.state().ui.windows.new_graph);
}

#[test]
fn a_saved_plain_click_command_does_not_intercept_the_canvas() {
    let mut harness = app_harness(app());
    let pointer = serde_json::json!({"button": "Left", "key": null, "mods": {"cmd": false, "ctrl": false, "alt": false, "shift": false}});
    let patch = serde_json::json!({"prefs": {"pointerShortcuts": {"ui.newGraph": [pointer]}}});
    let reply = materialcraft_ui_egui::control::handle(harness.state_mut(), &egui::Context::default(), "ui.set", &patch);
    assert!(reply.get("error").is_none(), "{reply}");

    let canvas = harness.state().graph.view.center();
    harness.hover_at(canvas);
    harness.run_steps(2);
    click_primary(&mut harness, canvas, Modifiers::NONE);

    assert!(!harness.state().ui.windows.new_graph);
}

#[test]
fn a_mouse_shortcut_can_replace_an_application_key() {
    let mut harness = open_shortcuts();
    click(&mut harness, Role::Button, "Shortcut for New graph");
    let record = harness.get_by_label("OK").rect().center();
    click_primary(&mut harness, record, Modifiers::SHIFT);
    assert!(!harness.state().ui.windows.new_graph);
    click(&mut harness, Role::Button, "OK");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::N);
    harness.run_steps(4);
    assert!(!harness.state().ui.windows.new_graph);
    let canvas = harness.state().graph.view.center();
    harness.hover_at(canvas);
    harness.run_steps(2);
    click_primary(&mut harness, canvas, Modifiers::SHIFT);
    assert!(harness.state().ui.windows.new_graph);
}

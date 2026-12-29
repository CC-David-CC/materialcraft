//! Popup and dialog surfaces over the same application chrome.
use egui::{Key, accesskit::Role, vec2};
use egui_kittest::{
    Harness,
    kittest::{By, Queryable},
};
use materialcraft_ui_egui::{MaterialCraftApp, UiState, menus, unsaved};
use serde_json::json;

fn capture(h: &mut Harness<'static, MaterialCraftApp>, name: &str) {
    let Some(directory) = std::env::var_os("MC_SNAPSHOT_DIR").map(std::path::PathBuf::from) else { return };
    std::fs::create_dir_all(&directory).unwrap();
    let frame = h.render().unwrap();
    let tree = format!("{:#?}", h.root());
    frame.save(directory.join(format!("dialog-{name}.png"))).unwrap();
    std::fs::write(directory.join(format!("dialog-{name}-accessibility.txt")), tree).unwrap();
}

#[test]
fn canceling_the_save_prompt_preserves_edits_and_releases_focus_for_the_next_dialog() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.ui.windows.home = false;
    app.run("graph.node.add", json!({"def":"uniform"})).unwrap();
    let builder = Harness::builder().with_size(vec2(1360.0, 900.0)).with_pixels_per_point(1.0).with_render_cursor(false);
    let builder = if std::env::var_os("MC_SNAPSHOT_DIR").is_some() { builder.wgpu() } else { builder };
    let mut h = builder.build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    h.run_steps(6);
    unsaved::guard(h.state_mut(), unsaved::Guarded::Quit);
    h.run_steps(8);
    capture(&mut h, "unsaved");
    let prompt = h.get(By::new().role(Role::AlertDialog));
    let save = prompt.get_by_role_and_label(Role::Button, "Save");
    assert!(prompt.rect().contains_rect(save.rect()) && save.is_focused());

    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(unsaved::held(h.state()).is_none() && h.state().session.modified);

    h.state_mut().ui.windows.preferences = true;
    h.run_steps(8);
    capture(&mut h, "preferences");
    let settings = h.get_by_role_and_label(Role::Dialog, "Preferences").rect();
    let field = h.get_by_role_and_label(Role::TextInput, "Search settings");
    assert!(settings.contains_rect(field.rect()));
    field.focus();
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::TextInput, "Search settings").is_focused());

    if std::env::var_os("MC_SNAPSHOT_DIR").is_some() && std::env::var_os("MC_DIALOG_REVIEW").is_some() {
        review_app_windows(&mut h);
    }
}

/// Keep the full multi-window render out of routine keyboard checks. Request it with
/// MC_DIALOG_REVIEW=1 and MC_SNAPSHOT_DIR when reviewing app-wide theme changes.
fn review_app_windows(h: &mut Harness<'static, MaterialCraftApp>) {
    let ctx = h.ctx.clone();
    let mut missing = Vec::new();
    let mut review = |h: &mut Harness<'static, MaterialCraftApp>, name: &str, role: Role, label: &'static str| {
        if h.query_by_role_and_label(role, label).is_some() {
            capture(h, name);
        } else {
            missing.push(label);
        }
    };
    h.state_mut().ui.windows = Default::default();
    h.run_steps(3);
    let source = h.state().session.selection[0];
    h.state_mut().run("graph.node.add", json!({"def": "output", "at": [300, 0], "connectFrom": {"node": source}})).unwrap();
    for (command, name, label) in [
        ("ui.home", "home", "Home"),
        ("ui.about", "about", "About MaterialCraft"),
        ("ui.export", "export", "Export outputs"),
        ("ui.help.shortcuts", "shortcuts", "Shortcuts"),
        ("ui.newFunctionGraph", "function", "New function graph"),
    ] {
        h.state_mut().ui.windows = Default::default();
        h.run_steps(3);
        menus::invoke(h.state_mut(), &ctx, command);
        h.run_steps(6);
        review(h, name, Role::Dialog, label);
    }
    h.get_by_role_and_label(Role::Label, "Graph name help").hover();
    h.run_steps(5);
    review(h, "name-help", Role::Button, "Learn more");
    escape(h);
    h.state_mut().ui.windows = Default::default();
    h.run_steps(4);

    click(h, Role::MenuItem, "Materials");
    review(h, "materials-menu", Role::Menu, "Materials");
    click(h, Role::MenuItem, "Add");
    review(h, "material-name", Role::Dialog, "Enter Material Name");
    escape(h);

    // An unused filter gives the cleanup report a node to remove.
    h.state_mut().run("graph.node.add", json!({"def":"blur", "at":[0, 270]})).unwrap();
    h.run_steps(6);
    click(h, Role::Button, "Expose as graph input");
    review(h, "parameter-menu", Role::Menu, "Expose as graph input");
    click(h, Role::MenuItem, "Intensity");
    review(h, "expose", Role::Dialog, "Expose Parameter");
    escape(h);

    click(h, Role::Button, "Remove unused nodes");
    review(h, "cleanup-menu", Role::Menu, "Remove unused nodes");
    click(h, Role::MenuItem, "This graph only");
    review(h, "cleanup", Role::AlertDialog, "Clean graph(s)");
    escape(h);

    click(h, Role::Button, "Tools");
    review(h, "tools", Role::Menu, "Tools");
    click(h, Role::MenuItem, "Export layered PSD...");
    review(h, "layers", Role::Dialog, "PSD exporter");
    assert!(missing.is_empty(), "expected open surfaces were absent: {missing:?}");
}

fn click(h: &mut Harness<'static, MaterialCraftApp>, role: Role, name: &str) {
    h.get_by_role_and_label(role, name).click();
    h.run_steps(5);
}

fn escape(h: &mut Harness<'static, MaterialCraftApp>) {
    h.key_press(Key::Escape);
    h.run_steps(4);
}

#[test]
fn canceling_a_material_name_does_not_hide_a_parameter_draft_or_prevent_reopening() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.ui.windows.home = false;
    app.run("graph.node.add", json!({"def":"blur"})).unwrap();
    let mut h = Harness::builder().with_size(vec2(1360.0, 900.0)).with_pixels_per_point(1.0).build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
        app
    });
    h.run_steps(6);
    click(&mut h, Role::MenuItem, "Materials");
    click(&mut h, Role::MenuItem, "Add");
    assert!(h.get_by_role_and_label(Role::TextInput, "Name").is_focused());
    escape(&mut h);

    for (button, item) in [("Expose as graph input", "Intensity"), ("Parameter actions: Intensity", "Expose as graph input")] {
        click(&mut h, Role::Button, button);
        click(&mut h, Role::MenuItem, item);
        let dialog = h.get_by_role_and_label(Role::Dialog, "Expose Parameter");
        assert!(dialog.get_by_role_and_label(Role::TextInput, "Identifier").is_focused());
        let help = dialog.get(By::new().role(Role::Label).label_contains("MCMAT"));
        assert!(dialog.rect().contains_rect(help.rect()));
        escape(&mut h);
        assert!(h.query_by_role_and_label(Role::Dialog, "Expose Parameter").is_none());
        assert!(h.state().session.graph().unwrap().exposed.is_empty());
    }
    h.get_by_role_and_label(Role::Button, "Expose as graph input").focus();
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(h.get_by_role_and_label(Role::MenuItem, "Intensity").is_focused());
    h.key_press(Key::Enter);
    h.run_steps(5);
    assert!(h.query_by_role_and_label(Role::Dialog, "Expose Parameter").is_some(), "Enter on Intensity opens its draft");
}

//! Optional native renders of menus opened with the same pointer and keyboard input as the editor.
use std::path::Path;

use egui::{Event, Key, Modifiers, PointerButton, Pos2, accesskit::Role, vec2};
use egui_kittest::{
    Harness,
    kittest::{By, Queryable},
};
use materialcraft_ui_egui::{MaterialCraftApp, UiState, menus};
use serde_json::json;

type Editor = Harness<'static, MaterialCraftApp>;

fn capture(h: &mut Editor, directory: &Path, name: &str) {
    super::spacing::record(h, directory, &format!("menu-{name}"));
    let image = h.render().unwrap();
    let tree = format!("{:#?}", h.root());
    image.save(directory.join(format!("menu-{name}.png"))).unwrap();
    std::fs::write(directory.join(format!("menu-{name}-accessibility.txt")), tree).unwrap();
}

fn dismiss(h: &mut Editor) {
    h.key_press(Key::Escape);
    h.run_steps(3);
}

fn submenu(h: &mut Editor, directory: &Path, row: &str, name: &str) {
    h.get_by_role_and_label(Role::MenuItem, row).hover();
    h.run_steps(5);
    h.get_by_role_and_label(Role::Menu, row);
    capture(h, directory, name);
    dismiss(h);
}

fn bar(h: &mut Editor, directory: &Path) {
    for label in ["File", "Edit", "Tools", "Windows", "Help"] {
        h.get_by_role_and_label(Role::MenuItem, label).click();
        h.run_steps(4);
        h.get_by_role_and_label(Role::Menu, label);
        capture(h, directory, &label.to_lowercase());
        if label == "File" {
            submenu(h, directory, "New", "file-new");
            submenu(h, directory, "Recent packages", "file-recent");
        }
        dismiss(h);
    }
}

fn explorer(h: &mut Editor, directory: &Path) {
    let package = h.state().session.pkg.name.clone();
    let graph = h.state().session.graph().unwrap().name.clone();
    h.get(By::new().role(Role::TreeItem).label_contains(&package)).click_secondary();
    h.run_steps(4);
    h.get_by_role_and_label(Role::MenuItem, "New");
    capture(h, directory, "explorer-package");
    for (label, name) in [("New", "new"), ("Import", "import"), ("Send to", "send-to")] {
        submenu(h, directory, label, &format!("explorer-{name}"));
    }
    dismiss(h);
    h.get_by_role_and_label(Role::TreeItem, &graph).click_secondary();
    h.run_steps(4);
    h.get_by_role_and_label(Role::MenuItem, "Open");
    capture(h, directory, "explorer-graph");
    dismiss(h);
    h.state_mut().run("folder.create", json!({"name":"Patterns"})).unwrap();
    h.run_steps(3);
    h.get_by_role_and_label(Role::TreeItem, "Patterns").click_secondary();
    h.run_steps(4);
    h.get_by_role_and_label(Role::Menu, "Folder menu");
    capture(h, directory, "explorer-folder");
    dismiss(h);
    // A small in-memory vector resource exercises the resource-only menus without opening a file chooser.
    let vector = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><circle cx="4" cy="4" r="3"/></svg>"#;
    let resource = materialcraft_engine::file_cmds::add_resource(&mut h.state_mut().session, "Circle.svg", vector.to_vec(), None).unwrap();
    h.run_steps(4);
    for (label, menu, name) in [("Resources", "Folder menu", "resources"), (resource.as_str(), "Resource menu", "resource")] {
        h.get_by_role_and_label(Role::TreeItem, label).click_secondary();
        h.run_steps(4);
        h.get_by_role_and_label(Role::Menu, menu);
        capture(h, directory, &format!("explorer-{name}"));
        dismiss(h);
    }
}

fn library(h: &mut Editor, directory: &Path) {
    for (label, role, row, name) in
        [("Filter", Role::MenuItemCheckBox, "Functions", "library-filter"), ("View modes", Role::MenuItemRadio, "List Icons", "library-view")]
    {
        h.get_by_role_and_label(Role::Button, label).click();
        h.run_steps(4);
        h.get_by_role_and_label(role, row);
        capture(h, directory, name);
        dismiss(h);
    }
    h.get_by_label("Library entries").get_by_role_and_label(Role::ListItem, "Blur").click_secondary();
    h.run_steps(4);
    h.get_by_role_and_label(Role::MenuItem, "Add to graph");
    capture(h, directory, "library-entry");
    dismiss(h);
    h.get_by_role_and_label(Role::TreeItem, "Atomic nodes").click_secondary();
    h.run_steps(4);
    h.get_by_role_and_label(Role::Menu, "Library category");
    capture(h, directory, "library-category");
    dismiss(h);
}

fn right_click(h: &mut Editor, pos: Pos2) {
    h.hover_at(pos);
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(4);
}

fn canvas(h: &mut Editor, directory: &Path, label: &str, name: &str) {
    let view = h.get_by_role_and_label(Role::Canvas, label).rect();
    let point = view.left_top().lerp(view.center(), 0.35);
    right_click(h, point);
    h.get_by_role_and_label(Role::MenuItem, "Add Node");
    capture(h, directory, name);
    submenu(h, directory, "Add Node", &format!("{name}-add"));
    dismiss(h);
    if label != "Graph" {
        h.get_by_role_and_label(Role::Button, "Remove unused nodes").click();
        h.run_steps(4);
        h.get_by_role_and_label(Role::MenuItem, "Remove unused nodes for this graph only");
        capture(h, directory, &format!("{name}-cleanup"));
        dismiss(h);
    }
    // Space in an FX-Map opens the same context menu already captured above.
    if label == "FX-Map graph" {
        return;
    }
    h.hover_at(point);
    h.run_steps(2);
    let ctx = h.ctx.clone();
    menus::invoke(h.state_mut(), &ctx, "ui.graph.nodeSearch");
    h.run_steps(5);
    assert!(h.query_all(By::new().label_contains("Search nodes")).next().is_some(), "{name} search did not open");
    capture(h, directory, &format!("{name}-search"));
    dismiss(h);
}

#[test]
fn review_menus() {
    if std::env::var("MC_DIALOG_REVIEW").as_deref() != Ok("1") {
        return;
    }
    let Some(directory) = std::env::var_os("MC_SNAPSHOT_DIR").map(std::path::PathBuf::from) else { return };
    std::fs::create_dir_all(&directory).unwrap();
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.session.graph_mut().unwrap().size = [6; 2];
    app.ui.windows.home = false;
    app.ui.recent = vec!["Wood.mcraft".into(), "Tile.mcraft".into()];
    app.ui.library_category = "Atomic nodes".into();
    let mut h = Harness::builder().with_size(vec2(1600.0, 960.0)).with_pixels_per_point(1.0).with_render_cursor(false).wgpu().build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    h.run_steps(6);
    bar(&mut h, &directory);
    explorer(&mut h, &directory);
    library(&mut h, &directory);
    canvas(&mut h, &directory, "Graph", "graph");

    let source = h.state_mut().run("graph.node.add", json!({"def":"fx_map","at":[0,0]})).unwrap();
    let target = h.state_mut().run("graph.node.add", json!({"def":"levels","at":[300,0]})).unwrap();
    h.state_mut().run("graph.connect", json!({"from":source["id"],"to":target["id"],"toPort":"input"})).unwrap();
    h.run_steps(6);
    let [from, _, _, to] = h.state().graph.wires[0].1;
    right_click(&mut h, from.lerp(to, 0.5));
    h.get_by_role_and_label(Role::Menu, "Link");
    capture(&mut h, &directory, "graph-wire");
    dismiss(&mut h);
    h.run_steps(5);
    let node = h.state().graph.rects[0].1.center();
    right_click(&mut h, node);
    h.get_by_role_and_label(Role::MenuItem, "Edit graph");
    capture(&mut h, &directory, "graph-node");
    for (label, name) in [("View output in 2D view", "graph-view-2d"), ("View in 3D view", "graph-view-3d"), ("Reset and view in 3D view", "graph-reset-3d")] {
        submenu(&mut h, &directory, label, name);
    }
    h.get_by_role_and_label(Role::MenuItem, "Edit graph").click();
    h.run_steps(6);
    canvas(&mut h, &directory, "FX-Map graph", "fx-map");
    h.get_by_role_and_label(Role::Button, "FX-Map").click_secondary();
    h.run_steps(4);
    h.get_by_role_and_label(Role::Menu, "Breadcrumb actions");
    capture(&mut h, &directory, "graph-breadcrumb");
    dismiss(&mut h);

    h.state_mut().run("file.new", json!({"kind":"function"})).unwrap();
    h.run_steps(6);
    canvas(&mut h, &directory, "Function Graph", "function");
}

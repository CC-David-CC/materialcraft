//! Opt-in inspection of the real dock controls, menus and popovers in an in-memory project.
use egui::{Key, accesskit::Role, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use materialcraft_ui_egui::{MaterialCraftApp, UiState, docking::Panel};
use serde_json::json;
use std::path::Path;

type Window = Harness<'static, MaterialCraftApp>;

fn window() -> Window {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.ui.windows.home = false;
    app.run("file.new", json!({"template":"empty","size":128})).unwrap();
    let source = app.run("graph.node.add", json!({"def":"uniform","params":{"color":[0.12,0.35,0.65,1.0]}})).unwrap()["id"].clone();
    for (name, y) in [("basecolor", 0), ("roughness", 250)] {
        app.run("graph.node.add", json!({"def":"output","at":[320,y],"params":{"identifier":name},"connectFrom":{"node":source}})).unwrap();
    }
    app.run("graph.select", json!({"ids":[source]})).unwrap();
    app.run("view.2d", json!({"node":source})).unwrap();
    app.session.cook();
    let mut h = Harness::builder().with_size(vec2(1600.0, 1080.0)).with_pixels_per_point(1.0).with_render_cursor(false).wgpu().build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
        app
    });
    h.run_steps(8);
    h
}

fn capture(h: &mut Window, dir: &Path, name: &str) {
    super::spacing::record(h, dir, name);
    let tree = format!("{:#?}", h.root());
    h.render().unwrap().save(dir.join(format!("{name}.png"))).unwrap();
    std::fs::write(dir.join(format!("{name}-accessibility.txt")), tree).unwrap();
}

fn click(h: &mut Window, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(5);
}

fn escape(h: &mut Window) {
    h.key_press(Key::Escape);
    h.run_steps(4);
}

fn popup(h: &mut Window, dir: &Path, name: &str, role: Role, label: &str, shown: &str) {
    click(h, role, label);
    assert!(h.query_all_by_label(shown).next().is_some(), "{name}: missing {shown}");
    capture(h, dir, name);
    escape(h);
}

/// Console and History open floating. Capture each on its own so their default
/// locations do not obscure one another.
fn floating_panels(dir: &Path) {
    for (panel, name) in [(Panel::Console, "dock-console"), (Panel::History, "dock-history")] {
        let mut h = window();
        click(&mut h, Role::MenuItem, "Windows");
        click(&mut h, Role::MenuItemCheckBox, panel.name());
        h.hover_at(egui::Pos2::ZERO);
        h.run_steps(4);
        assert!(h.state().ui.dock.is_visible(panel));
        capture(&mut h, dir, name);
    }
}

fn properties(dir: &Path) {
    let mut h = window();
    h.get_by_role_and_label(Role::ColorWell, "Color").scroll_to_me();
    h.run_steps(4);
    click(&mut h, Role::ColorWell, "Color");
    let pos = h.get_by_role_and_label(Role::Dialog, "Color Editor").get_by_role_and_label(Role::Slider, "Saturation").rect().center();
    capture(&mut h, dir, "properties-color-editor");
    h.hover_at(pos);
    h.run_steps(16);
    capture(&mut h, dir, "properties-color-hover");
    let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.event(press(true));
    h.run_steps(20);
    capture(&mut h, dir, "properties-color-pressed");
    h.event(press(false));
    h.run_steps(4);
    escape(&mut h);
    popup(&mut h, dir, "properties-color-actions", Role::Button, "Parameter actions: Color", "Empty function");
    let inheritance = "Tiling mode inheritance: Relative to parent";
    popup(&mut h, dir, "properties-inheritance", Role::Button, inheritance, "Absolute");
    click(&mut h, Role::Button, inheritance);
    click(&mut h, Role::MenuItemRadio, "Absolute");
    popup(&mut h, dir, "properties-tiling", Role::ComboBox, "Tiling mode", "No tiling");

    // A driver on an inspected background graph opens the editable JSON popover.
    let id = h.state().session.selection[0];
    h.state_mut().run("graph.node.function", json!({"id":id,"param":"color","mode":"constant"})).unwrap();
    h.run_steps(5);
    click(&mut h, Role::Button, "Pin Uniform color - Properties");
    h.state_mut().run("file.new", json!({"template":"empty","size":128})).unwrap();
    h.run_steps(6);
    popup(&mut h, dir, "properties-function-text", Role::Button, "Edit function as text", "Function JSON");
}

fn graph(dir: &Path) {
    let mut h = window();
    capture(&mut h, dir, "workspace");
    h.state_mut().ui.prefs.tab_opens_node_search = true;
    h.hover_at(h.state().graph.view.center());
    h.run_steps(3);
    h.key_press(Key::Tab);
    h.run_steps(5);
    assert!(h.query_by_label_contains("Search nodes").is_some());
    capture(&mut h, dir, "graph-node-search");
    escape(&mut h);
    for (name, opener, row) in [
        ("graph-information", "Information", "Display connector name"),
        ("graph-link-mode", "Link creation mode", "Standard"),
        ("graph-reset", "Reset", "Reset all"),
        ("graph-variables", "Variables", "$size"),
        ("graph-node-types", "Node type", "All"),
        ("graph-search-options", "Search options", "Search in fuzzy mode"),
    ] {
        popup(&mut h, dir, name, Role::Button, opener, row);
    }
    h.set_size(vec2(1280.0, 900.0));
    h.run_steps(6);
    popup(&mut h, dir, "library-tools", Role::Button, "More library tools", "More Library Tools");
    for (name, opener, title) in [
        ("graph-more-nodes", "More nodes", "Output"),
        ("graph-parent-size", "Show the parent size", "Parent Size"),
        ("graph-alignment", "More alignment tools", "Node Alignment Tools"),
    ] {
        popup(&mut h, dir, name, Role::Button, opener, title);
    }
}

fn image(dir: &Path) {
    let mut h = window();
    popup(&mut h, dir, "view-2d-channels", Role::ComboBox, "Channels shown", "Red");
    let output = h.state().session.graph().unwrap().nodes.iter().find(|n| n.def == "output").unwrap().id;
    h.state_mut().run("view.2d", json!({"node":output})).unwrap();
    h.state_mut().session.cook();
    h.run_steps(6);
    popup(&mut h, dir, "view-2d-outputs", Role::Button, "Select output", "Roughness (roughness)");
    click(&mut h, Role::Button, "Image Information");
    capture(&mut h, dir, "view-2d-information");
    click(&mut h, Role::Button, "Image Information");
    h.set_size(vec2(1600.0, 1440.0));
    h.run_steps(5);
    click(&mut h, Role::Button, "Display Histogram");
    assert!(h.query_by_label("Histogram plot").is_some());
    capture(&mut h, dir, "view-2d-histogram");
    click(&mut h, Role::Button, "Sqrt");
    h.hover_at(egui::pos2(0.0, 0.0));
    h.run_steps(6);
    capture(&mut h, dir, "view-2d-histogram-sqrt");
    popup(&mut h, dir, "view-2d-histogram-channel", Role::ComboBox, "Histogram channel", "Alpha");
    h.get_by_label("Histogram bit depth").scroll_to_me();
    h.run_steps(6);
    popup(&mut h, dir, "view-2d-histogram-depth", Role::ComboBox, "Histogram bit depth", "8 bits");
}

fn scene(dir: &Path) {
    let mut h = window();
    h.get_by_role_and_label(Role::Canvas, "3D view").click_secondary();
    h.run_steps(5);
    assert!(h.query_by_role_and_label(Role::Menu, "3D view menu").is_some());
    capture(&mut h, dir, "view-3d-context");
    escape(&mut h);
    for (menu, expected) in [
        ("Scene", "Reset Scene"),
        ("Materials", "Add"),
        ("Camera", "Front"),
        ("Lights", "Reset Lights"),
        ("Environment", "Reset Environment"),
        ("Display", "Wireframe"),
        ("Renderer", "Edit settings"),
    ] {
        let name = format!("view-3d-{}", menu.to_lowercase());
        click(&mut h, Role::MenuItem, menu);
        assert!(h.query_all_by_label(expected).next().is_some(), "{menu}");
        capture(&mut h, dir, &name);
        match menu {
            "Scene" => {
                popup(&mut h, dir, "view-3d-more-meshes", Role::MenuItem, "More meshes", "Load mesh...");
                escape(&mut h);
            }
            "Display" => escape(&mut h),
            _ => {
                if menu == "Materials" {
                    click(&mut h, Role::MenuItem, "Default");
                    capture(&mut h, dir, "view-3d-default-material");
                }
                click(&mut h, Role::MenuItem, if menu == "Renderer" { "Edit settings" } else { "Edit properties" });
                capture(&mut h, dir, &format!("{name}-properties"));
                if menu == "Camera" {
                    popup(&mut h, dir, "view-3d-background-type", Role::ComboBox, "Background Type", "Uniform Color");
                }
                if menu == "Lights" {
                    h.query_all_by_role_and_label(Role::ColorWell, "Color").next().unwrap().click();
                    h.run_steps(5);
                    assert!(h.query_by_role_and_label(Role::Dialog, "Color Editor").is_some());
                    capture(&mut h, dir, "view-3d-light-color");
                    escape(&mut h);
                }
            }
        }
    }
    popup(&mut h, dir, "view-3d-channels", Role::Button, "Channels shown", "Red");
    popup(&mut h, dir, "view-3d-diagnostics", Role::Button, "Diagnostic mode", "Uvs");
    popup(&mut h, dir, "view-3d-color-space", Role::ComboBox, "Color space", "sRGB (default)");
    popup(&mut h, dir, "view-3d-displacement", Role::Button, "Displacement", "Tessellation factor");
    h.get_by_label("Scene browser").click();
    h.run_steps(5);
    assert!(h.query_by_role_and_label(Role::TreeItem, "Root").is_some());
    capture(&mut h, dir, "view-3d-scene-browser");
}

fn inspect(review: fn(&Path)) {
    let Some(directory) = std::env::var_os("MC_SNAPSHOT_DIR") else { return };
    if std::env::var("MC_DIALOG_REVIEW").as_deref() != Ok("1") {
        return;
    }
    let dir = Path::new(&directory);
    std::fs::create_dir_all(dir).unwrap();
    review(dir);
}

#[test]
fn inspect_floating_panels() {
    inspect(floating_panels);
}

#[test]
fn inspect_properties_popups() {
    inspect(properties);
}

#[test]
fn inspect_graph_popups() {
    inspect(graph);
}

#[test]
fn inspect_image_popups() {
    inspect(image);
}

#[test]
fn inspect_scene_popups() {
    inspect(scene);
}

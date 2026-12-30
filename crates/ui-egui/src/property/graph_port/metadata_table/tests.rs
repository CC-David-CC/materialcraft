use crate::{MaterialCraftApp, UiState};
use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{By, NodeT as _, Queryable},
};
use serde_json::json;

fn panel(owner: &str, width: f32) -> Harness<'static, MaterialCraftApp> {
    panel_with_package(owner, width, materialcraft_engine::core::Package::new("Workshop"))
}

fn panel_with_package(owner: &str, width: f32, mut package: materialcraft_engine::core::Package) -> Harness<'static, MaterialCraftApp> {
    use materialcraft_engine::{Session, core::Graph};
    package.graphs.push(Graph::new("Surface"));
    let mut app = MaterialCraftApp::headless(Session::new(package), UiState::default());
    match owner {
        "package" => app.inspected_package = Some(app.session.document_id),
        "graph" => app.inspected_graph = Some(materialcraft_engine::GraphTarget::active(&app.session)),
        def => {
            let node = app.run("graph.node.add", json!({"def":def})).unwrap();
            app.run("graph.select", json!({"ids":[node["id"]]})).unwrap();
        }
    }
    let prefs = app.ui.prefs.clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(width, 1800.0))
        .with_context_setup(move |ctx| {
            MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            craft_ui::shell::embed::before_input(ctx, |_| craft_ui::runtime::frame::FrameInput::new(crate::appearance::root_env(&prefs)));
        })
        .build_ui_state(|ui, app: &mut MaterialCraftApp| crate::properties::show(app, ui), app);
    h.run();
    h
}

fn snapshot(h: &mut Harness<'_, MaterialCraftApp>, name: &str) {
    let Some(dir) = std::env::var_os("MC_SNAPSHOT_DIR") else {
        return;
    };
    let dir = std::path::Path::new(&dir);
    let tree = h
        .query_all(By::new())
        .map(|n| {
            let a = n.accesskit_node();
            format!("{:?} {:?} {:?} {:?}", a.role(), a.label(), n.value(), a.data().bounds())
        })
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(dir.join(format!("metadata-{name}.txt")), tree).unwrap();
    h.render().unwrap().save(dir.join(format!("metadata-{name}.png"))).unwrap();
}

#[test]
fn metadata_rows_fit_after_pointer_and_keyboard_add() {
    #[cfg(not(target_arch = "wasm32"))]
    let _guard = std::env::var_os("MC_SNAPSHOT_DIR").map(|_| crate::native_adapter_guard());
    for owner in ["output", "package", "graph", "input_color", "input_grayscale", "input_value"] {
        let mut h = panel(owner, if owner == "output" { 320.0 } else { 245.0 });
        h.get_by_role_and_label(Role::Button, "Add metadata").click();
        h.run();
        snapshot(&mut h, &format!("{owner}-first"));
        let key = h.get_by_role_and_label(Role::TextInput, "Metadata key").rect();
        let value = h.get_by_role_and_label(Role::TextInput, "Metadata value").rect();
        assert!(value.height() >= key.height(), "{owner} clipped first value: {value:?}");
        assert!(h.get_by_role_and_label(Role::TextInput, "Metadata key").is_focused(), "{owner}");
        h.get_by_role_and_label(Role::Button, "Add metadata").focus();
        h.run();
        h.key_press(egui::Key::Enter);
        h.run();
        snapshot(&mut h, &format!("{owner}-second"));
        let next = h.get_by_role_and_label(Role::TextInput, "Metadata key 2").rect();
        assert!(h.get_by_role_and_label(Role::TextInput, "Metadata key 2").is_focused(), "{owner}");
        // Adding the second row can scroll the inspector. Compare positions
        // in the same frame, retaining the original field height below.
        let first = h.get_by_role_and_label(Role::TextInput, "Metadata key").rect();
        assert!(next.top() >= first.bottom(), "{owner} overlap {first:?} and {next:?}");
        for name in ["Metadata key", "Metadata key 2", "Metadata value", "Metadata value 2"] {
            let field = h.get_by_role_and_label(Role::TextInput, name).rect();
            assert!(h.ctx.content_rect().contains_rect(field), "{owner} {name} outside viewport: {field:?}");
            assert!(field.height() >= key.height(), "{owner} clipped {name}: {field:?}");
        }
    }
}

#[test]
fn metadata_remains_editable_after_adding_to_a_folded_package() {
    let mut h = panel("package", 255.0);
    h.get_by_role_and_label(Role::Button, "METADATA").click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Add metadata").click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Metadata value").click();
    h.run();
    h.event(egui::Event::Text("Warm highlights".into()));
    h.run();
    h.get_by_role_and_label(Role::Button, "Add metadata").click();
    h.run();
    let rows = &h.state().session.pkg.metadata;
    assert_eq!(rows[0].value, "Warm highlights");
    assert_ne!(rows[0].key, rows[1].key);
    assert!(rows[1].value.is_empty());
    h.get_by_role_and_label(Role::Button, "Remove metadata").click();
    h.run();
    assert!(h.state().session.pkg.metadata[0].value.is_empty());
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run();
    assert_eq!(h.get_by_role_and_label(Role::TextInput, "Metadata value").value().as_deref(), Some("Warm highlights"));
    assert_eq!(h.get_by_role_and_label(Role::TextInput, "Metadata value 2").value().as_deref(), Some(""));
}

#[test]
fn metadata_resource_choices_stay_on_the_selected_row_and_keep_the_dependency() {
    #[cfg(not(target_arch = "wasm32"))]
    let _guard = std::env::var_os("MC_SNAPSHOT_DIR").map(|_| crate::native_adapter_guard());
    use materialcraft_engine::core::{Package, Resource};
    // The session captures its linked packages on open and rebuilds visible
    // dependencies from them when an edit updates graph references.
    let mut pkg = Package::new("Workshop");
    let resource = Resource::new("Orange", "orange.png", Default::default());
    let path = resource.sbs_path();
    pkg.resources.push(resource.clone());
    let mut other = Package::new("Other");
    other.resources.push(resource);
    pkg.dependencies.insert("palette.sbs".into(), other.into());
    let mut h = panel_with_package("output", 320.0, pkg);
    let node = h.state().session.selection[0];
    for _ in 0..2 {
        h.get_by_role_and_label(Role::Button, "Add metadata").click();
        h.run();
    }
    h.get_by_role_and_label(Role::ComboBox, "Metadata type 2").click();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, "Resource URL").click();
    h.run();
    assert!(h.query_by_role_and_label(Role::TextInput, "Metadata value").is_some());
    for (label, source) in [("Orange", ""), ("Other / Orange", "palette.sbs")] {
        h.get_by_role_and_label(Role::ComboBox, "Metadata resource 2").click();
        h.run();
        snapshot(&mut h, "resource-list");
        h.get_by_role_and_label(Role::ListBoxOption, label).click();
        h.run();
        let entries = &h.state().session.graph().unwrap().node(node).unwrap().port_metadata.as_ref().unwrap().entries;
        assert!(entries[0].value.is_empty());
        assert_eq!((&entries[1].value, entries[1].package.as_str()), (&path, source));
        assert!(h.query_by_role_and_label(Role::ListBox, "Metadata resource 2").is_none());
    }
}

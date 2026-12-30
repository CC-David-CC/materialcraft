//! User-created templates, package selection and editable graph attributes.
use materialcraft_engine::{
    Session,
    core::{Graph, Package, Value},
    execute,
    formats::{material, project},
    new_session,
};
use serde_json::json;

fn reopened(package: &Package) -> Session {
    let bytes = project::ProjectFiles::build(package, project::SBS_ENTRY, true).unwrap().zip().unwrap();
    Session::new(project::read(&bytes, "project.mcraft").unwrap().pkg)
}

#[test]
fn a_blank_package_can_accept_a_graph_without_changing_an_identically_named_package() {
    let mut s = new_session();
    let mut ids = Vec::new();
    for _ in 0..2 {
        execute(&mut s, "file.newPackage", &json!({"name":"Same","empty":true})).unwrap();
        assert!(s.has_package() && s.graph().is_err());
        ids.push(s.document_id);
    }
    let (other, document) = (ids[0], ids[1]);
    execute(&mut s, "file.new", &json!({"document":other,"template":"empty"})).unwrap();
    assert!(s.graph().unwrap().nodes.is_empty());
    assert_eq!(s.document_id, other);
    assert!(s.package(document).unwrap().graphs.is_empty());
    assert!(execute(&mut s, "file.new", &json!({"document":document,"template":"package"})).is_err());
    assert_eq!(s.document_id, other);
}

fn image_graph(name: &str) -> Graph {
    let mut graph = Graph::new(name);
    graph.size = [5; 2];
    let value = graph.add_node("uniform", [0.0; 2]);
    let output = graph.add_node("output", [200.0, 0.0]);
    graph.node_mut(output).unwrap().params.insert("identifier".into(), Value::Text("color".into()));
    graph.connect(value, "output", output, "input").unwrap();
    graph
}

#[test]
fn changing_preview_model_preserves_type_topology_and_manual_shader() {
    let mut s = new_session();
    let initial = s.graph().unwrap().clone();
    let default = s.view3d.shader;
    let info = execute(&mut s, "graph.properties", &json!({})).unwrap();
    let choices = info["materialModels"].as_array().unwrap();
    assert!(choices.iter().any(|model| model["id"] == "lambert" && !model["channels"].as_array().unwrap().is_empty()));

    execute(&mut s, "graph.attributes", &json!({"materialModel":"lambert"})).unwrap();
    assert_eq!(s.rendered_view3d().shader.id(), "lambert");
    assert_eq!(s.graph().unwrap().attributes.graph_type, initial.attributes.graph_type);
    assert_eq!(s.graph().unwrap().nodes, initial.nodes);
    execute(&mut s, "edit.undo", &json!({})).unwrap();
    assert_eq!(s.rendered_view3d().shader, default);
    execute(&mut s, "edit.redo", &json!({})).unwrap();
    execute(&mut s, "view.3d", &json!({"shader":"blinn"})).unwrap();
    execute(&mut s, "graph.attributes", &json!({"type":"filter","materialModel":"unlit"})).unwrap();
    assert_eq!(s.rendered_view3d().shader.id(), "blinn");
    execute(&mut s, "view.3d", &json!({"followGraphModel":true})).unwrap();
    assert_eq!(s.rendered_view3d().shader.id(), "unlit");
    assert!(execute(&mut s, "graph.attributes", &json!({"materialModel":"future"})).is_err());
    s.graph_mut().unwrap().material_model = "future".into();
    let mut restored = reopened(&s.pkg);
    let info = execute(&mut restored, "graph.properties", &json!({})).unwrap();
    assert_eq!(info["materialModel"], "future");
    assert!(!info["identityWarnings"].as_array().unwrap().is_empty());
    assert_eq!(restored.rendered_view3d().shader, restored.view3d.shader);
}

// Original drawing for the resource reference tests. No external files.
fn badge() -> materialcraft_engine::core::Resource {
    use materialcraft_engine::core::{Resource, ResourceBytes};
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><path d="M4 0 L8 8 L0 8 Z"/></svg>"#;
    Resource::new("badge", "triangle.svg", ResourceBytes::new(svg.to_vec()))
}

#[test]
fn graph_icons_follow_renames_and_survive_portable_publication() {
    let mut s = new_session();
    *s.graph_mut().unwrap() = image_graph("Surface");
    s.pkg.resources.push(badge());
    s.pkg.resources.push(materialcraft_engine::core::Resource::new("broken", "empty.png", Default::default()));
    for name in ["missing", "broken"] {
        assert!(execute(&mut s, "graph.attributes", &json!({"icon":name, "label":"Bad"})).is_err());
        assert!(s.graph().unwrap().attributes.label.is_empty());
    }
    execute(&mut s, "graph.attributes", &json!({"icon":"badge", "materialModel":"lambert", "hideInLibrary":true})).unwrap();
    execute(&mut s, "resource.attributes", &json!({"resource":"badge","identifier":"newBadge","hideInLibrary":false})).unwrap();
    assert_eq!(s.graph().unwrap().icon, "newBadge");

    let bytes = material::write_material(&s.pkg, 0).unwrap();
    let (published, at) = material::read_material(&bytes).unwrap();
    let graph = &published.graphs[at];
    let icon = published.resource(&graph.icon).unwrap();

    assert_eq!(graph.material_model, "lambert");
    assert!(graph.attributes.hide_in_library);
    assert!(!icon.attributes.hide_in_library);
    assert_eq!(icon.bytes, badge().bytes);
    s.pkg.resources.clear();
    assert!(material::write_material(&s.pkg, 0).is_err());
}

#[test]
fn local_template_copies_all_work_and_its_dependencies_as_one_edit() {
    let mut s = new_session();
    s.pkg.resources.push(badge());
    s.pkg.graphs.push(image_graph("Helper"));
    let root = s.graph_mut().unwrap();
    root.size = [6, 5];
    let instance = root.add_node("graph_instance", [0.0; 2]);
    root.node_mut(instance).unwrap().params.insert("graph".into(), Value::Text("Helper".into()));
    root.add_node("blur", [100.0; 2]);
    execute(
        &mut s,
        "graph.attributes",
        &json!({
            "materialModel":"lambert","icon":"badge","category":"Library category",
            "template":{"enabled":true,"category":"Projects","description":"A\nB"}
        }),
    )
    .unwrap();
    let mut source = reopened(&s.pkg);
    let info = execute(&mut source, "graph.templates", &json!({})).unwrap();
    let choice = info.as_array().unwrap().iter().find(|choice| choice["source"].is_object()).unwrap();
    assert_eq!(choice["category"], "Projects");
    assert_eq!(choice["description"], "A\nB");
    let id = &choice["id"];
    let before = source.pkg.clone();
    execute(&mut source, "file.new", &json!({"template":id,"name":"Helper"})).unwrap();
    let copied = source.graph().unwrap();
    assert_eq!(copied.nodes.len(), before.graphs[0].nodes.len());
    assert_ne!(copied.name, "Helper");
    assert!(!copied.template.enabled);
    assert_eq!(copied.size, before.graphs[0].size);
    assert_eq!(copied.attributes.category, "Library category");
    assert_eq!(copied.material_model, "lambert");
    assert_ne!(copied.icon, before.graphs[0].icon);
    let reference = copied
        .instances()
        .next()
        .map(|instance| instance.graph.as_str())
        .or_else(|| {
            let n = copied.nodes.iter().find(|n| n.def == "graph_instance")?;
            if let Some(Value::Text(name)) = n.params.get("graph") { Some(name.as_str()) } else { None }
        })
        .unwrap();
    let (index, _) = source.pkg.graph_by_name(reference).unwrap();
    assert!(index >= before.graphs.len());
    assert_eq!(source.pkg.resource(&copied.icon).unwrap().bytes, badge().bytes);
    execute(&mut source, "edit.undo", &json!({})).unwrap();
    assert_eq!(source.pkg.graphs, before.graphs);
    assert_eq!(source.pkg.resources, before.resources);
    execute(&mut source, "edit.redo", &json!({})).unwrap();
    let origin = source.document_id;
    execute(&mut source, "file.new", &json!({"template":id,"newPackage":true})).unwrap();
    execute(&mut source, "package.close", &json!({"document":origin,"discard":true})).unwrap();
    assert!(execute(&mut source, "file.new", &json!({"template":id})).is_err());
    let copy = reopened(&source.pkg);
    assert_eq!(copy.pkg.graphs.len(), before.graphs.len());
    assert_eq!(copy.pkg.resources.len(), before.resources.len());
    assert!(copy.pkg.graphs.iter().all(|graph| !graph.template.enabled));
}

#[test]
fn function_templates_keep_the_body_without_material_controls() {
    let mut s = new_session();
    execute(&mut s, "file.new", &json!({"kind":"function","newPackage":true})).unwrap();
    assert!(execute(&mut s, "graph.attributes", &json!({"materialModel":"unlit"})).is_err());
    s.graph_mut().unwrap().function = Some(materialcraft_engine::core::FunctionGraph::constant(Value::Float(0.25)));
    execute(&mut s, "graph.attributes", &json!({"template":{"enabled":true}})).unwrap();
    let mut s = reopened(&s.pkg);
    let info = execute(&mut s, "graph.templates", &json!({})).unwrap();
    let entry = info.as_array().unwrap().iter().find(|entry| entry["kind"] == "function").unwrap();
    execute(&mut s, "file.new", &json!({"template":entry["id"]})).unwrap();
    assert_eq!(s.pkg.graphs[0].function, s.graph().unwrap().function);
    assert_ne!(s.pkg.graphs[0].name, s.graph().unwrap().name);
    assert!(!s.graph().unwrap().template.enabled);
}

#[test]
fn user_templates_resolve_by_catalog_id_and_keep_the_primary_input() {
    let id = "WorkshopFilter";
    let mut graph = Graph::new(id);
    let input = graph.add_node("input_color", [0.0; 2]);
    graph.primary_input = Some(input);
    graph.template.enabled = true;
    let mut package = Package::new("Workshop");
    package.graphs.push(graph);
    let mut s = reopened(&package);

    let entries = execute(&mut s, "graph.templates", &json!({})).unwrap();
    let entries = entries.as_array().unwrap();
    assert!(entries.iter().all(|entry| entry["id"] != id));

    let before = s.pkg.graphs.clone();
    assert!(execute(&mut s, "file.new", &json!({"template":id})).is_err());
    assert_eq!(s.pkg.graphs, before);

    let local = entries.iter().find(|e| e["source"].is_object()).unwrap();
    execute(&mut s, "file.new", &json!({"template":local["id"]})).unwrap();
    assert_ne!(s.graph().unwrap().name, id);
    assert_eq!(s.pkg.graphs[0].nodes, s.graph().unwrap().nodes);
    assert_eq!(s.pkg.graphs[0].primary_input, s.graph().unwrap().primary_input);
}

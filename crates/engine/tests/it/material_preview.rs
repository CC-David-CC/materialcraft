use materialcraft_engine::{
    MaterialPreview, MaterialSource, Session,
    core::{Graph, MaterialChannel, NodeId, OutputFormat, Package, Value},
    execute, new_session,
};
use serde_json::json;

fn add(session: &mut Session, definition: &str, params: serde_json::Value) -> NodeId {
    NodeId(execute(session, "graph.node.add", &json!({"def": definition, "params": params})).unwrap()["id"].as_u64().unwrap())
}

fn source(session: &mut Session, color: [f32; 4]) -> NodeId {
    session.graph_mut().unwrap().format = OutputFormat::F32;
    add(session, "uniform", json!({"color_mode": true, "color": color}))
}

fn output(session: &mut Session, source: NodeId, usage: u32) -> NodeId {
    let output = add(session, "output", json!({"usage": usage}));
    execute(session, "graph.connect", &json!({"from": source, "to": output})).unwrap();
    output
}

fn instance(session: &mut Session, graph: &str) -> NodeId {
    let node = session.graph_mut().unwrap().add_node("graph_instance", [0.0; 2]);
    session.graph_mut().unwrap().node_mut(node).unwrap().params.insert("graph".into(), Value::Text(graph.into()));
    node
}

fn color(session: &mut Session, channel: &str) -> [f32; 4] {
    session.cook();
    session.material_maps().into_iter().find(|(usage, _)| *usage == channel).unwrap().1.get(0, 0, false)
}

#[test]
fn assigning_a_generator_directly_enables_the_layered_shader() {
    use materialcraft_engine::geom::view::Shader;

    let mut session = new_session();
    session.graph_mut().unwrap().material_model = "metallicRoughness".into();
    let weight = source(&mut session, [0.5; 4]);
    session.material_preview = MaterialPreview::for_graph(&session.pkg, session.graph);
    let model = |s: &Session| s.material_preview.preview_model(&s.pkg, &s.material_preview.sources(&s.pkg));
    assert_eq!(model(&session), Some(Shader::MetallicRoughness));
    execute(&mut session, "view.3d.assign", &json!({"channel":"coatOpacity","node":weight})).unwrap();
    assert_eq!(model(&session), Some(Shader::OpenPbr));
}

#[test]
fn connected_emission_luminance_changes_only_the_rendered_material() {
    use materialcraft_engine::{core::ComponentUsage, geom::view::MaterialValue};

    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let white = source(&mut session, [1.0; 4]);
    output(&mut session, white, ComponentUsage::index("emissive"));
    let strength = add(&mut session, "input_value", json!({"identifier":"power","default":0.0}));
    let scalar = add(&mut session, "output", json!({"identifier":"strength"}));
    execute(&mut session, "graph.node.port_settings", &json!({"id":scalar, "usages":[{"name":"emissionLuminance"}]})).unwrap();
    let saved = session.view3d.clone();
    let map = color(&mut session, "emissive");
    assert!(!session.rendered_view3d().disabled.contains("emissionColor"));
    assert!(!session.rendered_view3d().material.contains_key("emissionLuminance"));

    execute(&mut session, "graph.connect", &json!({"from":strength,"to":scalar})).unwrap();
    assert_eq!(color(&mut session, "emissive"), map);
    assert_eq!(session.rendered_view3d().material["emissionLuminance"], MaterialValue::Number(0.0));
    let dark = session.material_key();

    execute(&mut session, "graph.node.param", &json!({"id":strength,"param":"default","value":0.75})).unwrap();
    assert_eq!(color(&mut session, "emissive"), map);
    assert_ne!(session.material_key(), dark);
    let lit = session.rendered_view3d();
    assert!(!lit.disabled.contains("emissionColor"));
    assert_eq!(lit.material["emissionLuminance"], MaterialValue::Number(0.75));
    assert_eq!(session.view3d, saved);

    execute(&mut session, "view.3d", &json!({"material":{"emissionLuminance":0.0}})).unwrap();
    session.view3d = session.view3d.clone().sanitized();
    assert_eq!(session.rendered_view3d().material["emissionLuminance"], MaterialValue::Number(0.0));
    execute(&mut session, "view.3d", &json!({"material":{"emissionLuminance":null}})).unwrap();
    assert_eq!(session.rendered_view3d().material["emissionLuminance"], MaterialValue::Number(0.75));
}

fn scalar_output(session: &mut Session, role: &str, value: Value) {
    let input = add(session, "input_value", json!({"identifier":format!("in_{role}"),"default":value}));
    let scalar = output(session, input, 0);
    execute(session, "graph.node.port_settings", &json!({"id":scalar,"usages":[{"name":role}]})).unwrap();
}

#[test]
fn graph_values_follow_the_material_shader_and_respect_assignments_and_overrides() {
    use materialcraft_engine::geom::view::{MaterialValue, SceneMaterial, Shader};

    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    session.view3d.follow_graph_model = false;
    session.view3d.shader = Shader::OpenPbr;
    let map = source(&mut session, [0.5; 4]);
    output(&mut session, map, 0);
    for (role, value) in [
        ("specularIOR", 1.75),
        ("IOR", 2.5),
        ("transmissionDepth", 2.0),
        ("subsurfaceRadius", 3.0),
        ("subsurfaceScatterAnisotropy", -0.25),
        ("coatIOR", 1.25),
        ("coatDarkening", 0.25),
        ("thinFilmIOR", 2.25),
        ("transmissionDispersionScale", 0.5),
        ("transmissionDispersionAbbeNumber", 32.0),
        ("transmissionScatterAnisotropy", -0.5),
        ("scatteringRedShift", 1.25),
        ("customMask", 0.25),
    ] {
        scalar_output(&mut session, role, Value::Float(value));
    }
    scalar_output(&mut session, "thinWalled", Value::Bool(true));
    session.view3d.materials.push(SceneMaterial { shader: Shader::MetallicRoughnessCoated, ..Default::default() });
    session.cook();
    let graph = session.rendered_view3d();
    for (id, expected) in [
        ("specularIor", 1.75),
        ("transmissionDepth", 2.0),
        ("subsurfaceRadius", 3.0),
        ("subsurfaceAnisotropy", -0.25),
        ("coatIor", 1.25),
        ("coatDarkening", 0.25),
        ("thinFilmIor", 2.25),
        ("transmissionDispersionScale", 0.5),
        ("transmissionDispersionAbbeNumber", 32.0),
        ("transmissionScatterAnisotropy", -0.5),
    ] {
        assert_eq!(graph.material[id], MaterialValue::Number(expected), "{id}");
    }
    assert_eq!(graph.material["geometryThinWalled"], MaterialValue::Toggle(true));
    let inspection = execute(&mut session, "session.inspect", &json!({})).unwrap();
    let graph_values = &inspection["material3d"]["graphValues"];
    assert_eq!(graph_values["specularIor"], 1.75);
    assert_eq!(graph_values["scatteringRedShift"], 1.25);
    assert!(graph_values.get("customMask").is_none());
    assert!(graph.number("scatteringRedShift") < 1.25);
    assert!(!graph.material.contains_key("customMask"));
    assert_eq!(graph.materials[0].material["coatIor"], graph.material["coatIor"]);
    assert!(!graph.materials[0].material.contains_key("thinFilmIor"));
    assert!(session.view3d.material.is_empty());
    assert!(session.view3d.materials[0].material.is_empty());

    execute(&mut session, "view.3d.assign", &json!({"node":map,"channel":"IOR"})).unwrap();
    assert!(!session.rendered_view3d().material.contains_key("specularIor"));
    execute(&mut session, "view.3d.unassign", &json!({"channel":"IOR"})).unwrap();
    assert_eq!(session.rendered_view3d().material["specularIor"], graph.material["specularIor"]);
    execute(&mut session, "view.3d", &json!({"material":{"geometryThinWalled":false,"coatIor":1.3},"channels":{"thinFilmIor":false}})).unwrap();
    let manual = session.rendered_view3d();
    assert_eq!(manual.material["geometryThinWalled"], MaterialValue::Toggle(false));
    assert_eq!(manual.material["coatIor"], MaterialValue::Number(1.3));
    assert!(!manual.material.contains_key("thinFilmIor"));
    assert_eq!(manual.materials[0].material["coatIor"], graph.material["coatIor"]);
}

#[test]
fn ordered_usage_masks_split_packed_channels_without_mutating_preview_pixels() {
    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let packed = [0.125, 0.25, 0.5, 0.75];
    let input = source(&mut session, packed);
    let id = output(&mut session, input, 0);
    let row = |name: &str, mask: &str| materialcraft_engine::core::UsageBinding { name: name.into(), components: Some(mask.into()), color_space: None };
    session.graph_mut().unwrap().node_mut(id).unwrap().set_usage_bindings(vec![
        row("baseColor", "RGB"),
        row("metallic", "invalid"),
        row("metallic", "G"),
        row("metallic", "R"),
        row("roughness", "B"),
        row("height", "A"),
    ]);
    assert_eq!(color(&mut session, "baseColor"), [packed[0], packed[1], packed[2], 1.0]);
    for (channel, component) in [("metallic", 1), ("roughness", 2), ("height", 3)] {
        let (_, map) = session.material_outputs().into_iter().find(|(id, _)| *id == channel).unwrap();
        assert_eq!(map.as_image().unwrap().get(0, 0, false)[0], packed[component]);
    }
    assert_eq!(session.cooked.image(id, 0).unwrap().get(0, 0, false), packed);
    let key = session.material_channel_key(MaterialChannel::Height);
    session.graph_mut().unwrap().node_mut(id).unwrap().set_usage_bindings(vec![row("height", "R")]);
    assert_eq!(color(&mut session, "height")[0], packed[0]);
    assert_ne!(key, session.material_channel_key(MaterialChannel::Height));
    let inspection = execute(&mut session, "session.inspect", &json!({})).unwrap();
    assert_eq!(inspection["material3d"]["channels"][0]["usage"]["components"], "R");
}

#[test]
fn manual_packed_outputs_wait_for_the_worker_and_report_budget_failures() {
    use materialcraft_engine::core::{MaterialChannel, UsageBinding};

    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let first = source(&mut session, [0.125; 4]);
    output(&mut session, first, 0);
    let second = source(&mut session, [0.25, 0.5, 0.75, 1.0]);
    let packed = output(&mut session, second, 0);
    session.graph_mut().unwrap().node_mut(packed).unwrap().set_usage_bindings(vec![UsageBinding {
        name: "baseColor".into(),
        components: Some("RGB".into()),
        color_space: None,
    }]);
    session.cook();
    execute(&mut session, "view.3d.assign", &json!({"node":packed,"channel":"baseColor"})).unwrap();
    let source = session.material_preview.channels[&MaterialChannel::BaseColor].clone();
    assert!(session.channel_output(MaterialChannel::BaseColor, &source).is_none());
    let keys = |session: &Session| (session.material_key(), session.material_channel_key(MaterialChannel::BaseColor));
    let pending = keys(&session);

    assert_eq!(color(&mut session, "baseColor"), [0.25, 0.5, 0.75, 1.0]);
    let available = keys(&session);
    let raw = session.material_source_key(&source);
    assert_ne!(pending.0, available.0);
    assert_ne!(pending.1, available.1);
    let bytes = session.cooked.material_bytes();
    assert!(bytes > 0 && session.cache.lock().unwrap().bytes() >= bytes);
    session.cache.lock().unwrap().set_limit(bytes - 1);
    session.cook();
    assert!(session.channel_output(MaterialChannel::BaseColor, &source).is_none());
    assert!(session.channel_error(MaterialChannel::BaseColor, &source).unwrap().contains("budget"));
    assert!(session.log.iter().any(|line| line.contains("budget")));
    assert!(session.cooked.image(packed, 0).is_some(), "the source remains available outside the material preview");
    assert!(session.cache.lock().unwrap().bytes() < bytes);
    let failed = keys(&session);
    assert_ne!(available.0, failed.0);
    assert_ne!(available.1, failed.1);
    assert_eq!(session.material_source_key(&source), raw);
    session.cook();
    assert_eq!(keys(&session), failed);
    session.cache.lock().unwrap().set_limit(bytes);
    session.cook();
    assert_eq!(keys(&session), available);
}

#[test]
fn removing_one_explicit_override_reveals_the_automatic_output_only_for_that_channel() {
    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let automatic = [0.25, 0.5, 0.75, 1.0];
    let a = source(&mut session, automatic);
    output(&mut session, a, 0);
    let explicit = [0.75, 0.25, 0.5, 1.0];
    let b = source(&mut session, explicit);
    for channel in ["baseColor", "roughness"] {
        execute(&mut session, "view.3d.assign", &json!({"node":b,"channel":channel})).unwrap();
    }
    assert_eq!(color(&mut session, "baseColor"), explicit);
    execute(&mut session, "view.3d.unassign", &json!({"channel":"baseColor"})).unwrap();
    assert_eq!(color(&mut session, "baseColor"), automatic);
    assert_eq!(color(&mut session, "roughness"), explicit);
    assert!(execute(&mut session, "view.3d.unassign", &json!({"channel":"baseColor"})).is_err());
}

#[test]
fn explicit_assignment_shows_unclassified_output_and_tracks_edits() {
    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let red = source(&mut session, [0.8, 0.1, 0.1, 1.0]);
    let output = output(&mut session, red, 9);
    session.cook();
    assert!(session.material_maps().is_empty());
    let history = session.history();
    let package = session.pkg.clone();
    execute(&mut session, "view.3d.assign", &json!({"node": output, "channel": "baseColor"})).unwrap();
    assert_eq!(session.history(), history);
    assert_eq!(session.pkg, package);
    assert_eq!(color(&mut session, "baseColor"), [0.8, 0.1, 0.1, 1.0]);
    let key = session.material_key();
    execute(&mut session, "graph.node.param", &json!({"id": red, "param": "color", "value": [0.1, 0.8, 0.2, 1.0]})).unwrap();
    assert_eq!(color(&mut session, "baseColor"), [0.1, 0.8, 0.2, 1.0]);
    assert_ne!(session.material_key(), key);
    let inspection = execute(&mut session, "session.inspect", &json!({})).unwrap();
    assert_eq!(inspection["material3d"]["channels"][0]["size"], json!([16, 16]));
}

#[test]
fn automatic_outputs_follow_usage_and_do_not_follow_selection() {
    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let red = source(&mut session, [0.8, 0.1, 0.1, 1.0]);
    let blue = source(&mut session, [0.1, 0.1, 0.8, 1.0]);
    let output = output(&mut session, red, 0);
    assert_eq!(color(&mut session, "baseColor"), [0.8, 0.1, 0.1, 1.0]);
    execute(&mut session, "graph.select", &json!({"ids": [blue]})).unwrap();
    execute(&mut session, "view.2d", &json!({"node": blue})).unwrap();
    assert_eq!(color(&mut session, "baseColor"), [0.8, 0.1, 0.1, 1.0]);
    execute(&mut session, "graph.node.param", &json!({"id": output, "param": "usage", "value": 4})).unwrap();
    assert_eq!(color(&mut session, "height"), [0.8, 0.1, 0.1, 1.0]);
    assert!(session.material_maps().iter().all(|(channel, _)| *channel != "baseColor"));
}

#[test]
fn graph_application_and_material_reset_preserve_camera_and_scene() {
    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let red = source(&mut session, [0.8, 0.1, 0.1, 1.0]);
    output(&mut session, red, 0);
    let blue = source(&mut session, [0.1, 0.1, 0.8, 1.0]);
    execute(&mut session, "view.3d.assign", &json!({"node": blue, "channel": "baseColor"})).unwrap();
    execute(&mut session, "view.3d.assign", &json!({"node": blue, "channel": "roughness"})).unwrap();
    execute(&mut session, "view.3d", &json!({"scene": "sphere", "yaw": 70, "distance": 4, "environment": "sunset"})).unwrap();
    let view = session.view3d.clone();
    execute(&mut session, "view.3d.outputs", &json!({})).unwrap();
    assert_eq!(color(&mut session, "baseColor"), [0.8, 0.1, 0.1, 1.0]);
    assert!(session.material_maps().iter().any(|(channel, _)| *channel == "roughness"));
    execute(&mut session, "view.3d.outputs", &json!({"reset": true})).unwrap();
    session.cook();
    assert_eq!(session.material_maps().len(), 1);
    assert_eq!(session.view3d, view);
    execute(&mut session, "view.3d.clear", &json!({})).unwrap();
    assert!(session.material_maps().is_empty());
    assert_eq!(session.view3d, view);
}

#[test]
fn assignments_survive_function_editing_and_undo_without_retargeting_node_ids() {
    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let red = source(&mut session, [0.8, 0.1, 0.1, 1.0]);
    execute(&mut session, "view.3d.assign", &json!({"node": red, "channel": "baseColor"})).unwrap();
    session.cook();
    execute(&mut session, "file.new", &json!({"kind": "function", "name": "Function"})).unwrap();
    assert_eq!(session.material_maps()[0].1.get(0, 0, false), [0.8, 0.1, 0.1, 1.0], "keep the previous material while the worker cooks");
    assert_eq!(color(&mut session, "baseColor"), [0.8, 0.1, 0.1, 1.0]);
    execute(&mut session, "edit.undo", &json!({})).unwrap();
    assert_eq!(color(&mut session, "baseColor"), [0.8, 0.1, 0.1, 1.0]);
    execute(&mut session, "file.new", &json!({"template": "empty", "name": "Blue"})).unwrap();
    let blue = source(&mut session, [0.1, 0.1, 0.8, 1.0]);
    assert_eq!(red, blue);
    execute(&mut session, "view.3d.assign", &json!({"graph": 0, "node": red, "channel": "baseColor"})).unwrap();
    execute(&mut session, "graph.node.param", &json!({"id": blue, "param": "color", "value": [0.2, 0.2, 0.9, 1.0]})).unwrap();
    assert_eq!(color(&mut session, "baseColor"), [0.8, 0.1, 0.1, 1.0]);
    execute(&mut session, "graph.rename", &json!({"graph": 0, "name": "Renamed"})).unwrap();
    assert_eq!(color(&mut session, "baseColor"), [0.8, 0.1, 0.1, 1.0]);
    execute(&mut session, "graph.delete", &json!({"graph": 0})).unwrap();
    session.cook();
    assert!(session.material_maps().is_empty());
    execute(&mut session, "edit.undo", &json!({})).unwrap();
    assert_eq!(color(&mut session, "baseColor"), [0.8, 0.1, 0.1, 1.0]);
    execute(&mut session, "file.newPackage", &json!({})).unwrap();
    assert!(session.material_preview.channels.is_empty());
}

#[test]
fn opening_material_graph_automatically_applies_its_outputs() {
    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let red = source(&mut session, [0.8, 0.1, 0.1, 1.0]);
    output(&mut session, red, 0);
    execute(&mut session, "file.new", &json!({"template": "empty", "name": "Blue"})).unwrap();
    let blue = source(&mut session, [0.1, 0.1, 0.8, 1.0]);
    output(&mut session, blue, 0);
    assert_eq!(color(&mut session, "baseColor"), [0.1, 0.1, 0.8, 1.0]);
    execute(&mut session, "graph.open", &json!({"graph": 0})).unwrap();
    assert!(session.material_maps().is_empty(), "stale results must not cross graph IDs");
    assert_eq!(color(&mut session, "baseColor"), [0.8, 0.1, 0.1, 1.0]);
}

#[test]
fn switching_graphs_never_shows_another_graphs_pixels_while_waiting_for_a_cook() {
    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let red = source(&mut session, [1.0, 0.0, 0.0, 1.0]);
    let port = output(&mut session, red, 0);
    execute(&mut session, "file.new", &json!({"template": "empty", "name": "Blue"})).unwrap();
    let blue = source(&mut session, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(output(&mut session, blue, 0), port);
    session.cook();
    assert_eq!(session.view2d_image().unwrap().1.get(0, 0, false), [0.0, 0.0, 1.0, 1.0]);

    execute(&mut session, "graph.open", &json!({"graph": 0})).unwrap();
    assert!(session.view2d_image().is_none(), "the new graph has not produced a preview");
    let report = materialcraft_engine::inspect::session(&session, None);
    assert!(report["graph"]["nodes"].as_array().unwrap().iter().all(|node| node["cooked"].is_null()));
    session.cook();
    assert_eq!(session.view2d_image().unwrap().1.get(0, 0, false), [1.0, 0.0, 0.0, 1.0]);

    session.view_outputs_on_open = false;
    execute(&mut session, "view.3d.assign", &json!({"graph": 1, "node": blue, "channel": "emissive"})).unwrap();
    session.cook();
    execute(&mut session, "graph.open", &json!({"graph": 1})).unwrap();
    assert_eq!(session.view2d_image().unwrap().1.get(0, 0, false), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(session.material_maps().into_iter().find(|(name, _)| *name == "baseColor").unwrap().1.get(0, 0, false), [1.0, 0.0, 0.0, 1.0]);
}

#[test]
fn invalid_assignments_are_atomic_including_scalar_instance_outputs() {
    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let image = source(&mut session, [0.8, 0.1, 0.1, 1.0]);
    execute(&mut session, "view.3d.assign", &json!({"node": image, "channel": "baseColor"})).unwrap();
    let value = add(&mut session, "input_value", json!({}));
    let value_output = output(&mut session, value, 0);
    let mut graph = Graph::new("Values");
    let input = graph.add_node("input_value", [0.0; 2]);
    let out = graph.add_node("output", [100.0, 0.0]);
    graph.node_mut(out).unwrap().params.insert("identifier".into(), Value::Text("value".into()));
    graph.connect(input, "output", out, "input").unwrap();
    session.pkg.graphs.push(graph);
    let instance = instance(&mut session, "Values");
    let before = session.material_preview.clone();
    let history = session.history();
    let package = session.pkg.clone();
    for parameters in [
        json!({"node": image, "channel": "unknown", "reset": true}),
        json!({"node": image, "channel": "baseColor", "port": 999, "reset": true}),
        json!({"node": image, "channel": "baseColor", "graph": 999, "reset": true}),
        json!({"node": value, "channel": "baseColor", "reset": true}),
        json!({"node": value_output, "channel": "baseColor", "reset": true}),
        json!({"node": instance, "port": "value", "channel": "baseColor", "reset": true}),
    ] {
        assert!(execute(&mut session, "view.3d.assign", &parameters).is_err(), "{parameters}");
        assert_eq!(session.material_preview, before);
        assert_eq!(session.history(), history);
        assert_eq!(session.pkg, package);
    }
    assert!(execute(&mut session, "view.3d.outputs", &json!({"graph": "Values", "reset": true})).is_err());
    assert_eq!(session.material_preview, before);
}

#[test]
fn multiple_graph_channels_and_multi_output_instances_use_the_correct_ports() {
    let mut package = Package::new("Test");
    let mut graph = Graph::new("Colors");
    graph.size = [4, 4];
    graph.format = OutputFormat::F32;
    for (name, color) in [("red", [0.8, 0.1, 0.1, 1.0]), ("blue", [0.1, 0.1, 0.8, 1.0])] {
        let image = graph.add_node("uniform", [0.0; 2]);
        graph.node_mut(image).unwrap().params.insert("color".into(), Value::Color(color));
        let output = graph.add_node("output", [100.0, 0.0]);
        graph.node_mut(output).unwrap().params.insert("identifier".into(), Value::Text(name.into()));
        graph.connect(image, "output", output, "input").unwrap();
    }
    package.graphs.push(graph);
    let mut instance_graph = Graph::new("Instances");
    instance_graph.format = OutputFormat::F32;
    package.graphs.push(instance_graph);
    let mut session = Session::new(package);
    execute(&mut session, "graph.open", &json!({"graph": 1})).unwrap();
    let instance = instance(&mut session, "Colors");
    execute(&mut session, "view.3d.assign", &json!({"node": instance, "port": "blue", "channel": "baseColor"})).unwrap();

    assert_eq!(color(&mut session, "baseColor"), [0.1, 0.1, 0.8, 1.0]);

    // The open parent is untouched. Reordering the child interface changes the named output's port index.
    let parent = session.pkg.graphs[1].weak_snapshot();
    session.pkg.graphs[0].nodes.swap(1, 3);
    assert!(std::ptr::eq(parent.as_ptr(), &*session.pkg.graphs[1]));
    assert_eq!(color(&mut session, "baseColor"), [0.1, 0.1, 0.8, 1.0]);
    session.pkg.graphs[0].nodes.swap(1, 3);

    let key = session.material_key();
    execute(&mut session, "view.3d.assign", &json!({"node": instance, "port": 0, "channel": "baseColor"})).unwrap();

    assert_eq!(color(&mut session, "baseColor"), [0.8, 0.1, 0.1, 1.0]);
    assert_ne!(session.material_key(), key);

    execute(&mut session, "view.3d.assign", &json!({"graph": "Colors", "node": 1, "channel": "emissive"})).unwrap();

    assert_eq!(color(&mut session, "emissive"), [0.8, 0.1, 0.1, 1.0]);
    assert_eq!(session.graph, 1);
}

#[test]
fn removing_an_earlier_graph_adjusts_sources_and_undo_restores_them() {
    let mut session = new_session();
    execute(&mut session, "file.new", &json!({"template": "empty"})).unwrap();
    let red = source(&mut session, [0.8, 0.1, 0.1, 1.0]);
    execute(&mut session, "view.3d.assign", &json!({"node": red, "channel": "baseColor"})).unwrap();
    execute(&mut session, "graph.delete", &json!({"graph": 0})).unwrap();
    assert_eq!(session.material_preview.channels[&MaterialChannel::BaseColor].graph, 0);
    assert_eq!(color(&mut session, "baseColor"), [0.8, 0.1, 0.1, 1.0]);
    execute(&mut session, "edit.undo", &json!({})).unwrap();
    assert_eq!(session.material_preview.channels[&MaterialChannel::BaseColor].graph, 1);
    assert_eq!(color(&mut session, "baseColor"), [0.8, 0.1, 0.1, 1.0]);
    let before = session.material_key();
    execute(&mut session, "graph.select", &json!({"ids": [red]})).unwrap();
    execute(&mut session, "edit.delete", &json!({})).unwrap();
    session.cook();
    assert!(session.material_maps().is_empty());
    assert_ne!(session.material_key(), before);
    execute(&mut session, "edit.undo", &json!({})).unwrap();
    assert_eq!(color(&mut session, "baseColor"), [0.8, 0.1, 0.1, 1.0]);
}

#[test]
fn source_cycles_are_rejected_without_recursion() {
    let mut package = Package::new("Cycle");
    let mut graph = Graph::new("Cycle");
    let instance = graph.add_node("graph_instance", [0.0; 2]);
    graph.node_mut(instance).unwrap().params.insert("graph".into(), Value::Text("Cycle".into()));
    let output = graph.add_node("output", [100.0, 0.0]);
    graph.node_mut(output).unwrap().params.insert("identifier".into(), Value::Text("loop".into()));
    graph.connect(instance, "loop", output, "input").unwrap();
    package.graphs.push(graph);
    let source = MaterialSource { graph: 0, node: instance, port: "loop".into() };
    assert!(!source.is_image(&package));
    assert!(MaterialPreview::for_graph(&package, 0).sources(&package).is_empty());
}

#[test]
fn diffuse_usage_previews_as_base_color_and_unknown_usages_stay_unassigned() {
    use materialcraft_engine::core::ComponentUsage;

    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let red = source(&mut session, [0.8, 0.1, 0.1, 1.0]);
    let output = output(&mut session, red, ComponentUsage::index("diffuse"));
    assert_eq!(color(&mut session, "baseColor"), [0.8, 0.1, 0.1, 1.0]);
    session.graph_mut().unwrap().node_mut(output).unwrap().params.insert("usage".into(), Value::Enum(ComponentUsage::index("coatRoughness")));
    assert_eq!(color(&mut session, "coatRoughness"), [0.8, 0.1, 0.1, 1.0]);
    assert_eq!(session.material_maps().len(), 1, "coat roughness must not alias the base roughness");
    for usage in [ComponentUsage::ANY_INDEX, u32::MAX, ComponentUsage::index("mask"), ComponentUsage::index("user1")] {
        session.graph_mut().unwrap().node_mut(output).unwrap().params.insert("usage".into(), Value::Enum(usage));
        assert!(session.material_maps().is_empty(), "usage {usage} must not become a different channel");
    }
}

#[test]
fn equivalent_surface_roles_use_the_first_supported_plane_and_keep_the_authored_names() {
    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let input = source(&mut session, [0.125, 0.25, 0.5, 0.75]);
    let packed = output(&mut session, input, 0);
    let roles = json!([
        {"name":"specularWeight","components":"B"},
        {"name":"specularLevel","components":"G"},
        {"name":"subsurfaceWeight","components":"A"},
        {"name":"scattering","components":"G"},
        {"name":"coatRoughnessAnisotropy","components":"R"},
        {"name":"tangent","components":"RGB"},
        {"name":"custom_mask","components":"A"}
    ]);
    execute(&mut session, "graph.node.output_settings", &json!({"id":packed,"usages":roles})).unwrap();
    assert_eq!(color(&mut session, "specularWeight")[0], 0.5);
    assert_eq!(color(&mut session, "specularLevel")[0], 0.25);
    assert_eq!(color(&mut session, "scattering")[0], 0.75);
    assert_eq!(color(&mut session, "coatAnisotropy")[0], 0.125);
    assert_eq!(color(&mut session, "tangent"), [0.125, 0.25, 0.5, 1.0]);
    assert_eq!(session.material_maps().len(), 5);
    let rows = session.graph().unwrap().node(packed).unwrap().usage_bindings();
    assert_eq!(rows.len(), roles.as_array().unwrap().len());
    for (row, authored) in rows.iter().zip(roles.as_array().unwrap()) {
        assert_eq!(row.name, authored["name"]);
    }
}

#[test]
fn layered_material_maps_follow_masks_overrides_and_slot_switches() {
    use materialcraft_engine::core::UsageBinding;
    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let input = source(&mut session, [0.125, 0.25, 0.5, 0.75]);
    let packed = output(&mut session, input, 0);
    let row = |name: &str, mask: &str| UsageBinding { name: name.into(), components: Some(mask.into()), color_space: Some("raw".into()) };
    session.graph_mut().unwrap().node_mut(packed).unwrap().set_usage_bindings(vec![
        row("specular", "RGB"),
        row("glossiness", "A"),
        row("coatOpacity", "B"),
        row("anisotropyLevel", "R"),
        row("sheenRoughness", "G"),
        row("sheenRoughness", "R"),
        row("mask", "G"),
    ]);
    assert_eq!(color(&mut session, "specular"), [0.125, 0.25, 0.5, 1.0]);
    for (channel, component) in [("coatOpacity", 0.5), ("anisotropyLevel", 0.125), ("sheenRoughness", 0.25), ("glossiness", 0.75)] {
        assert_eq!(color(&mut session, channel)[0], component);
    }
    assert_eq!(session.material_maps().len(), 5);
    execute(&mut session, "view.3d.material.add", &json!({"name":"Gloss"})).unwrap();
    execute(&mut session, "view.3d", &json!({"materialIndex":1,"shader":"specularGlossiness"})).unwrap();
    execute(&mut session, "view.3d", &json!({"shader":"openPbr","channels":{"coatWeight":false}})).unwrap();
    let inspect = execute(&mut session, "session.inspect", &json!({})).unwrap();
    let channels = inspect["material3d"]["channels"].as_array().unwrap();
    let channel = |name: &str| channels.iter().find(|item| item["channel"] == name).unwrap();
    assert_eq!(channel("coatOpacity")["enabledSlots"], json!([]));
    assert_eq!(channel("specular")["enabledSlots"], json!([1]));
    assert_eq!(channel("sheenRoughness")["enabledSlots"], json!([0]));
    let override_node = source(&mut session, [0.875; 4]);
    execute(&mut session, "view.3d.assign", &json!({"node":override_node,"channel":"sheenRoughness"})).unwrap();
    assert_eq!(color(&mut session, "sheenRoughness")[0], 0.875);
    assert!(execute(&mut session, "view.3d.assign", &json!({"node":override_node,"channel":"mask","reset":true})).is_err());
    assert_eq!(color(&mut session, "sheenRoughness")[0], 0.875);
    execute(&mut session, "view.3d.unassign", &json!({"channel":"sheenRoughness"})).unwrap();
    assert_eq!(color(&mut session, "sheenRoughness")[0], 0.25);
}

#[test]
fn extracted_graph_outputs_remain_unclassified() {
    let mut session = new_session();
    let uniform = source(&mut session, [0.8, 0.1, 0.1, 1.0]);
    output(&mut session, uniform, 0);
    execute(&mut session, "graph.select", &json!({"ids": [uniform]})).unwrap();
    execute(&mut session, "graph.createFromSelection", &json!({"name": "Extracted"})).unwrap();
    let (_, graph) = session.pkg.graph_by_name("Extracted").unwrap();
    let output = graph.nodes.iter().find(|node| node.def == "output").unwrap();
    assert_eq!(materialcraft_engine::eval::output_usage(output), "any");
}

#[test]
fn opening_a_graph_shows_its_outputs_only_while_the_preference_is_on() {
    let mut session = new_session();
    let shown = session.material_preview.clone();
    session.view_outputs_on_open = false;
    execute(&mut session, "file.new", &json!({"template": "pbr", "name": "Quiet"})).unwrap();
    assert_eq!(session.material_preview, shown, "the 3D view keeps what it showed");

    session.view_outputs_on_open = true;
    execute(&mut session, "file.new", &json!({"template": "pbr", "name": "Shown"})).unwrap();
    assert_eq!(session.material_preview.graph, Some(session.graph));
}

#[test]
fn opening_a_package_respects_the_output_preview_preference() {
    let mut source = new_session();
    execute(&mut source, "file.new", &json!({"template": "pbr"})).unwrap();
    execute(&mut source, "graph.delete", &json!({"graph": 0})).unwrap();
    let bytes = materialcraft_engine::file_cmds::save_bytes(&source).unwrap();
    let mut destination = new_session();
    destination.view_outputs_on_open = false;

    materialcraft_engine::file_cmds::open_bytes(&mut destination, &bytes, None).unwrap();

    assert_eq!(destination.material_preview.graph, None);

    destination.view_outputs_on_open = true;
    materialcraft_engine::file_cmds::open_bytes(&mut destination, &bytes, None).unwrap();

    assert_eq!(destination.material_preview.graph, Some(0));
}

#[test]
fn reloading_a_package_respects_the_output_preview_preference() {
    let directory = std::env::temp_dir().join(format!("materialcraft-reload-preview-{}", std::process::id()));
    std::fs::create_dir(&directory).unwrap();
    let mut session = new_session();
    let path = directory.join("preview.sbs");
    execute(&mut session, "file.saveAs", &json!({"path": path})).unwrap();

    session.view_outputs_on_open = false;
    execute(&mut session, "file.reload", &json!({})).unwrap();
    let disabled = session.material_preview.clone();
    session.view_outputs_on_open = true;
    execute(&mut session, "file.reload", &json!({})).unwrap();
    std::fs::remove_dir_all(directory).unwrap();

    assert_eq!(disabled, MaterialPreview::default());
    assert_eq!(session.material_preview.graph, Some(0));
}

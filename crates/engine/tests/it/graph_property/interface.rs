use materialcraft_engine::{
    GraphTarget, Session,
    core::{ExposedParameter, FunctionGraph, Graph, NodeId, Package, Resource, ResourceBytes, Value},
    eval::identifier,
    execute, file_cmds,
    nodes::graph_interface::graph_ports,
};
use serde_json::json;

fn add(session: &mut Session, def: &str) -> NodeId {
    let result = execute(session, "graph.port.add", &json!({"def":def})).unwrap();
    NodeId(result["id"].as_u64().unwrap())
}

#[test]
fn port_labels_share_the_graphs_free_names_across_creation_commands() {
    let mut session = materialcraft_engine::new_session();
    let first = add(&mut session, "output");
    let input = add(&mut session, "input_color");
    let output = execute(&mut session, "graph.node.add", &json!({"def":"output","params":{"identifier":"albedo"}})).unwrap();
    let second = NodeId(output["id"].as_u64().unwrap());
    let gray = add(&mut session, "input_grayscale");
    let value = add(&mut session, "input_value");
    let label = |s: &Session, id| s.graph().unwrap().node(id).unwrap().label.clone();

    assert_eq!(label(&session, first), "Output");
    assert_eq!(label(&session, second), "Output 1");
    assert_eq!(identifier(session.graph().unwrap().node(second).unwrap()), "albedo");
    assert_eq!([input, gray, value].map(|id| label(&session, id)), ["Input", "Input 1", "Input 2"]);

    execute(&mut session, "graph.node.rename", &json!({"id":gray,"label":"Mask"})).unwrap();
    let replacement = add(&mut session, "input_value");

    assert_eq!(label(&session, replacement), "Input 1");
    assert_eq!(label(&session, gray), "Mask");
    assert_eq!(label(&session, value), "Input 2");
    let named = execute(&mut session, "graph.node.add", &json!({"def":"output","label":"Roughness"})).unwrap();

    assert_eq!(label(&session, NodeId(named["id"].as_u64().unwrap())), "Roughness");
}

#[test]
fn extraction_reserves_copied_and_generated_port_labels() {
    let mut session = materialcraft_engine::new_session();
    let input = add(&mut session, "input_value");
    let output = add(&mut session, "output");
    let add_node = |session: &mut Session, def| execute(session, "graph.node.add", &json!({"def":def})).unwrap()["id"].clone();
    let mut selected = vec![json!(input), json!(output)];
    for _ in 0..2 {
        let upstream = add_node(&mut session, "uniform");
        let middle = add_node(&mut session, "blur");
        execute(&mut session, "graph.connect", &json!({"from":upstream,"to":middle})).unwrap();
        for _ in 0..2 {
            let downstream = add_node(&mut session, "blur");
            execute(&mut session, "graph.connect", &json!({"from":middle,"to":downstream})).unwrap();
        }
        selected.push(middle);
    }

    let result = execute(&mut session, "graph.createFromSelection", &json!({"name":"Extracted","ids":selected})).unwrap();
    let instance = NodeId(result["instance"].as_u64().unwrap());

    let parent = session.graph().unwrap();
    for port in ["output_1", "output_2"] {
        assert_eq!(parent.connections.iter().filter(|wire| wire.from == instance && wire.from_port == port).count(), 2);
    }

    execute(&mut session, "graph.open", &json!({"graph":"Extracted"})).unwrap();
    let next_input = add(&mut session, "input_grayscale");
    let next_output = add(&mut session, "output");

    let graph = session.graph().unwrap();
    for (definition, prefix) in [("input_color", "Input"), ("output", "Output")] {
        let generated = graph.nodes.iter().filter(|node| node.def == definition && node.id != output && node.id != next_output);
        for (index, node) in generated.enumerate() {
            assert_eq!(node.label, format!("{prefix} {}", index + 1));
            assert_eq!(identifier(node), format!("{}_{}", prefix.to_lowercase(), index + 1));
            assert_eq!(node.automatic_output_label, definition == "output");
        }
    }
    assert_eq!(graph.node(next_input).unwrap().label, "Input 3");
    assert_eq!(graph.node(next_output).unwrap().label, "Output 3");
}

#[test]
fn changing_a_declaration_cannot_break_a_shared_socket_or_is_defined_lookup() {
    let mut graph = Graph::new("Shared");
    graph.exposed.push(ExposedParameter::new("Amount", Value::Float(0.5)));
    graph.exposed.push(ExposedParameter::new("Gate", Value::Bool(false)));
    let input = graph.add_node("input_value", [0.0; 2]);
    graph.node_mut(input).unwrap().params.insert("identifier".into(), Value::Text("Amount".into()));
    let mut lookup = FunctionGraph::default();
    lookup.output = Some(lookup.add("isdefined", &[], Some(Value::Text("Gate".into()))));
    let processor = graph.add_node("value_processor", [0.0; 2]);
    graph.node_mut(processor).unwrap().params.insert("function".into(), Value::Function(Box::new(lookup)));
    let mut package = Package::new("Shared");
    package.graphs.push(graph);
    let mut session = Session::with_library(package, Default::default());
    let before = session.pkg.clone();
    for edit in [json!({"id":"Amount","type":"String"}), json!({"id":"Gate","identifier":"Changed"})] {
        assert!(execute(&mut session, "graph.exposed.edit", &edit).is_err());
        assert_eq!(session.pkg, before);
    }
}

#[test]
fn an_instance_using_the_resolved_source_path_protects_its_arguments() {
    use materialcraft_engine::core::GraphInstance;

    let mut graph = Graph::new("Source");
    graph.exposed.push(ExposedParameter::new("Amount", Value::Float(0.5)));
    let mut package = Package::new("Source");
    package.graphs.push(graph);
    let mut session = Session::with_library(package, Default::default());
    let source = GraphTarget::active(&session);
    let resolved = std::env::temp_dir().join("source.sbs").to_string_lossy().into_owned();
    session.set_file_path("source.sbs".into(), resolved.clone());
    execute(&mut session, "file.newPackage", &json!({"name":"Caller"})).unwrap();
    let graph = session.graph_mut().unwrap();
    let id = graph.add_node("graph_instance", [0.0; 2]);
    graph.node_mut(id).unwrap().instance = Some(GraphInstance {
        package: resolved,
        graph: "Source".into(),
        label: String::new(),
        defaults: Default::default(),
        inputs: Vec::new(),
        outputs: Vec::new(),
    });
    let edit = json!({"document":source.document,"graph":source.graph,"id":"Amount","identifier":"Changed"});
    assert!(execute(&mut session, "graph.exposed.edit", &edit).is_err());
    assert_eq!(source.get(&session).unwrap().exposed[0].id, "Amount");
}

#[test]
fn port_visibility_tracks_overrides_and_value_defaults_without_hiding_declarations() {
    let mut session = materialcraft_engine::new_session();
    execute(&mut session, "graph.exposed.add", &json!({"id":"enabled","default":Value::Bool(false)})).unwrap();
    let gate = add(&mut session, "input_value");
    execute(&mut session, "graph.node.param", &json!({"id":gate,"param":"default","value":2.0})).unwrap();
    let name = identifier(session.graph().unwrap().node(gate).unwrap());
    let condition = format!("input.enabled && input.{name} > 0");
    let ports = ["input_color", "input_grayscale", "input_value", "output"].map(|def| {
        let id = add(&mut session, def);
        execute(&mut session, "graph.node.port_settings", &json!({"id":id,"visibleIf":condition})).unwrap();
        id
    });
    let inspect = |session: &mut Session, visible: bool| {
        let info = execute(session, "graph.properties", &json!({})).unwrap();
        for id in ports {
            let row = info["ports"].as_array().unwrap().iter().find(|row| row["id"] == id.0).unwrap();
            assert_eq!(row["visible"], visible);
            assert_eq!(row["portMetadata"]["visibleIf"], condition);
        }
    };
    inspect(&mut session, false);
    execute(&mut session, "graph.exposed.set", &json!({"id":"enabled","value":true})).unwrap();
    inspect(&mut session, true);
    execute(&mut session, "graph.node.param", &json!({"id":gate,"param":"default","value":0.0})).unwrap();
    inspect(&mut session, false);

    assert!(execute(&mut session, "graph.port.remove", &json!({"id":gate})).is_err());
    inspect(&mut session, false);

    // A file already missing the input must still fail open, with its original condition intact.
    session.graph_mut().unwrap().remove_nodes(&[gate]);
    inspect(&mut session, true);
}

#[test]
fn port_conditions_protect_exposed_inputs_and_rename_quoted_value_ports() {
    let mut session = materialcraft_engine::new_session();
    let output = add(&mut session, "output");
    let gate = add(&mut session, "input_value");
    execute(&mut session, "graph.exposed.add", &json!({"id":"Gate","default":Value::Bool(false)})).unwrap();
    let rename = |session: &mut Session, name: &str| execute(session, "graph.node.param", &json!({"id":gate,"param":"identifier","value":name}));
    rename(&mut session, "[").unwrap();
    let condition = r#"input [ "[" ] == 0 && input.Gate"#;
    execute(&mut session, "graph.node.port_settings", &json!({"id":output,"visibleIf":condition})).unwrap();
    let before = session.pkg.clone();
    assert!(execute(&mut session, "graph.exposed.edit", &json!({"id":"Gate","identifier":"Enabled"})).is_err());
    assert_eq!(session.pkg, before);
    assert!(execute(&mut session, "graph.exposed.delete", &json!({"id":"Gate"})).is_err());
    assert_eq!(session.pkg, before);
    rename(&mut session, "level").unwrap();
    let node = session.graph().unwrap().node(output).unwrap();
    assert_eq!(node.port_metadata.as_ref().unwrap().visible_if, r#"input [ "level" ] == 0 && input.Gate"#);

    execute(&mut session, "graph.node.port_settings", &json!({"id":output,"visibleIf":""})).unwrap();
    execute(&mut session, "graph.exposed.edit", &json!({"id":"Gate","visibleIf":"input.Gate"})).unwrap();
    execute(&mut session, "graph.exposed.delete", &json!({"id":"Gate"})).unwrap();
    assert!(session.graph().unwrap().exposed.iter().all(|input| input.id != "Gate"));
}

#[test]
fn value_port_rename_keeps_visibility_references_and_removal_protects_them() {
    let mut session = materialcraft_engine::new_session();
    let gate = add(&mut session, "input_value");
    let output = add(&mut session, "output");
    let rename = |session: &mut Session, name: &str| execute(session, "graph.node.param", &json!({"id":gate,"param":"identifier","value":name}));
    rename(&mut session, "mode").unwrap();
    let condition = r#"input.mode && input['mode'] && input [ "mode" ] && input.mode2 && input["input.mode"]"#;
    execute(&mut session, "graph.node.port_settings", &json!({"id":output,"visibleIf":condition})).unwrap();
    execute(&mut session, "graph.exposed.add", &json!({"id":"extra","default":Value::Bool(false),"visibleIf":"!input.mode"})).unwrap();
    rename(&mut session, "enabled").unwrap();
    let graph = session.graph().unwrap();
    assert_eq!(graph.exposed.iter().find(|input| input.id == "extra").unwrap().visible_if, "!input.enabled");
    assert_eq!(
        graph.node(output).unwrap().port_metadata.as_ref().unwrap().visible_if,
        r#"input.enabled && input['enabled'] && input [ "enabled" ] && input.mode2 && input["input.mode"]"#
    );
    execute(&mut session, "graph.node.port_settings", &json!({"id":output,"visibleIf":""})).unwrap();
    assert!(execute(&mut session, "graph.port.remove", &json!({"id":gate})).is_err());
}

#[test]
fn removing_middle_ports_preserves_the_other_ports_and_their_wires() {
    let mut session = materialcraft_engine::new_session();
    let first = add(&mut session, "input_color");
    execute(&mut session, "graph.node.param", &json!({"id":first,"param":"identifier","value":"input3"})).unwrap();
    let middle = add(&mut session, "input_value");
    let last = add(&mut session, "input_grayscale");
    let source = identifier(session.graph().unwrap().node(last).unwrap());
    assert_ne!(source, "input3");
    let output = add(&mut session, "output");
    let retired = add(&mut session, "output");
    let tail = add(&mut session, "output");
    let destination = identifier(session.graph().unwrap().node(tail).unwrap());
    for (from, to) in [(first, output), (last, tail)] {
        execute(&mut session, "graph.connect", &json!({"from":from,"to":to})).unwrap();
    }
    execute(&mut session, "graph.primaryInput", &json!({"id":last})).unwrap();
    let before = session.graph().unwrap().clone();
    for id in [first, last, tail] {
        assert!(execute(&mut session, "graph.port.remove", &json!({"id":id})).is_err());
    }
    assert!(execute(&mut session, "graph.primaryInput", &json!({"id":middle})).is_err());
    assert_eq!(session.graph().unwrap(), &before);

    execute(&mut session, "graph.port.remove", &json!({"id":middle})).unwrap();
    execute(&mut session, "graph.port.remove", &json!({"id":retired})).unwrap();
    let reduced = session.graph().unwrap().clone();
    assert_eq!(reduced.connections, before.connections);
    assert_eq!(reduced.primary_input, Some(last));
    assert_eq!(reduced.nodes.iter().map(|node| node.id).collect::<Vec<_>>(), [first, last, output, tail]);
    for _ in 0..2 {
        execute(&mut session, "edit.undo", &json!({})).unwrap();
    }
    assert_eq!(session.graph().unwrap(), &before);
    for _ in 0..2 {
        execute(&mut session, "edit.redo", &json!({})).unwrap();
    }
    assert_eq!(session.graph().unwrap(), &reduced);

    for path in ["interface.sbs", "interface.mcraft", "interface.mcmat"] {
        session.path = Some(path.into());
        let bytes = if path.ends_with("mcmat") {
            materialcraft_engine::material_cmds::material_bytes(&session, 0).unwrap()
        } else {
            file_cmds::save_bytes(&session).unwrap()
        };
        let mut opened = materialcraft_engine::new_session();
        file_cmds::open_bytes(&mut opened, &bytes, Some(path.into())).unwrap();
        let graph = opened.graph().unwrap();
        assert_eq!(graph_ports(graph), graph_ports(&reduced), "{path}");
        let input = graph.node(graph.primary_input.unwrap()).unwrap();
        assert_eq!(identifier(input), source);
        let last = graph.nodes.iter().find(|node| identifier(node) == destination).unwrap();
        assert_eq!(graph.input_of(last.id, "input").unwrap().from, input.id);
    }
}

#[test]
fn connected_instance_ports_cannot_be_deleted_from_the_source() {
    let mut source = Graph::new("Source");
    let output = source.add_node("output", [0.0; 2]);
    let mut caller = Graph::new("Caller");
    let instance = caller.add_node("graph_instance", [0.0; 2]);
    caller.node_mut(instance).unwrap().params.insert("graph".into(), Value::Text(source.name.clone()));
    let sink = caller.add_node("output", [240.0, 0.0]);
    caller.connect(instance, "output", sink, "input").unwrap();
    let mut package = Package::new("References");
    package.graphs = vec![source, caller];
    let mut session = Session::new(package);
    let original = session.pkg.clone();
    assert!(execute(&mut session, "graph.port.remove", &json!({"graph":"Source","id":output})).is_err());
    assert!(execute(&mut session, "graph.node.param", &json!({"graph":"Source","id":output,"param":"identifier","value":"other"})).is_err());
    assert_eq!(session.pkg, original);
}

#[test]
fn pinned_port_renames_keep_preview_interpretation_and_primary_input_together() {
    let mut session = materialcraft_engine::new_session();
    let target = GraphTarget::active(&session);
    let first = add(&mut session, "input_color");
    let second = add(&mut session, "input_grayscale");
    let graph = session.graph_mut().unwrap();
    let first_name = identifier(graph.node(first).unwrap());
    let second_name = identifier(graph.node(second).unwrap());
    graph.primary_input = Some(first);
    graph.input_images.insert(first_name.clone(), "Albedo".into());
    graph.input_images.insert(second_name.clone(), "Mask".into());
    graph.input_images_from_file.insert(first_name.clone());
    graph.input_images_linear.insert(second_name.clone());
    let before = graph.clone();
    for name in ["Albedo", "Mask"] {
        session.pkg.resources.push(Resource::new(name, format!("{name}.png"), ResourceBytes::new(vec![1])));
    }
    execute(&mut session, "file.newPackage", &json!({"name":"Other"})).unwrap();
    add(&mut session, "input_color");
    let active = session.pkg.clone();
    let rename = |session: &mut Session, id: NodeId, name: &str| {
        execute(session, "graph.node.param", &json!({"document":target.document,"graph":target.graph,"id":id,"param":"identifier","value":name}))
    };

    assert!(rename(&mut session, first, &second_name).is_err());
    assert_eq!(target.get(&session).unwrap(), &before);
    rename(&mut session, first, "paint").unwrap();
    rename(&mut session, second, "coverage").unwrap();
    let after = target.get(&session).unwrap().clone();
    assert_eq!(after.primary_input, Some(first));
    assert_eq!(after.input_images, [("paint".into(), "Albedo".into()), ("coverage".into(), "Mask".into())].into());
    assert_eq!(after.input_images_from_file, ["paint".into()].into());
    assert_eq!(after.input_images_linear, ["coverage".into()].into());

    for _ in 0..2 {
        execute(&mut session, "edit.undo", &json!({"document":target.document})).unwrap();
    }
    assert_eq!(target.get(&session).unwrap(), &before);
    for _ in 0..2 {
        execute(&mut session, "edit.redo", &json!({"document":target.document})).unwrap();
    }
    assert_eq!(target.get(&session).unwrap(), &after);
    assert_eq!(session.pkg, active);

    let bytes = materialcraft_engine::formats::sbs::write_sbs(target.package(&session).unwrap()).unwrap();
    let loaded = materialcraft_engine::formats::sbs::read_sbs(&bytes, "renamed.sbs", &|_| None).unwrap();
    let graph = &loaded.pkg.graphs[target.graph];
    assert_eq!(identifier(graph.node(graph.primary_input.unwrap()).unwrap()), "paint");
    assert_eq!(graph.input_images, after.input_images);
    assert_eq!(graph.input_images_linear, after.input_images_linear);
    assert_eq!(graph.input_images_from_file, after.input_images_from_file);
}

#[test]
fn instance_arguments_protect_their_ports_and_reset_to_the_wire() {
    let mut source = Graph::new("Source");
    let input = source.add_node("input_value", [0.0; 2]);
    source.node_mut(input).unwrap().params.extend([("identifier".into(), Value::Text("count".into())), ("default".into(), Value::Int(2))]);
    let output = source.add_node("output", [0.0; 2]);
    source.connect(input, "output", output, "input").unwrap();
    let mut package = Package::new("Source");
    package.graphs.push(source);
    let mut session = Session::new(package);
    let target = GraphTarget::active(&session);
    session.path = Some("source.sbs".into());
    execute(&mut session, "file.newPackage", &json!({"name":"Caller"})).unwrap();
    let instance = execute(&mut session, "graph.instance.add", &json!({"document":target.document,"graph":"Source"})).unwrap()["id"].as_u64().unwrap();
    let result = |session: &mut Session| session.cook().nodes[&NodeId(instance)].outputs[0].as_value().cloned();
    let rename = json!({"document":target.document,"graph":target.graph,"id":input,"param":"identifier","value":"other"});
    let reset = json!({"document":target.document,"graph":target.graph,"id":input,"param":"identifier"});
    let argument = json!({"id":instance,"param":"count"});
    execute(&mut session, "graph.node.param", &json!({"id":instance,"param":"count","value":7})).unwrap();
    assert_eq!(result(&mut session), Some(Value::Int(7)));
    assert!(execute(&mut session, "graph.node.param", &rename).is_err());
    assert!(execute(&mut session, "graph.node.reset", &reset).is_err());
    execute(&mut session, "graph.node.reset", &argument).unwrap();
    assert_eq!(result(&mut session), Some(Value::Int(2)));

    execute(&mut session, "graph.node.function", &json!({"id":instance,"param":"count","value":5})).unwrap();
    assert!(execute(&mut session, "graph.node.param", &rename).is_err());
    execute(&mut session, "graph.node.reset", &argument).unwrap();
    let wire = execute(&mut session, "graph.node.add", &json!({"def":"input_value","params":{"default":Value::Int(9)}})).unwrap()["id"].clone();
    execute(&mut session, "graph.connect", &json!({"from":wire,"to":instance,"toPort":"count"})).unwrap();
    assert!(execute(&mut session, "graph.node.param", &rename).is_err());
    assert!(execute(&mut session, "graph.node.param", &json!({"id":wire,"param":"default","value":Value::Bool(true)})).is_err());
    assert!(execute(&mut session, "graph.node.reset", &json!({"id":wire,"param":"default"})).is_err());
    execute(&mut session, "graph.node.param", &json!({"id":instance,"param":"count","value":4})).unwrap();
    assert_eq!(result(&mut session), Some(Value::Int(4)));
    execute(&mut session, "graph.node.reset", &argument).unwrap();
    assert_eq!(result(&mut session), Some(Value::Int(9)));
    execute(&mut session, "graph.disconnect", &json!({"to":instance,"toPort":"count"})).unwrap();
    execute(&mut session, "graph.node.param", &rename).unwrap();
    assert!(session.input_ports(NodeId(instance)).contains(&"other".into()));
}

#[test]
fn image_binding_checks_the_inspected_package_and_removal_clears_only_its_binding() {
    use materialcraft_engine::{
        formats::{Depth, encode},
        image::{Image, Kind},
    };
    let mut session = materialcraft_engine::new_session();
    let target = GraphTarget::active(&session);
    let id = add(&mut session, "input_color");
    let name = identifier(session.graph().unwrap().node(id).unwrap());
    let bytes = encode(&Image::filled(2, 2, Kind::Gray, [0.25; 4]), "png", Depth::U8, false).unwrap();
    session.pkg.resources.extend([
        Resource::new("Valid", "image.png", ResourceBytes::new(bytes)),
        Resource::new("Mesh", "mesh.obj", ResourceBytes::new(vec![1])),
        Resource::new("Empty", "missing.png", ResourceBytes::default()),
        Resource::new("Invalid", "broken.png", ResourceBytes::new(vec![1, 2, 3])),
    ]);
    execute(&mut session, "file.newPackage", &json!({"name":"Other"})).unwrap();
    add(&mut session, "input_color");
    let active = session.pkg.clone();
    let bind = |resource: &str| json!({"document":target.document,"graph":target.graph,"identifier":name,"resource":resource,"linear":true});
    execute(&mut session, "graph.input.bind", &bind("Valid")).unwrap();
    let bound = target.get(&session).unwrap().clone();
    for invalid in ["Empty", "Invalid", "Mesh"] {
        assert!(execute(&mut session, "graph.input.bind", &bind(invalid)).is_err());
        assert_eq!(target.get(&session).unwrap(), &bound);
    }
    execute(&mut session, "graph.port.remove", &json!({"document":target.document,"graph":target.graph,"id":id})).unwrap();
    assert!(!target.get(&session).unwrap().input_images.contains_key(&name));
    execute(&mut session, "edit.undo", &json!({"document":target.document})).unwrap();
    assert_eq!(target.get(&session).unwrap(), &bound);
    execute(&mut session, "edit.redo", &json!({"document":target.document})).unwrap();
    execute(&mut session, "graph.port.add", &json!({"document":target.document,"graph":target.graph,"def":"input_grayscale"})).unwrap();
    let graph = target.get(&session).unwrap();
    assert!(graph.input_images.is_empty() && graph.input_images_linear.is_empty());
    assert_eq!(session.pkg, active);
}

#[test]
fn imported_choice_lists_keep_implicit_codes_when_editing_labels() {
    let mut session = materialcraft_engine::new_session();
    let mut input = ExposedParameter::new("Style", Value::Enum(1));
    input.options = vec!["First".into(), "Second".into()];
    session.pkg.graphs[0].exposed.push(input);

    let reopen = |session: &Session| {
        let bytes = file_cmds::save_bytes(session).unwrap();
        let package = materialcraft_engine::formats::sbs::read_sbs(&bytes, "style.sbs", &|_| None).unwrap().pkg;
        package.graphs[0].exposed[0].clone()
    };
    let imported = reopen(&session);
    assert!(imported.option_values.is_empty());
    session.pkg.graphs[0].exposed[0] = imported;
    execute(&mut session, "graph.exposed.edit", &json!({"id":"Style","widgetOption":["buttonGroup","1"]})).unwrap();
    let buttons = reopen(&session);
    assert_eq!(buttons.options, ["First", "Second"]);
    assert_eq!(buttons.widget.unwrap().name, "enumbuttons");

    execute(&mut session, "graph.exposed.edit", &json!({"id":"Style","widgetOption":["buttonGroup","0"]})).unwrap();
    execute(&mut session, "graph.exposed.edit", &json!({"id":"Style","choices":[[0,"First"],[1,"Renamed"],[2,"Third"]]})).unwrap();
    for edited in [session.pkg.graphs[0].exposed[0].clone(), reopen(&session)] {
        assert_eq!(edited.options, ["First", "Renamed", "Third"]);
        assert_eq!(edited.default, Value::Enum(1));
        assert!(edited.option_values.is_empty());
    }
}

#[test]
fn changing_choice_codes_preserves_overrides_and_presets_or_fails_atomically() {
    let mut session = materialcraft_engine::new_session();
    let mut input = ExposedParameter::new("Style", Value::Enum(1));
    input.options = vec!["First".into(), "Second".into(), "Third".into()];
    let graph = session.graph_mut().unwrap();
    graph.exposed.push(input);
    graph.inputs.insert("Style".into(), Value::Enum(0));
    execute(&mut session, "graph.preset.save", &json!({"name":"First"})).unwrap();
    session.graph_mut().unwrap().inputs.insert("Style".into(), Value::Enum(1));

    let before = session.graph().unwrap().clone();
    for missing in [0, 1] {
        let choices = json!([[1 - missing, "Keep"], [7, "New"]]);
        assert!(execute(&mut session, "graph.exposed.edit", &json!({"id":"Style","choices":choices})).is_err());
        assert_eq!(session.graph().unwrap(), &before);
    }

    execute(&mut session, "graph.exposed.edit", &json!({"id":"Style","choices":[[0,"First"],[1,"Second"],[7,"New"]]})).unwrap();
    let graph = session.graph().unwrap();
    assert_eq!(graph.exposed[0].default, Value::Int(1));
    assert_eq!(graph.inputs["Style"], Value::Int(1));
    assert_eq!(graph.presets[0].values["Style"], Value::Int(0));
    execute(&mut session, "graph.preset.apply", &json!({"name":"First"})).unwrap();
    assert_eq!(session.graph().unwrap().inputs["Style"], Value::Int(0));
}

#[test]
fn inactive_function_argument_edits_and_partial_presets_survive_reopening() {
    let mut session = materialcraft_engine::new_session();
    let mut function = Graph::new("Function");
    function.function = Some(FunctionGraph::constant(Value::Bool(true)));
    function.exposed.push(ExposedParameter::new("Gate", Value::Bool(false)));
    session.pkg.graphs.push(function);
    let canvas = session.graph().unwrap().clone();
    execute(&mut session, "graph.exposed.add", &json!({"graph":1,"id":"Speed","default":0.25,"connectable":true})).unwrap();
    execute(&mut session, "graph.exposed.edit", &json!({"graph":1,"id":"Speed","label":"Rate","visibleIf":"input.Gate","index":0,"userData":"scale"})).unwrap();
    execute(&mut session, "graph.exposed.set", &json!({"graph":1,"id":"Speed","value":0.75})).unwrap();
    execute(&mut session, "graph.preset.save", &json!({"graph":1,"name":"Fast","ids":["Speed"]})).unwrap();
    execute(&mut session, "graph.preset.edit", &json!({"graph":1,"name":"Fast","duplicate":"Copy","index":0})).unwrap();
    execute(&mut session, "graph.exposed.reset", &json!({"graph":1,"id":"Speed"})).unwrap();
    execute(&mut session, "graph.exposed.set", &json!({"graph":1,"id":"Gate","value":true})).unwrap();
    execute(&mut session, "graph.preset.apply", &json!({"graph":1,"name":"Copy"})).unwrap();
    assert_eq!(session.graph().unwrap(), &canvas);
    assert!(execute(&mut session, "graph.port.add", &json!({"graph":1,"def":"input_value"})).is_err());
    assert!(execute(&mut session, "graph.exposed.edit", &json!({"graph":1,"id":"Speed","type":"String"})).is_err());
    let bytes = file_cmds::save_bytes(&session).unwrap();
    let reopened = materialcraft_engine::formats::sbs::read_sbs(&bytes, "arguments.sbs", &|_| None).unwrap().pkg;
    let graph = &reopened.graphs[1];
    assert!(graph.exposed[0].connectable);
    assert_eq!(graph.exposed[0].label, "Rate");
    assert_eq!(graph.exposed[0].visible_if, "input.Gate");
    assert_eq!(graph.exposed[0].default, Value::Float(0.25));
    assert_eq!(graph.input_value("Speed"), Some(&Value::Float(0.75)));
    assert_eq!(graph.input_value("Gate"), Some(&Value::Bool(true)));
    assert_eq!(graph.presets[0].name, "Copy");
    assert!(!graph.presets[0].values.contains_key("Gate"));
}

#[test]
fn graph_metadata_tracks_resource_moves_and_publication_is_independent_of_library_visibility() {
    use materialcraft_engine::{
        formats::{Depth, encode},
        image::{Image, Kind},
        material_cmds::material_bytes,
    };
    let mut session = materialcraft_engine::new_session();
    let input = add(&mut session, "input_color");
    let output = add(&mut session, "output");
    execute(&mut session, "graph.connect", &json!({"from":input,"to":output})).unwrap();
    let pixels = encode(&Image::filled(2, 2, Kind::Gray, [0.25; 4]), "png", Depth::U8, false).unwrap();
    session.pkg.resources.push(Resource::new("Ink", "ink.png", ResourceBytes::new(pixels)));
    let rows = json!([{"type":"url","key":"Icon","value":"Resources/Ink"},{"type":"string","key":"Note","value":"Resources/Ink"}]);
    execute(&mut session, "graph.attributes", &json!({"metadata":rows,"allowPublication":false})).unwrap();
    execute(&mut session, "folder.create", &json!({"parent":"Resources","name":"Artwork"})).unwrap();
    execute(&mut session, "explorer.move", &json!({"resource":"Ink","parent":"Resources/Artwork"})).unwrap();
    assert!(material_bytes(&session, 0).is_err());
    session.path = Some("graph.mcraft".into());
    let bytes = file_cmds::save_bytes(&session).unwrap();
    let mut reopened = materialcraft_engine::new_session();
    file_cmds::open_bytes(&mut reopened, &bytes, session.path.clone()).unwrap();
    let graph = reopened.graph().unwrap();
    assert!(graph.exclude_from_publication);
    assert!(!graph.attributes.hide_in_library);
    assert_eq!(graph.metadata[0].value, reopened.pkg.resource("Ink").unwrap().sbs_path());
    assert_eq!(graph.metadata[1].value, "Resources/Ink");
    execute(&mut reopened, "graph.attributes", &json!({"allowPublication":true,"hideInLibrary":true})).unwrap();
    let bytes = material_bytes(&reopened, 0).unwrap();
    let mut published = materialcraft_engine::new_session();
    file_cmds::open_bytes(&mut published, &bytes, Some("graph.mcmat".into())).unwrap();
    assert_eq!(published.pkg.resources.len(), 1);
    assert_eq!(published.graph().unwrap().metadata[0].value, published.pkg.resources[0].sbs_path());
}

#[test]
fn copying_one_setting_preserves_other_fields_and_rejects_drivers_atomically() {
    use materialcraft_engine::core::BaseParameter;
    let mut session = materialcraft_engine::new_session();
    let graph = session.graph_mut().unwrap();
    let [a, b, c] = [0.0, 1.0, 2.0].map(|x| graph.add_node("uniform", [x, 0.0]));
    graph.node_mut(a).unwrap().base.seed = 137;
    graph.node_mut(b).unwrap().base.tiling = [false, true];
    let before = session.pkg.clone();
    let patch = json!({"id":a,"ids":[a,b,c],"param":"randomseed"});
    execute(&mut session, "graph.selection.copyBase", &patch).unwrap();
    let after = session.graph().unwrap();
    assert_eq!(after.node(c).unwrap().base.seed, after.node(a).unwrap().base.seed);
    assert_eq!(after.node(b).unwrap().base.tiling, [false, true]);
    execute(&mut session, "edit.undo", &json!({})).unwrap();
    assert_eq!(session.pkg, before);
    session.graph_mut().unwrap().node_mut(c).unwrap().base.functions.insert(BaseParameter::RandomSeed, FunctionGraph::constant(Value::Int(1)));
    let before = session.pkg.clone();
    assert!(execute(&mut session, "graph.selection.copyBase", &patch).is_err());
    assert_eq!(session.pkg, before);
}

#[test]
fn numeric_annotation_edits_route_to_the_pinned_document_and_undo_there() {
    let mut session = materialcraft_engine::new_session();
    let owner = GraphTarget::active(&session);
    let first = execute(&mut session, "graph.comment.add", &json!({"text":"First"})).unwrap();
    let before = owner.get(&session).unwrap().clone();
    execute(&mut session, "file.new", &json!({"name":"Other","newPackage":true,"template":"empty"})).unwrap();
    let other = execute(&mut session, "graph.comment.add", &json!({"text":"Other"})).unwrap();
    assert_eq!(first["id"], other["id"]);
    let canvas = session.graph().unwrap().clone();
    let edit = json!({"id":first["id"],"document":owner.document,"graph":owner.graph,"canvas":{"kind":"graph"},"at":[17.0,-29.0],"size":[100.0,80.0]});
    execute(&mut session, "graph.comment.edit", &edit).unwrap();
    assert_eq!(owner.get(&session).unwrap().comments[0].pos, [17.0, -29.0]);
    assert_eq!(owner.get(&session).unwrap().comments[0].size, [100.0, 80.0]);
    assert_eq!(session.graph().unwrap(), &canvas);
    execute(&mut session, "edit.undo", &json!({"document":owner.document})).unwrap();
    assert_eq!(owner.get(&session).unwrap(), &before);
    assert_eq!(session.graph().unwrap(), &canvas);
}

#[test]
fn graph_base_functions_validate_result_types_and_restore_the_stored_seed() {
    let mut session = materialcraft_engine::new_session();
    execute(&mut session, "graph.seed", &json!({"seed":73})).unwrap();
    let seed = FunctionGraph::constant(Value::Int(8));
    let size = FunctionGraph::constant(Value::Int2([3, 4]));
    let edit = |param: &str, function: &FunctionGraph| json!({"param":param,"function":function});
    execute(&mut session, "graph.baseFunction", &edit("randomseed", &seed)).unwrap();
    execute(&mut session, "graph.baseFunction", &edit("outputsize", &size)).unwrap();
    assert!(execute(&mut session, "graph.baseFunction", &edit("outputsize", &seed)).is_err());
    assert!(execute(&mut session, "graph.baseFunction", &edit("randomseed", &size)).is_err());
    let graph = session.graph().unwrap();
    assert_eq!(graph.seed_function.as_ref(), Some(&seed));
    assert_eq!(graph.output_size_function.as_ref(), Some(&size));
    execute(&mut session, "graph.baseFunction", &json!({"param":"randomseed","function":null})).unwrap();
    assert!(session.graph().unwrap().seed_function.is_none());
    assert_eq!(session.graph().unwrap().seed, 73);
}

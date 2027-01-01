use materialcraft_engine::{
    FunctionGraphTarget, Session,
    core::{FunctionGraph, NodeId, Value},
    execute,
    formats::sbs::{read_sbs, write_sbs},
    new_session,
};
use serde_json::json;

fn add(session: &mut Session, definition: &str) -> NodeId {
    NodeId(execute(session, "graph.node.add", &json!({"def": definition})).unwrap()["id"].as_u64().unwrap())
}

fn assert_add_rejected(connection: serde_json::Value) {
    let mut session = new_session();
    add(&mut session, "uniform");
    let package = session.pkg.clone();
    let history = session.history();
    let selection = session.selection.clone();

    let request = json!({"def": "levels", "connectFrom": connection});
    let error = execute(&mut session, "graph.node.add", &request).unwrap_err();

    assert!(error.to_string().contains("connectFrom"), "{error}");
    assert_eq!(session.pkg, package);
    assert_eq!(session.history(), history);
    assert_eq!(session.selection, selection);
}

#[test]
fn add_rejects_a_bare_source_id() {
    assert_add_rejected(json!(14));
}

#[test]
fn add_requires_a_source_node_id_in_the_connection() {
    for connection in [json!({}), json!({"node": "14"}), json!({"node": -1}), json!({"node": 1.5})] {
        assert_add_rejected(connection);
    }
}

#[test]
fn add_rejects_an_invalid_port_instead_of_wiring_the_default() {
    let mut session = new_session();
    let source = add(&mut session, "uniform");
    let original = session.pkg.clone();
    let request = json!({"def": "levels", "connectFrom": {"node": source.0, "port": 1}});

    let error = execute(&mut session, "graph.node.add", &request).unwrap_err();

    assert!(error.to_string().contains("connectFrom.port"), "{error}");
    assert_eq!(session.pkg, original);
    for connection in [json!({"node": source.0}), json!({"node": source.0, "port": "output"})] {
        let request = json!({"def": "levels", "connectFrom": connection});
        let id = execute(&mut session, "graph.node.add", &request).unwrap()["id"].as_u64().unwrap();
        let edge = session.graph().unwrap().connections.last().unwrap();
        assert_eq!((edge.from, edge.to), (source, NodeId(id)));
        session.undo().unwrap();
        assert_eq!(session.pkg, original);
    }
}

#[test]
fn value_inputs_feed_authored_processors_and_round_trip() {
    let mut session = new_session();
    let input = add(&mut session, "input_value");
    execute(&mut session, "graph.node.param", &json!({"id": input.0, "param": "default", "value": 0.35})).unwrap();
    let first =
        NodeId(execute(&mut session, "graph.node.add", &json!({"def": "value_processor", "connectFrom": {"node": input.0}})).unwrap()["id"].as_u64().unwrap());
    let second = add(&mut session, "value_processor");
    execute(&mut session, "graph.connect", &json!({"from": input.0, "to": second.0, "toPort": "value1"})).unwrap();

    assert_eq!(session.graph().unwrap().connections.len(), 2);

    assert!(session.undo().is_some());
    assert_eq!(session.graph().unwrap().connections.len(), 1);
    assert_eq!(session.graph().unwrap().connections[0].to, first);
    assert!(session.redo().is_some());

    for node in [first, second] {
        let target = FunctionGraphTarget::Parameter { node, parameter: "function".into() };
        assert_eq!(target.current(&session).unwrap(), &FunctionGraph::default());
        let mut function = FunctionGraph::default();
        function.output = Some(function.add("get_float1", &[], Some(Value::Text("value1".into()))));
        execute(&mut session, "graph.function.set", &json!({"target": target, "function": function})).unwrap();
    }

    session.cook();
    for node in [first, second] {
        assert_eq!(session.cooked.value(node, 0), Some(&Value::Float(0.35)));
    }

    let bytes = write_sbs(&session.pkg).unwrap();
    let loaded = read_sbs(&bytes, "fan_out.sbs", &|_| None).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let mut loaded = Session::new(loaded.pkg);
    loaded.cook();
    assert_eq!(loaded.graph().unwrap().connections.len(), 2);
    for node in loaded.graph().unwrap().nodes.iter().filter(|node| node.def == "value_processor") {
        assert_eq!(loaded.cooked.value(node.id, 0), Some(&Value::Float(0.35)));
        assert!(loaded.cooked.nodes[&node.id].error.is_none());
    }
}

#[test]
fn reconnection_is_atomic_and_preserves_other_branches() {
    let mut session = new_session();
    let input = add(&mut session, "input_value");
    let first = add(&mut session, "value_processor");
    let second = add(&mut session, "value_processor");
    let third = add(&mut session, "value_processor");
    for target in [first, second] {
        execute(&mut session, "graph.connect", &json!({"from": input.0, "to": target.0})).unwrap();
    }
    let original = session.pkg.clone();

    let invalid = json!({"from": input.0, "to": third.0, "toPort": "input0", "detach": {"to": first.0, "toPort": "value1"}});
    assert!(execute(&mut session, "graph.connect", &invalid).is_err());
    assert_eq!(session.pkg, original);

    execute(&mut session, "graph.connect", &json!({"from": input.0, "to": third.0, "detach": {"to": first.0, "toPort": "value1"}})).unwrap();
    let graph = session.graph().unwrap();
    assert!(graph.input_of(first, "value1").is_none());
    assert_eq!(graph.input_of(second, "value1").unwrap().from, input);
    assert_eq!(graph.input_of(third, "value1").unwrap().from, input);
    assert!(session.undo().is_some());
    assert_eq!(session.pkg, original);

    execute(&mut session, "graph.connect", &json!({"from": first.0, "to": third.0})).unwrap();
    let original = session.pkg.clone();
    let cycle = json!({"from": first.0, "to": first.0, "detach": {"to": third.0, "toPort": "value1"}});
    assert!(execute(&mut session, "graph.connect", &cycle).is_err());
    assert_eq!(session.pkg, original);
}

#[test]
fn clipboard_variants_keep_internal_wires_and_optionally_keep_incoming_links() {
    let mut session = new_session();
    let input = add(&mut session, "input_value");
    let first = add(&mut session, "value_processor");
    let second = add(&mut session, "value_processor");
    execute(&mut session, "graph.connect", &json!({"from": input.0, "to": first.0})).unwrap();
    execute(&mut session, "graph.connect", &json!({"from": first.0, "to": second.0})).unwrap();
    execute(&mut session, "edit.copy", &json!({"ids": [first.0, second.0]})).unwrap();

    for (command, incoming) in [("edit.paste", true), ("edit.pasteWithoutLinks", false), ("edit.duplicate", true), ("edit.duplicateWithoutLinks", false)] {
        session.selection = vec![first, second];
        execute(&mut session, command, &json!({"snapToGrid": true})).unwrap();
        let selected = &session.selection;
        let graph = session.graph().unwrap();
        assert_eq!(graph.connections.iter().filter(|wire| selected.contains(&wire.from) && selected.contains(&wire.to)).count(), 1);
        assert_eq!(graph.connections.iter().filter(|wire| wire.from == input && selected.contains(&wire.to)).count(), usize::from(incoming));
        assert!(graph.nodes.iter().filter(|node| selected.contains(&node.id)).all(|node| node.pos.iter().all(|coordinate| coordinate % 32.0 == 0.0)));
    }

    execute(&mut session, "file.new", &json!({"template": "empty"})).unwrap();
    execute(&mut session, "edit.paste", &json!({})).unwrap();
    assert_eq!(session.graph().unwrap().connections.len(), 1);
}

#[test]
fn snapping_is_explicit_in_engine_commands_and_preserves_saved_positions() {
    let mut session = new_session();
    let result = execute(&mut session, "graph.node.add", &json!({"def": "uniform", "at": [19, -19], "snapToGrid": true})).unwrap();
    let node = NodeId(result["id"].as_u64().unwrap());
    assert_eq!(session.graph().unwrap().node(node).unwrap().pos, [32.0, -32.0]);
    execute(&mut session, "graph.node.move", &json!({"by": [20, 20], "snapToGrid": true})).unwrap();
    assert_eq!(session.graph().unwrap().node(node).unwrap().pos, [64.0, 0.0]);
    execute(&mut session, "graph.node.move", &json!({"to": [19, -19], "snapToGrid": false})).unwrap();
    assert_eq!(session.graph().unwrap().node(node).unwrap().pos, [19.0, -19.0]);

    let loaded = read_sbs(&write_sbs(&session.pkg).unwrap(), "positions.sbs", &|_| None).unwrap();
    assert_eq!(loaded.pkg.graphs[0].nodes[0].pos, [19.0, -19.0]);
}

/// Guards the grid snap size (review on #347): `graph.grid.size` sets the spacing every snapping command rounds to,
/// in the material graph and an FX-Map (`embedded_edit.rs` covers Function graphs), and refuses sizes outside 1..1024.
#[test]
fn the_grid_size_sets_what_snapping_rounds_to() {
    let mut session = new_session();
    assert_eq!(execute(&mut session, "graph.grid.size", &json!({})).unwrap(), json!({"size": 32}));
    assert_eq!(execute(&mut session, "graph.grid.size", &json!({"size": 10})).unwrap(), json!({"size": 10}));
    for size in [json!(0), json!(1025), json!(-4), json!(2.5), json!("16"), json!(null)] {
        assert!(execute(&mut session, "graph.grid.size", &json!({"size": size})).is_err(), "{size} is refused");
    }
    assert_eq!(session.grid_size, 10);

    let node =
        NodeId(execute(&mut session, "graph.node.add", &json!({"def": "uniform", "at": [19, -14], "snapToGrid": true})).unwrap()["id"].as_u64().unwrap());
    assert_eq!(session.graph().unwrap().node(node).unwrap().pos, [20.0, -10.0]);
    execute(&mut session, "graph.node.move", &json!({"ids": [node.0], "by": [7, 7], "snapToGrid": true})).unwrap();
    assert_eq!(session.graph().unwrap().node(node).unwrap().pos, [30.0, 0.0]);

    let owner = add(&mut session, "fx_map");
    let added =
        execute(&mut session, "graph.pattern.edit", &json!({"id": owner.0, "edit": {"action": "add", "kind": "markov2", "at": [26, 34], "snap": true}}))
            .unwrap();
    let Value::PatternGraph(pattern) = &session.graph().unwrap().node(owner).unwrap().params["pattern"] else { panic!("missing pattern") };
    let switch = pattern.nodes.iter().find(|node| Some(u64::from(node.id)) == added["id"].as_u64()).unwrap();
    assert_eq!(switch.position, [30.0, 30.0]);
}

#[test]
fn fx_map_starts_with_a_quadrant_and_grows_image_inputs_as_connected() {
    use materialcraft_engine::core::PatternNodeKind;

    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let source = add(&mut session, "uniform");
    execute(&mut session, "graph.node.param", &json!({"id": source.0, "param": "color", "value": [0.5, 0.5, 0.5, 1.0]})).unwrap();
    execute(&mut session, "graph.node.param", &json!({"id": source.0, "param": "color_mode", "value": false})).unwrap();
    let sixth = add(&mut session, "uniform");
    execute(&mut session, "graph.node.param", &json!({"id": sixth.0, "param": "color", "value": [0.75, 0.75, 0.75, 1.0]})).unwrap();
    execute(&mut session, "graph.node.param", &json!({"id": sixth.0, "param": "color_mode", "value": false})).unwrap();
    let owner = add(&mut session, "fx_map");
    let Value::PatternGraph(pattern) = &session.graph().unwrap().node(owner).unwrap().params["pattern"] else { panic!("missing default pattern") };

    assert_eq!(pattern.nodes.len(), 1);
    assert_eq!(pattern.nodes[0].kind, PatternNodeKind::Quadrant);
    assert_eq!(pattern.nodes[0].position, [0.0, 0.0]);
    assert_eq!(pattern.root, Some(pattern.nodes[0].id));
    assert_eq!(session.input_ports(owner), vec!["background", "pattern0"]);

    let fresh = read_sbs(&write_sbs(&session.pkg).unwrap(), "fresh_pattern.sbs", &|_| None).unwrap();

    assert!(fresh.warnings.is_empty(), "{:?}", fresh.warnings);

    let loaded_pattern = fresh.pkg.graphs[0].nodes.iter().find(|node| node.def == "fx_map").unwrap();
    let Value::PatternGraph(loaded_pattern) = &loaded_pattern.params["pattern"] else { panic!("missing saved root") };

    assert_eq!(loaded_pattern.nodes.len(), 1);
    assert_eq!(loaded_pattern.nodes[0].kind, PatternNodeKind::Quadrant);
    assert_eq!(loaded_pattern.root, Some(loaded_pattern.nodes[0].id));

    execute(&mut session, "graph.node.param", &json!({"id": owner.0, "param": "color_mode", "value": false})).unwrap();
    for index in 0..6 {
        let input = if index == 5 { sixth } else { source };
        execute(&mut session, "graph.connect", &json!({"from": input.0, "to": owner.0, "toPort": format!("pattern{index}")})).unwrap();

        assert_eq!(session.input_ports(owner).last(), Some(&format!("pattern{}", index + 1)));
    }

    let Value::PatternGraph(pattern) = &session.graph().unwrap().node(owner).unwrap().params["pattern"] else { panic!("missing pattern") };

    let mut pattern = (**pattern).clone();
    pattern.nodes[0].parameters.insert("patterntype".into(), Value::Int(1));
    pattern.nodes[0].parameters.insert("imageindex".into(), Value::Int(5));
    execute(&mut session, "graph.pattern.set", &json!({"id": owner.0, "pattern": pattern})).unwrap();
    session.cook();

    assert!(session.cooked.nodes[&owner].error.is_none(), "{:?}", session.cooked.nodes[&owner].error);
    assert!((session.cooked.image(owner, 0).unwrap().mean()[0] - 0.75).abs() < 1e-5);

    let bytes = write_sbs(&session.pkg).unwrap();

    assert!(std::str::from_utf8(&bytes).unwrap().contains("<identifier v=\"inputpattern:5\"/>"));

    let read = read_sbs(&bytes, "image_inputs.sbs", &|_| None).unwrap();

    assert!(read.warnings.is_empty(), "{:?}", read.warnings);

    let mut loaded = Session::new(read.pkg);
    loaded.graph_mut().unwrap().size = [4; 2];
    let loaded_owner = loaded.graph().unwrap().nodes.iter().find(|node| node.def == "fx_map").unwrap().id;

    assert_eq!(loaded.input_ports(loaded_owner), session.input_ports(owner));

    loaded.cook();

    assert!((loaded.cooked.image(loaded_owner, 0).unwrap().mean()[0] - 0.75).abs() < 1e-5);

    execute(&mut session, "graph.disconnect", &json!({"to": owner.0, "toPort": "pattern5"})).unwrap();

    assert_eq!(session.input_ports(owner).last().map(String::as_str), Some("pattern5"));
    assert!(session.undo().is_some());
    assert_eq!(session.input_ports(owner).last().map(String::as_str), Some("pattern6"));

    let before = session.pkg.clone();

    assert!(execute(&mut session, "graph.connect", &json!({"from": source.0, "to": owner.0, "toPort": "pattern999999999"})).is_err());
    assert_eq!(session.pkg, before);
}

#[test]
fn terminal_outputs_cook_and_round_trip_without_source_pins() {
    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    let source = add(&mut session, "uniform");
    execute(&mut session, "graph.node.param", &json!({"id": source.0, "param": "color", "value": [0.5, 0.5, 0.5, 1.0]})).unwrap();
    let output = add(&mut session, "output");
    execute(&mut session, "graph.connect", &json!({"from": source.0, "to": output.0})).unwrap();

    assert_eq!(session.input_ports(output), vec!["input"]);
    assert!(session.output_ports(output).is_empty());

    let before = session.pkg.clone();

    assert!(execute(&mut session, "graph.connect", &json!({"from": output.0, "to": source.0})).is_err());
    assert_eq!(session.pkg, before);

    let read = read_sbs(&write_sbs(&session.pkg).unwrap(), "terminal_output.sbs", &|_| None).unwrap();

    assert!(read.warnings.is_empty(), "{:?}", read.warnings);

    let mut loaded = Session::new(read.pkg);
    loaded.graph_mut().unwrap().size = [4; 2];
    loaded.cook();
    let output = loaded.graph().unwrap().nodes.iter().find(|node| node.def == "output").unwrap().id;

    assert!(loaded.output_ports(output).is_empty());
    assert!(loaded.cooked.nodes[&output].error.is_none());
    assert!((loaded.cooked.image(output, 0).unwrap().mean()[0] - 0.5).abs() < 1e-5);
    execute(&mut loaded, "view.2d", &json!({"node": output.0})).unwrap();

    assert_eq!(loaded.view2d_image().unwrap().0, output);
}

#[test]
fn processors_sample_dynamic_image_inputs_after_sbs_round_trip() {
    use materialcraft_engine::core::FunctionGraph;

    for definition in ["pixel_processor", "value_processor"] {
        let mut session = new_session();
        session.graph_mut().unwrap().format = materialcraft_engine::core::OutputFormat::F32;
        session.graph_mut().unwrap().size = [4; 2];
        let source = add(&mut session, "uniform");
        execute(&mut session, "graph.node.param", &json!({"id": source.0, "param": "color", "value": [0.5, 0.5, 0.5, 1.0]})).unwrap();
        let processor = add(&mut session, definition);
        for index in 0..6 {
            execute(&mut session, "graph.connect", &json!({"from": source.0, "to": processor.0, "toPort": format!("input{index}")})).unwrap();

            assert_eq!(session.input_ports(processor).last(), Some(&format!("input{}", index + 1)));
        }

        let mut function = FunctionGraph::default();
        let position = function.add_constant(Value::Float2([0.5, 0.5]));
        function.output = Some(function.add("samplelum", &[position], Some(Value::Int2([5, 1]))));
        execute(&mut session, "graph.node.param", &json!({"id": processor.0, "param": "function", "value": Value::Function(Box::new(function))})).unwrap();
        let bytes = write_sbs(&session.pkg).unwrap();

        assert!(std::str::from_utf8(&bytes).unwrap().contains("<identifier v=\"input:5\"/>"));

        let read = read_sbs(&bytes, "processor_images.sbs", &|_| None).unwrap();

        assert!(read.warnings.is_empty(), "{:?}", read.warnings);

        let mut loaded = Session::new(read.pkg);
        loaded.graph_mut().unwrap().size = [4; 2];
        loaded.cook();
        let processor = loaded.graph().unwrap().nodes.iter().find(|node| node.def == definition).unwrap().id;

        assert_eq!(loaded.input_ports(processor).last().map(String::as_str), Some("input6"));
        assert!(loaded.cooked.nodes[&processor].error.is_none(), "{:?}", loaded.cooked.nodes[&processor].error);

        if definition == "value_processor" {
            assert_eq!(loaded.cooked.value(processor, 0), Some(&Value::Float(0.5)));
        } else {
            assert!((loaded.cooked.image(processor, 0).unwrap().mean()[0] - 0.5).abs() < 1e-5);
        }
    }
}

#[test]
fn background_pins_preserve_connected_images_through_sbs() {
    let mut session = new_session();
    session.graph_mut().unwrap().size = [4; 2];
    for definition in ["text", "svg"] {
        let source = add(&mut session, "uniform");
        execute(&mut session, "graph.node.param", &json!({"id": source.0, "param": "color", "value": [0.5, 0.5, 0.5, 1.0]})).unwrap();
        execute(&mut session, "graph.node.param", &json!({"id": source.0, "param": "color_mode", "value": definition == "svg"})).unwrap();
        let target = add(&mut session, definition);
        if definition == "text" {
            execute(&mut session, "graph.node.param", &json!({"id": target.0, "param": "text", "value": ""})).unwrap();
        }
        execute(&mut session, "graph.connect", &json!({"from": source.0, "to": target.0, "toPort": "background"})).unwrap();
    }

    let read = read_sbs(&write_sbs(&session.pkg).unwrap(), "backgrounds.sbs", &|_| None).unwrap();

    assert!(read.warnings.is_empty(), "{:?}", read.warnings);

    let mut loaded = Session::new(read.pkg);
    loaded.graph_mut().unwrap().size = [4; 2];
    loaded.cook();
    for node in loaded.graph().unwrap().nodes.iter().filter(|node| matches!(node.def.as_str(), "text" | "svg")) {
        let image = loaded.cooked.image(node.id, 0).unwrap();

        assert_eq!(loaded.input_ports(node.id), vec!["background"]);
        assert_eq!(image.is_gray(), node.def == "text");
        assert!((image.mean()[0] - 0.5).abs() < 1e-5);
        assert!(loaded.cooked.nodes[&node.id].error.is_none());
    }
}

/// Guards the duplicate offset against a wide grid (review on #347): with a 128 grid, a 32 or 40 offset snapped back
/// onto the source, so the duplicate covered it. Material graphs and FX-Maps both step at least one grid cell.
#[test]
fn a_duplicate_snapped_to_a_wide_grid_does_not_cover_its_source() {
    let mut session = new_session();
    execute(&mut session, "graph.grid.size", &json!({"size": 128})).unwrap();
    let node = NodeId(execute(&mut session, "graph.node.add", &json!({"def": "uniform", "at": [0, 0]})).unwrap()["id"].as_u64().unwrap());
    let duplicated = execute(&mut session, "edit.duplicate", &json!({"ids": [node.0], "snapToGrid": true})).unwrap();
    let copy = NodeId(duplicated["ids"][0].as_u64().unwrap());
    assert_eq!(session.graph().unwrap().node(copy).unwrap().pos, [128.0, 128.0]);

    let mut pattern = materialcraft_engine::core::PatternGraph::with_root(materialcraft_engine::core::PatternNodeKind::Quadrant);
    let source = pattern.nodes[0].id;
    pattern.nodes[0].position = [0.0, 0.0];
    let (mut selection, mut clipboard) = (vec![source], Vec::new());
    materialcraft_engine::graph_edit::run(&mut pattern, &mut selection, &mut clipboard, "edit.duplicate", [0.0; 2], Some(128)).unwrap();
    let copy = pattern.nodes.iter().find(|node| node.id == selection[0]).unwrap();
    assert_eq!(copy.position, [128.0, 128.0]);
}

#[test]
fn value_input_settings_drive_the_default_and_survive_a_native_save() {
    let mut session = new_session();
    let id = add(&mut session, "input_value");
    let set = |s: &mut Session, key: &str, value: serde_json::Value| {
        execute(s, "graph.node.input_setting", &json!({"id": id.0,"setting":key,"value":value})).unwrap();
    };
    set(&mut session, "editor", json!("angle"));
    set(&mut session, "max", json!(0.25));
    execute(&mut session, "graph.node.param", &json!({"id":id.0,"param":"default","value":0.41357})).unwrap();
    set(&mut session, "clamp", json!(true));
    set(&mut session, "visibleIf", json!("show_angle"));
    let data = write_sbs(&session.pkg).unwrap();
    let restored = read_sbs(&data, "settings.sbs", &|_| None).unwrap().pkg;
    let input = restored.graphs[0].nodes.iter().find(|n| n.def == "input_value").unwrap();
    let settings = input.port_metadata.as_ref().unwrap();
    let default = input.params.get("default").unwrap();
    let widget = settings.widget.as_ref().unwrap();
    let param = widget.parameter("value", default).unwrap();

    assert_eq!(settings.visible_if, "show_angle");
    assert_eq!(param.editor(), materialcraft_engine::core::ParameterEditor::Angle);
    assert_eq!(default.as_f32(), Some(param.max));
    assert!(param.clamp);
    assert!(widget.options.iter().any(|(key, val)| key == "default" && val.parse::<f32>().ok() == default.as_f32()));
}

#[test]
fn removing_the_selected_integer_choice_selects_a_surviving_stored_value() {
    let mut session = new_session();
    let id = add(&mut session, "input_value");
    execute(&mut session, "graph.node.param", &json!({"id":id.0, "param":"default", "value":{"t":"int","v":40}})).unwrap();
    let choices =
        |s: &mut Session, setting: &str, value: serde_json::Value| execute(s, "graph.node.input_setting", &json!({"id":id.0,"setting":setting,"value":value}));
    choices(&mut session, "editor", json!("dropdownlist")).unwrap();
    choices(&mut session, "choices", json!([[10, "Fast"], [40, "Fine"]])).unwrap();
    execute(&mut session, "graph.node.param", &json!({"id":id.0, "param":"default", "value":40})).unwrap();
    choices(&mut session, "choices", json!([[-7, "Custom"], [10, "Fast"]])).unwrap();

    assert!(choices(&mut session, "choices", json!([])).is_err());
    assert!(execute(&mut session, "graph.node.param", &json!({"id":id.0,"param":"default","value":40})).is_err());
    let data = write_sbs(&session.pkg).unwrap();
    let loaded = read_sbs(&data, "choices.sbs", &|_| None).unwrap().pkg;
    let node = loaded.graphs[0].nodes.iter().find(|n| n.def == "input_value").unwrap();

    assert_eq!(node.params["default"], Value::Int(-7));
    let widget = node.port_metadata.as_ref().unwrap().widget.as_ref().unwrap();

    assert!(widget.options.iter().any(|(key, val)| key == "parameters" && val == "0;-7;Custom;10;Fast"));
}

#[test]
fn range_edits_are_atomic_and_clamps_apply_to_automation_and_instances() {
    let mut session = new_session();
    let id = add(&mut session, "input_value");
    let before = session.graph().unwrap().node(id).unwrap().clone();
    for (key, value) in [("min", 2), ("max", -1)] {
        assert!(execute(&mut session, "graph.node.input_setting", &json!({"id":id.0,"setting":key,"value":value})).is_err());
        assert_eq!(session.graph().unwrap().node(id).unwrap(), &before);
    }
    execute(&mut session, "graph.exposed.add", &json!({"id":"span","default":0.0,"min":-7,"max":42,"clamp":true})).unwrap();
    execute(&mut session, "graph.node.param", &json!({"id":id.0,"param":"identifier","value":"span"})).unwrap();
    execute(&mut session, "graph.node.param", &json!({"id":id.0,"param":"default","value":100})).unwrap();

    assert_eq!(session.graph().unwrap().node(id).unwrap().params["default"], Value::Float(42.0));
    execute(&mut session, "graph.node.input_setting", &json!({"id":id.0,"setting":"min","value":16})).unwrap();

    assert_eq!(session.graph().unwrap().node(id).unwrap().port_metadata.as_ref().unwrap().widget.as_ref().unwrap().range(), (16.0, 42.0));
    let source = session.graph().unwrap().name.clone();
    execute(&mut session, "graph.exposed.add", &json!({"id":"gain","default":{"t":"float2","v":[0.25,0.75]},"min":0,"max":1,"clamp":true})).unwrap();
    execute(&mut session, "graph.exposed.set", &json!({"id":"gain","value":[2.5,-0.5]})).unwrap();

    assert_eq!(session.graph().unwrap().inputs["gain"], Value::Float2([1.0, 0.0]));
    add(&mut session, "output");
    let document = session.document_id;
    execute(&mut session, "file.new", &json!({"name":"Parent","document":document})).unwrap();
    let instance = execute(&mut session, "graph.instance.add", &json!({"document":document,"graph":source})).unwrap()["id"].as_u64().unwrap();
    execute(&mut session, "graph.node.param", &json!({"id":instance,"param":"gain","value":[-1,0.5]})).unwrap();

    assert_eq!(session.graph().unwrap().node(NodeId(instance)).unwrap().params["gain"], Value::Float2([0.0, 0.5]));
}

#[test]
fn output_edits_keep_order_visibility_and_the_primary_preview_usage_in_sync() {
    let mut session = new_session();
    let id = add(&mut session, "output");
    let rows = json!([{"name":"height","components":"R","colorSpace":"raw"},{"name":"custom&packed","components":"GB"}]);
    execute(&mut session, "graph.node.output_settings", &json!({"id":id.0,"usages":rows,"visibleIf":"gate"})).unwrap();
    let live = session.graph().unwrap().node(id).unwrap();

    assert_eq!(materialcraft_engine::eval::output_usage(live), "height");
    let restored = read_sbs(&write_sbs(&session.pkg).unwrap(), "output.sbs", &|_| None).unwrap().pkg;
    let metadata = restored.graphs[0]
        .nodes
        .iter()
        .find(|n| n.def == "output" && n.port_metadata.as_ref().is_some_and(|m| m.visible_if == "gate"))
        .unwrap()
        .port_metadata
        .as_ref()
        .unwrap();

    assert_eq!(metadata.usages[1].name, "custom&packed");
    assert_eq!(metadata.usages[1].components.as_deref(), Some("GB"));
    assert_eq!(metadata.usages[0].color_space.as_deref(), Some("raw"));

    session.finish_edit();
    execute(&mut session, "graph.node.output_settings", &json!({"id":id.0,"usages":[]})).unwrap();

    assert!(session.graph().unwrap().node(id).unwrap().usage_bindings().is_empty());
    assert!(!session.graph().unwrap().node(id).unwrap().params.contains_key("usage_color_space"));
    execute(&mut session, "edit.undo", &json!({})).unwrap();

    assert_eq!(session.graph().unwrap().node(id).unwrap().port_metadata.as_ref().unwrap().usages, metadata.usages);
}

#[test]
fn curve_mode_and_channel_edits_survive_sbs_and_cook_in_channel_order() {
    use materialcraft_engine::core::{Curve, CurvePoint};
    let mut s = new_session();
    execute(&mut s, "graph.size", &json!({"width":16})).unwrap();
    let id = add(&mut s, "curve");
    let ramp = s.cook().image(id, 0).unwrap();

    assert!(ramp.is_gray());
    let first = ramp.get_gray(0, 0, false);
    let last = ramp.get_gray(15, 0, false);

    assert!(first > 0.0 && first < 0.04 && last > 0.96 && last < 1.0);
    assert_eq!(first, ramp.get_gray(0, 15, false));
    let input = add(&mut s, "uniform");
    execute(&mut s, "graph.connect", &json!({"from":input.0,"to":id.0})).unwrap();

    assert_eq!(s.graph().unwrap().node(id).unwrap().params["expose"], Value::Bool(false));
    for (key, ends) in [("curve", [1., 0.]), ("curve_red", [0.25; 2]), ("curve_alpha", [0.125; 2])] {
        let value = Value::Curve(Curve { points: vec![CurvePoint::new(0., ends[0]), CurvePoint::new(1., ends[1])] });
        execute(&mut s, "graph.node.param", &json!({"id":id.0,"param":key,"value":value})).unwrap();
    }
    let bytes = write_sbs(&s.pkg).unwrap();
    let xml = std::str::from_utf8(&bytes).unwrap();
    for key in ["curvered", "curvealpha", "exposecurve"] {
        assert!(xml.contains(key));
    }
    let mut s = Session::new(read_sbs(&bytes, "curve.sbs", &|_| None).unwrap().pkg);
    let id = s.graph().unwrap().nodes.iter().find(|n| n.def == "curve").unwrap().id;
    let pixel = s.cook().image(id, 0).unwrap().get(0, 0, false);

    assert!((pixel[0] - 0.75).abs() < 0.01 && (pixel[3] - 0.125).abs() < 0.01, "{pixel:?}");
}

#[test]
fn pattern_auto_level_scales_global_opacity_from_the_cooked_luminance() {
    let mut session = new_session();
    execute(&mut session, "graph.size", &json!({"width":16})).unwrap();
    let id = add(&mut session, "fx_map");
    execute(&mut session, "graph.node.param", &json!({"id":id.0,"param":"background","value":[1.0,0.0,0.0,1.0]})).unwrap();
    execute(&mut session, "graph.node.param", &json!({"id":id.0,"param":"opacity","value":0.5})).unwrap();
    session.finish_edit();
    let result = execute(&mut session, "graph.node.fx_map.auto_level", &json!({"id":id.0})).unwrap();

    assert!((result["opacity"].as_f64().unwrap() - 128.0 / 54.0).abs() < 1e-5);
    execute(&mut session, "edit.undo", &json!({})).unwrap();

    assert_eq!(session.graph().unwrap().node(id).unwrap().params["opacity"], Value::Float(0.5));
}

#[test]
fn fresh_port_usages_stay_empty_until_assigned() {
    let mut session = new_session();
    for def in ["input_color", "input_grayscale", "input_value", "output"] {
        let id = add(&mut session, def);
        execute(&mut session, "graph.node.param", &json!({"id":id.0, "param":"identifier", "value":def})).unwrap();

        assert!(session.graph().unwrap().node(id).unwrap().usage_bindings().is_empty());
    }
    let sbs = write_sbs(&session.pkg).unwrap();

    assert!(!std::str::from_utf8(&sbs).unwrap().contains("<usages>"));
    let reopened = read_sbs(&sbs, "fresh.sbs", &|_| None).unwrap().pkg;
    for def in ["input_color", "input_grayscale", "input_value", "output"] {
        let node = reopened.graphs[0].nodes.iter().find(|node| node.def == def).unwrap();

        assert!(node.usage_bindings().is_empty());
    }
}

#[test]
fn portal_links_and_ordered_port_metadata_survive_sbs_and_normal_rewiring() {
    let mut session = new_session();
    let source = add(&mut session, "dot");
    let receiver = add(&mut session, "dot");
    execute(&mut session, "graph.node.portal", &json!({"id":source.0,"name":"left & right"})).unwrap();
    execute(&mut session, "graph.node.portal", &json!({"id":receiver.0,"source":source.0})).unwrap();

    assert_eq!(session.graph().unwrap().input_of(receiver, "input").unwrap().from, source);
    assert!(execute(&mut session, "graph.node.portal", &json!({"id":source.0,"source":source.0})).is_err());
    let metadata = json!([{"type":"string","key":"review","value":"A & B"},{"type":"url","key":"swatch","value":"Resources/Swatch"}]);
    let port = add(&mut session, "output");
    execute(&mut session, "graph.node.port_settings", &json!({"id":port.0,"metadata":metadata})).unwrap();
    let input = add(&mut session, "input_color");
    execute(
        &mut session,
        "graph.node.port_settings",
        &json!({"id":input.0,"metadata":metadata,"usages":[{"name":"height","components":"R"}],"visibleIf":"true"}),
    )
    .unwrap();
    let output_xml = write_sbs(&session.pkg).unwrap();
    let xml = std::str::from_utf8(&output_xml).unwrap();

    assert!(xml.contains("<displayType v=\"1\"/>") && xml.contains("<userId v=\"left &amp; right\"/>"));
    assert!(xml.contains("pkg:///Resources/Swatch?dependency="));
    let loaded = read_sbs(&output_xml, "ports.sbs", &|_| None).unwrap().pkg;
    let graph = &loaded.graphs[0];
    let dest = graph.nodes.iter().find(|n| n.portal.as_deref().is_some_and(|p| p.linked)).unwrap();
    let src = graph.node(graph.input_of(dest.id, "input").unwrap().from).unwrap();

    assert_eq!(src.portal.as_deref().unwrap().name, "left & right");
    for n in
        graph.nodes.iter().filter(|n| matches!(n.def.as_str(), "output" | "input_color") && n.port_metadata.as_deref().is_some_and(|m| !m.entries.is_empty()))
    {
        let entries = &n.port_metadata.as_ref().unwrap().entries;

        assert_eq!(entries[0].value, "A & B");
        assert_eq!(entries[1].value, "Resources/Swatch");
        assert!(entries[1].package.is_empty());
    }
    assert_eq!(graph.nodes.iter().filter(|n| n.port_metadata.as_deref().is_some_and(|m| m.entries.len() == 2)).count(), 2);
    session.graph_mut().unwrap().connect(source, "output", receiver, "input").unwrap();

    assert!(!session.graph().unwrap().node(receiver).unwrap().portal.as_deref().unwrap().linked);
}

#[test]
fn function_portal_keeps_the_source_name_and_the_receiving_connection_style() {
    let mut session = new_session();
    execute(&mut session, "file.new", &json!({"kind":"function","name":"Portals"})).unwrap();
    let edit = |s: &mut Session, edit| execute(s, "graph.function.edit", &json!({"target":{"kind":"graph"},"edit":edit}));
    let source = edit(&mut session, json!({"action":"add","operation":"passthrough","at":[0,0]})).unwrap()["id"].as_u64().unwrap();
    let receiver = edit(&mut session, json!({"action":"add","operation":"passthrough","at":[100,0]})).unwrap()["id"].as_u64().unwrap();
    edit(&mut session, json!({"action":"portalName","id":source,"name":"feed"})).unwrap();
    edit(&mut session, json!({"action":"portalInput","id":receiver,"source":source})).unwrap();
    let xml = write_sbs(&session.pkg).unwrap();
    let loaded = read_sbs(&xml, "function.sbs", &|_| None).unwrap().pkg;
    let graph = loaded.graphs.iter().find_map(|g| g.function.as_ref()).unwrap();
    let target = graph.nodes.iter().find(|n| n.portal.as_deref().is_some_and(|p| p.linked)).unwrap();

    assert_eq!(graph.node(target.inputs[0].unwrap()).unwrap().portal.as_deref().unwrap().name, "feed");
    edit(&mut session, json!({"action":"portalInput","id":receiver,"source":null})).unwrap();

    assert!(session.graph().unwrap().function.as_ref().unwrap().node(receiver as u32).unwrap().inputs[0].is_none());
}

#[test]
fn editing_metadata_preserves_an_implicit_legacy_output_usage() {
    let mut session = new_session();
    let id = add(&mut session, "output");
    let legacy = session.graph_mut().unwrap().node_mut(id).unwrap();
    legacy.port_metadata = None;
    legacy.params.remove("usage");
    let original = legacy.usage_bindings();

    assert_eq!(original[0].name, "baseColor");

    execute(&mut session, "graph.node.port_settings", &json!({"id":id.0, "visibleIf":"true"})).unwrap();

    assert_eq!(session.graph().unwrap().node(id).unwrap().usage_bindings(), original);
    let saved = read_sbs(&write_sbs(&session.pkg).unwrap(), "legacy.sbs", &|_| None).unwrap().pkg;
    let output = saved.graphs[0].nodes.iter().find(|node| node.def == "output").unwrap();

    assert_eq!(output.usage_bindings(), original);
}

#[test]
fn move_uses_explicit_targets_without_a_selection() {
    let mut session = new_session();
    let node = add(&mut session, "uniform");
    let other = add(&mut session, "uniform");
    let other_position = session.graph().unwrap().node(other).unwrap().pos;
    execute(&mut session, "edit.selectNone", &json!({})).unwrap();
    assert!(session.selection.is_empty());
    execute(&mut session, "graph.node.move", &json!({"ids": [node.0], "to": [19, -19]})).unwrap();
    assert_eq!(session.graph().unwrap().node(node).unwrap().pos, [19.0, -19.0]);
    assert_eq!(session.graph().unwrap().node(other).unwrap().pos, other_position);
    assert!(session.selection.is_empty());
    assert!(execute(&mut session, "graph.node.move", &json!({"by": [5, 5]})).is_err());
    assert_eq!(session.graph().unwrap().node(node).unwrap().pos, [19.0, -19.0]);
}

#[test]
fn move_rejects_bad_targets_without_falling_back_to_the_selection() {
    let mut session = new_session();
    let node = add(&mut session, "uniform");
    let other = add(&mut session, "uniform");
    assert_eq!(session.selection, [other]);
    let original = write_sbs(&session.pkg).unwrap();
    for ids in [json!([]), json!("bad"), json!([node.0, -1]), json!([node.0, "second"]), json!([node.0, u64::MAX])] {
        assert!(execute(&mut session, "graph.node.move", &json!({"ids": ids, "by": [64, 96]})).is_err(), "{ids}");
        assert_eq!(session.selection, [other]);
        assert_eq!(write_sbs(&session.pkg).unwrap(), original);
    }
    execute(&mut session, "graph.node.move", &json!({"to": [21, 63]})).unwrap();
    assert_eq!(session.graph().unwrap().node(other).unwrap().pos, [21.0, 63.0]);
}

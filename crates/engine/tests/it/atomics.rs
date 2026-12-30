use materialcraft_engine::{
    Session, atomic_sample,
    core::{FunctionGraph, Graph, Package, Resource, ResourceBytes, Value, ValueType},
    execute,
    formats::sbs::{read_sbs, write_sbs},
};
use serde_json::json;

#[test]
fn selecting_any_explicitly_assigns_an_empty_input_usage() {
    use materialcraft_engine::core::ComponentUsage;

    let xml = br#"<package><content><graph><identifier v="Images"/><paraminputs><paraminput>
        <identifier v="map"/><uid v="3"/><type v="1"/></paraminput></paraminputs><compNodes><compNode><uid v="4"/>
        <compImplementation><compInputBridge><entry v="3"/></compInputBridge></compImplementation></compNode></compNodes></graph></content></package>"#;
    let mut session = Session::new(read_sbs(xml, "unassigned.sbs", &|_| None).unwrap().pkg);
    let id = session.graph().unwrap().nodes[0].id;
    let assign = json!({"id": id.0, "param": "usage", "value": ComponentUsage::ANY_INDEX});
    execute(&mut session, "graph.node.param", &assign).unwrap();
    let saved = read_sbs(&write_sbs(&session.pkg).unwrap(), "assigned.sbs", &|_| None).unwrap().pkg;

    assert_eq!(saved.graphs[0].nodes[0].port_metadata.as_ref().unwrap().usages[0].name, ComponentUsage::ANY.id);
}

#[test]
fn fresh_input_values_keep_their_default_without_changing_legacy_zeroes() {
    let mut session = materialcraft_engine::new_session();
    session.graph_mut().unwrap().add_node("input_value", [0.0; 2]);
    execute(&mut session, "graph.node.add", &json!({"def": "input_value"})).unwrap();
    execute(&mut session, "graph.node.add", &json!({"def": "input_value", "params": {"default": 0.0}})).unwrap();
    let loaded = read_sbs(&write_sbs(&session.pkg).unwrap(), "values.sbs", &|_| None).unwrap();
    let defaults: Vec<_> = loaded.pkg.graphs[0].nodes.iter().filter(|node| node.def == "input_value").map(|node| &node.params["default"]).collect();

    assert_eq!(defaults, [&Value::Float(0.0), &Value::Float(1.0), &Value::Float(0.0)]);
}

#[test]
fn new_processors_start_with_empty_functions_and_preserve_them_in_sbs() {
    use materialcraft_engine::{FunctionGraphTarget, core::NodeId};

    for definition in ["pixel_processor", "value_processor"] {
        let mut session = materialcraft_engine::new_session();
        let node = NodeId(execute(&mut session, "graph.node.add", &json!({"def": definition})).unwrap()["id"].as_u64().unwrap());
        let target = FunctionGraphTarget::Parameter { node, parameter: "function".into() };

        assert_eq!(target.current(&session).unwrap(), &FunctionGraph::default(), "{definition}");
        session.graph_mut().unwrap().size = [4; 2];
        session.cook();
        assert_eq!(session.cooked.nodes[&node].error.as_deref(), Some("function has no result node"), "{definition}");

        let loaded = read_sbs(&write_sbs(&session.pkg).unwrap(), "empty_processors.sbs", &|_| None).unwrap();
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        let session = Session::new(loaded.pkg);
        let node = session.graph().unwrap().nodes[0].id;
        let target = FunctionGraphTarget::Parameter { node, parameter: "function".into() };
        assert_eq!(target.current(&session).unwrap(), &FunctionGraph::default(), "{definition}");
    }
}

#[test]
fn new_fx_map_starts_with_a_quadrant_output() {
    use materialcraft_engine::core::{NodeId, PatternGraph, PatternNodeKind};

    let mut session = materialcraft_engine::new_session();
    let node = NodeId(execute(&mut session, "graph.node.add", &json!({"def": "fx_map"})).unwrap()["id"].as_u64().unwrap());

    assert_eq!(
        session.graph().unwrap().node(node).unwrap().params.get("pattern"),
        Some(&Value::PatternGraph(Box::new(PatternGraph::with_root(PatternNodeKind::Quadrant))))
    );
}

#[test]
fn atomic_sample_round_trips_through_native_fields_and_cooks_identically() {
    let mut original = Session::new(atomic_sample().unwrap());
    original.graph_mut().unwrap().size = [6; 2];
    original.cook();
    for result in original.cooked.nodes.values() {
        assert!(result.error.is_none(), "{:?}", result.error);
    }
    let bytes = write_sbs(&original.pkg).unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    for required in ["<paramsGraph>", "<paramNodes>", "<inputValues>", "<compInputBridge>", "<compOutputBridge>"] {
        assert!(text.contains(required), "missing {required}");
    }
    for forbidden in ["materialcraft-package", "materialcraft://", "<compInstance>"] {
        assert!(!text.contains(forbidden));
    }
    let read = read_sbs(&bytes, "atomic_sample.sbs", &|_| None).unwrap();

    assert!(read.warnings.is_empty(), "{:?}", read.warnings);

    let mut loaded = Session::new(read.pkg);
    loaded.graph_mut().unwrap().size = [6; 2];
    loaded.cook();

    assert_eq!(original.graph().unwrap().connections.len(), loaded.graph().unwrap().connections.len());

    for (before, after) in original.graph().unwrap().nodes.iter().zip(&loaded.graph().unwrap().nodes) {
        assert_eq!(before.def, after.def);

        let result = &loaded.cooked.nodes[&after.id];

        assert!(result.error.is_none(), "{}: {:?}", after.def, result.error);

        match (original.cooked.image(before.id, 0), loaded.cooked.image(after.id, 0)) {
            (Some(before), Some(after)) => {
                assert_eq!((before.width(), before.height(), before.kind()), (after.width(), after.height(), after.kind()));

                let error = before.data().iter().zip(after.data()).map(|(a, b)| (a - b).abs()).fold(0.0_f32, f32::max);

                assert!(error < 1e-5, "pixel error {error}");
            }
            (None, None) => assert_eq!(original.cooked.value(before.id, 0), loaded.cooked.value(after.id, 0)),
            _ => panic!("output kind changed for {}", before.def),
        }
    }
}

#[test]
fn every_catalog_entry_has_a_native_sbs_representation() {
    let mut package = Package::new("Primitives");
    let mut graph = Graph::new("Primitives");
    for definition in materialcraft_engine::nodes::catalog() {
        graph.add_node(definition.id, [0.0, graph.nodes.len() as f32 * 180.0]);
    }
    package.graphs.push(graph);
    let bytes = write_sbs(&package).unwrap();
    let loaded = read_sbs(&bytes, "primitives.sbs", &|_| None).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.pkg.graphs[0].nodes.len(), 29);
    for (before, after) in package.graphs[0].nodes.iter().zip(&loaded.pkg.graphs[0].nodes) {
        assert_eq!(before.def, after.def);
    }
}

#[test]
fn native_value_types_survive_processors_and_sbs() {
    let mut package = Package::new("Values");
    let mut graph = Graph::new("Values");
    let values = [
        Value::Int(16_777_217),
        Value::Int2([i32::MIN, i32::MAX]),
        Value::Int3([1, 2, 3]),
        Value::Int4([4, 3, 2, 1]),
        Value::Float(0.25),
        Value::Float2([0.25; 2]),
        Value::Float3([0.25; 3]),
        Value::Float4([0.25; 4]),
        Value::Bool(true),
        Value::Text("sample & <value>".into()),
    ];
    for value in &values {
        let node = graph.add_node("value_processor", [0.0; 2]);
        graph.node_mut(node).unwrap().params.insert("function".into(), Value::Function(Box::new(FunctionGraph::constant(value.clone()))));
    }
    package.graphs.push(graph);
    let read = read_sbs(&write_sbs(&package).unwrap(), "values.sbs", &|_| None).unwrap();
    assert!(read.warnings.is_empty(), "{:?}", read.warnings);
    let mut session = Session::new(read.pkg);
    session.graph_mut().unwrap().size = [4; 2];
    session.cook();
    for (node, authored) in session.graph().unwrap().nodes.iter().zip(values) {
        let Some(Value::Function(function)) = node.params.get("function") else { panic!("missing value function") };
        let constant = function.node(function.output.unwrap()).unwrap();
        assert_eq!(constant.value.as_ref(), Some(&authored));
        let expected = match authored {
            Value::Int(16_777_217) => Value::Int(16_777_216),
            Value::Int2([i32::MIN, i32::MAX]) => Value::Int2([i32::MIN, i32::MIN]),
            value => value,
        };
        assert_eq!(session.cooked.value(node.id, 0), Some(&expected), "{:?}", session.cooked.nodes[&node.id].error);
    }
}

#[test]
fn value_wiring_checks_types_and_edits_undo() {
    let mut session = Session::new(atomic_sample().unwrap());
    let graph = session.graph().unwrap();
    let input = graph.nodes.iter().find(|node| node.def == "input_value").unwrap().id;
    let processor = graph.nodes.iter().find(|node| node.def == "value_processor").unwrap().id;
    let blur = graph.nodes.iter().find(|node| node.def == "blur").unwrap().id;
    assert!(execute(&mut session, "graph.connect", &json!({"from": input.0, "to": blur.0})).is_err());
    execute(&mut session, "graph.node.value_input", &json!({"id": processor.0, "name": "integer", "type": "Integer"})).unwrap();
    assert!(execute(&mut session, "graph.connect", &json!({"from": input.0, "to": processor.0, "toPort": "integer"})).is_err());
    assert_eq!(session.graph().unwrap().node(processor).unwrap().input_values.get("integer"), Some(&ValueType::Integer));
    execute(&mut session, "edit.undo", &json!({})).unwrap();
    assert!(!session.graph().unwrap().node(processor).unwrap().input_values.contains_key("integer"));
}

#[test]
fn svg_resource_is_embedded_and_rendered_after_reopening() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle cx="16" cy="16" r="8" fill="red"/></svg>"#;
    let mut package = Package::new("Vector");
    package.resources.push(Resource::new("circle", "circle.svg", ResourceBytes::new(svg.to_vec())));
    let mut graph = Graph::new("Vector");
    graph.size = [5, 5];
    let node = graph.add_node("svg", [0.0; 2]);
    graph.node_mut(node).unwrap().params.insert("resource".into(), Value::Text("circle".into()));
    package.graphs.push(graph);
    let read = read_sbs(&write_sbs(&package).unwrap(), "vector.sbs", &|_| None).unwrap();
    assert!(read.warnings.is_empty(), "{:?}", read.warnings);
    assert_eq!(read.pkg.resources[0].bytes.as_slice(), svg);
    let mut session = Session::new(read.pkg);
    session.cook();
    let node = session.graph().unwrap().nodes[0].id;
    assert!(session.cooked.nodes[&node].error.is_none());
    let image = session.cooked.image(node, 0).unwrap();
    assert!(image.get(16, 16, false)[0] > 0.99);
    assert_eq!(image.get(0, 0, false)[3], 0.0);
}

#[test]
fn exposed_parameter_binding_remains_live_after_saving() {
    let mut session = Session::new(atomic_sample().unwrap());
    let blur = session.graph().unwrap().nodes.iter().find(|node| node.def == "blur").unwrap().id;
    execute(&mut session, "graph.exposed.add", &json!({"id": "radius", "bind": {"node": blur.0, "param": "intensity"}})).unwrap();

    // At the 32-pixel preview, strength 4 covers only the center texel
    execute(&mut session, "graph.exposed.set", &json!({"id": "radius", "value": 8.0})).unwrap();
    let bytes = write_sbs(&session.pkg).unwrap();
    let loaded = read_sbs(&bytes, "exposed.sbs", &|_| None).unwrap();

    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);

    let mut loaded = Session::new(loaded.pkg);
    loaded.graph_mut().unwrap().size = [5; 2];
    loaded.cook();
    let before = loaded.cooked.image(blur, 0).unwrap().data().to_vec();
    execute(&mut loaded, "graph.exposed.set", &json!({"id": "radius", "value": 0.0})).unwrap();
    loaded.cook();

    assert_ne!(before.as_slice(), loaded.cooked.image(blur, 0).unwrap().data());
}

#[test]
fn levels_preserve_independent_rgba_parameters_in_sbs() {
    let mut session = Session::new(atomic_sample().unwrap());
    let input =
        execute(&mut session, "graph.node.add", &json!({"def": "uniform", "params": {"color": {"t": "color", "v": [0.5, 0.5, 0.5, 0.5]}}})).unwrap()["id"]
            .as_u64()
            .unwrap();
    let levels =
        execute(&mut session, "graph.node.add", &json!({"def": "levels", "connectFrom": {"node": input}, "params": {"out_high": [1.0, 0.8, 0.6, 0.4]}}))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
    let loaded = read_sbs(&write_sbs(&session.pkg).unwrap(), "levels.sbs", &|_| None).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let mut session = Session::new(loaded.pkg);
    session.graph_mut().unwrap().size = [4; 2];
    session.cook();
    let pixel = session.cooked.image(materialcraft_engine::core::NodeId(levels), 0).unwrap().get(0, 0, false);
    for (actual, expected) in pixel.into_iter().zip([0.5, 0.4, 0.3, 0.2]) {
        assert!((actual - expected).abs() < 1e-5, "{pixel:?}");
    }
}

#[test]
fn selected_node_graph_is_resolved_without_changing_the_document() {
    let mut session = materialcraft_engine::new_session();
    assert!(execute(&mut session, "graph.node.edit", &json!({})).is_err());
    for (definition, kind, parameter) in
        [("fx_map", "pattern", "pattern"), ("pixel_processor", "function", "function"), ("value_processor", "function", "function")]
    {
        let node = execute(&mut session, "graph.node.add", &json!({"def": definition})).unwrap()["id"].as_u64().unwrap();
        let original = session.pkg.clone();
        let history = session.history();
        assert_eq!(execute(&mut session, "graph.node.edit", &json!({})).unwrap(), json!({"kind": kind, "node": node, "parameter": parameter}));
        assert_eq!(session.pkg, original);
        assert_eq!(session.history(), history);
    }
    execute(&mut session, "graph.node.add", &json!({"def": "uniform"})).unwrap();
    assert!(execute(&mut session, "graph.node.edit", &json!({})).is_err());

    let node = session.graph_mut().unwrap().add_node("graph_instance", [0.0; 2]);
    session.graph_mut().unwrap().node_mut(node).unwrap().params.insert("graph".into(), Value::Text("Child".into()));
    session.selection = vec![node];
    assert!(execute(&mut session, "graph.node.edit", &json!({})).is_err());
    session.pkg.graphs.push(materialcraft_engine::core::Graph::new("Child"));
    let original = session.pkg.clone();
    let history = session.history();
    assert_eq!(execute(&mut session, "graph.node.edit", &json!({})).unwrap(), json!({"kind": "graph", "node": node, "graph": 1, "document": 0, "path": null}));
    assert_eq!(session.pkg, original);
    assert_eq!(session.history(), history);
}

#[test]
fn renaming_a_connected_value_input_updates_its_own_scope_and_wire_together() {
    let mut session = Session::with_library(atomic_sample().unwrap(), Default::default());
    let id = session.graph().unwrap().nodes.iter().find(|n| n.def == "value_processor").unwrap().id;
    session.cook();
    let before = session.cooked.value(id, 0).unwrap().clone();
    let edit = json!({"id":id,"name":"brightness","rename":"strength"});
    execute(&mut session, "graph.node.value_input", &edit).unwrap();
    session.cook();
    assert_eq!(session.cooked.value(id, 0), Some(&before));
    let graph = session.graph().unwrap();
    assert!(graph.input_of(id, "strength").is_some());
    assert!(graph.input_of(id, "brightness").is_none());
    assert!(graph.nodes.iter().any(|n| n.def == "pixel_processor" && n.input_values.contains_key("brightness")));
    assert!(execute(&mut session, "graph.node.value_input", &json!({"id":id,"name":"strength","type":"Integer"})).is_err());
    execute(&mut session, "edit.undo", &json!({})).unwrap();
    assert!(session.graph().unwrap().input_of(id, "brightness").is_some());
}

#[test]
fn extra_instance_inputs_are_connectable_without_overwriting_the_source_interface() {
    let mut parent = Graph::new("Caller");
    let mut child = Graph::new("Source");
    let input = child.add_node("input_grayscale", [0.0; 2]);
    child.node_mut(input).unwrap().params.insert("identifier".into(), Value::Text("mask".into()));
    let scalar = parent.add_node("input_value", [0.0; 2]);
    let instance = parent.add_node("graph_instance", [0.0; 2]);
    parent.node_mut(instance).unwrap().params.insert("graph".into(), Value::Text(child.name.clone()));
    let mut package = Package::new("Inputs");
    package.graphs.extend([parent, child]);
    let mut session = Session::with_library(package, Default::default());
    let add = |name: &str| json!({"id":instance,"name":name,"type":"Float"});
    assert!(execute(&mut session, "graph.node.value_input", &add("mask")).is_err());
    execute(&mut session, "graph.node.value_input", &add("mix")).unwrap();
    execute(&mut session, "graph.connect", &json!({"from":scalar,"to":instance,"toPort":"mix"})).unwrap();
    assert!(session.graph().unwrap().input_of(instance, "mix").is_some());
    assert!(session.input_ports(instance).contains(&"mask".to_owned()));
}

#[test]
fn native_gradient_strength_and_crop_shape_affect_pixels_after_reopening() {
    use materialcraft_engine::core::Gradient;
    let mut graph = Graph::new("Controls");
    graph.size = [3, 3];
    let source = graph.add_node("uniform", [0.0; 2]);
    let uniform = graph.node_mut(source).unwrap();
    uniform.params.insert("color_mode".into(), Value::Bool(false));
    uniform.params.insert("color".into(), Value::Color([0.25; 4]));
    let ramp = graph.add_node("gradient_map", [0.0; 2]);
    let mut gradient = Gradient::default();
    gradient.keys[0].midpoint = 0.75;
    graph.node_mut(ramp).unwrap().params.insert("gradient".into(), Value::Gradient(gradient));
    graph.node_mut(ramp).unwrap().params.insert("interpolation".into(), Value::Enum(1));
    graph.connect(source, "output", ramp, "input").unwrap();
    let blend = graph.add_node("blend", [0.0; 2]);
    graph.connect(ramp, "output", blend, "foreground").unwrap();
    let mut package = Package::new("Controls");
    package.graphs.push(graph);
    let mut session = Session::with_library(package, Default::default());
    let sample = |s: &mut Session| {
        s.cook();
        let graph = s.graph().unwrap();
        let id = graph.nodes.iter().find(|n| n.def == "blend").unwrap().id;
        let image = s.cooked.image(id, 0).unwrap();
        [image.get(0, 0, false), image.get(4, 4, false)]
    };
    let set = |s: &mut Session, id, key: &str, value: serde_json::Value| {
        execute(s, "graph.node.param", &json!({"id":id,"param":key,"value":value})).unwrap();
    };
    let legacy = sample(&mut session);
    set(&mut session, ramp, "smoothness", json!(1.0));
    assert_eq!(sample(&mut session), legacy);
    set(&mut session, ramp, "smoothness", json!(0.0));
    let linear = sample(&mut session);
    set(&mut session, ramp, "smoothness", json!(0.5));
    let partial = sample(&mut session);
    assert!(legacy[1][0] < partial[1][0] && partial[1][0] < linear[1][0]);
    set(&mut session, ramp, "interpolation", json!(0));
    assert_eq!(sample(&mut session), linear);
    set(&mut session, ramp, "interpolation", json!(1));
    set(&mut session, blend, "crop_shape", json!("ellipse"));
    let round = sample(&mut session);
    assert!(round[0][3] < round[1][3]);
    assert_eq!(round[1], partial[1]);
    let read = read_sbs(&write_sbs(&session.pkg).unwrap(), "controls.sbs", &|_| None).unwrap();
    assert!(read.warnings.is_empty(), "{:?}", read.warnings);
    assert_eq!(sample(&mut Session::with_library(read.pkg, Default::default())), round);
    set(&mut session, blend, "crop", json!([0.0, 0.25, 0.0, 0.25]));
    set(&mut session, blend, "crop_shape", json!("disabled"));
    assert_eq!(sample(&mut session), partial);
    set(&mut session, blend, "crop_shape", json!("unknown"));
    session.cook();
    assert!(session.cooked.nodes[&blend].error.is_some());
}

#[test]
fn an_inactive_parameter_driver_and_its_fallback_stay_with_their_document() {
    let make_graph = || {
        let mut graph = Graph::new("Filter");
        let id = graph.add_node("blur", [0.0; 2]);
        graph.node_mut(id).unwrap().params.insert("intensity".into(), Value::Float(1.25));
        (graph, id)
    };
    let mut package = Package::new("Owner");
    let (graph, id) = make_graph();
    package.graphs.push(graph);
    let mut session = Session::with_library(package, Default::default());
    let owner = session.document_id;
    execute(&mut session, "file.newPackage", &json!({"name":"Other","empty":true})).unwrap();
    session.pkg.graphs.push(make_graph().0);
    let active = session.document_id;
    let mut params = json!({"document":owner,"graph":0,"id":id,"param":"intensity","mode":"constant","value":7.0});
    execute(&mut session, "graph.node.function", &params).unwrap();
    assert!(session.graph().unwrap().node(id).unwrap().functions.is_empty());
    let info = execute(&mut session, "graph.node.parameterInfo", &params).unwrap();
    assert!(!info["function"].is_null());
    assert!(!info["error"].is_null());
    params["remove"] = json!(true);
    execute(&mut session, "graph.node.function", &params).unwrap();
    let info = execute(&mut session, "graph.node.parameterInfo", &params).unwrap();
    assert_eq!(info["value"], json!(Value::Float(1.25)));
    execute(&mut session, "edit.undo", &json!({"document":owner})).unwrap();
    assert!(!execute(&mut session, "graph.node.parameterInfo", &params).unwrap()["function"].is_null());
    assert_eq!(session.document_id, active);
}

use materialcraft_engine::{
    FunctionGraphTarget, Session,
    core::{FunctionGraph, Graph, NodeId, OutputFormat, Package, ParameterInheritance, Value},
    execute,
    formats::sbs::{read_sbs, write_sbs},
    new_session,
};
use serde_json::json;

fn getter(operation: &str, name: &str) -> FunctionGraph {
    let mut function = FunctionGraph::default();
    function.output = Some(function.add(operation, &[], Some(Value::Text(name.into()))));
    function
}

fn processor(graph: &mut Graph, operation: &str, name: &str) -> NodeId {
    let id = graph.add_node("value_processor", [0.0; 2]);
    graph.node_mut(id).unwrap().params.insert("function".into(), Value::Function(Box::new(getter(operation, name))));
    id
}

#[test]
fn standalone_get_suggestions_match_each_type_and_order() {
    let mut session = new_session();
    execute(&mut session, "file.new", &json!({"kind": "function", "name": "Variables"})).unwrap();
    for (operation, expected) in [
        ("get_string", vec![]),
        ("get_bool", vec![]),
        ("get_integer4", vec![]),
        ("get_integer3", vec![]),
        ("get_integer2", vec!["$uvtile"]),
        ("get_integer1", vec!["$normalformat", "$tiling", "$pixelratio"]),
        ("get_float4", vec![]),
        ("get_float3", vec!["$physicalsize"]),
        ("get_float2", vec!["$size", "$sizelog2"]),
        ("get_float1", vec!["$time"]),
    ] {
        let function = getter(operation, "ITypedThis");
        let id = function.output.unwrap();
        execute(&mut session, "graph.function.set", &json!({"function": function})).unwrap();
        let before = session.pkg.clone();

        let result = execute(&mut session, "graph.function.variables", &json!({"id": id})).unwrap();
        let variables = result["variables"].as_array().unwrap();
        let actual: Vec<_> = variables.iter().filter(|variable| variable["system"] == true).map(|variable| variable["name"].as_str().unwrap()).collect();

        assert_eq!(actual, expected, "{operation}");
        assert_eq!(variables.last().unwrap()["name"], "ITypedThis");
        assert_eq!(session.pkg, before);
    }
}

#[test]
fn pixel_and_value_processor_suggestions_include_position() {
    for processor in ["pixel_processor", "value_processor"] {
        let mut graph = Graph::new("Position");
        let owner = graph.add_node(processor, [0.0; 2]);
        graph.node_mut(owner).unwrap().params.insert("function".into(), Value::Function(Box::new(getter("get_float2", ""))));
        let mut package = Package::new("Position");
        package.graphs.push(graph);
        let session = Session::new(package);
        let target = FunctionGraphTarget::Parameter { node: owner, parameter: "function".into() };
        let variables = target.variables(&session, 1).unwrap();

        assert_eq!(variables.iter().map(|variable| variable.name.as_str()).collect::<Vec<_>>(), ["$size", "$sizelog2", "$pos"]);
    }
}

#[test]
fn a_set_node_suggests_local_names_of_its_connected_type() {
    let mut function = FunctionGraph::default();
    let number = function.add("get_float1", &[], Some(Value::Text("gain".into())));
    function.add("get_integer1", &[], Some(Value::Text("count".into())));
    function.add("set", &[number], Some(Value::Text("$time".into())));
    let set = function.add("set", &[number], Some(Value::Text("local".into())));
    function.output = Some(set);
    let mut session = new_session();
    execute(&mut session, "file.new", &json!({"kind":"function","name":"Variables"})).unwrap();
    execute(&mut session, "graph.function.set", &json!({"function":function})).unwrap();
    let names = FunctionGraphTarget::Graph.variables(&session, set).unwrap();

    assert_eq!(names.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["$time", "gain", "local"]);
}

#[test]
fn graph_metadata_and_host_values_cook_and_round_trip_as_native_get_nodes() {
    let mut graph = Graph::new("Context");
    graph.size = [5, 4];
    let cases = [
        ("get_float1", "$time", Value::Float(2.5)),
        ("get_integer2", "$uvtile", Value::Int2([7, 11])),
        ("get_integer1", "$normalformat", Value::Int(1)),
        ("get_integer1", "$tiling", Value::Int(2)),
        ("get_integer1", "$pixelratio", Value::Int(1)),
        ("get_float3", "$physicalsize", Value::Float3([20.0, 10.0, 0.5])),
        ("get_float2", "$size", Value::Float2([32.0, 16.0])),
        ("get_float2", "$sizelog2", Value::Float2([5.0, 4.0])),
        ("get_float2", "$pos", Value::Float2([0.0; 2])),
        ("get_float1", "$depth", Value::Float(0.0)),
        ("get_float1", "$depthpow2", Value::Float(0.0)),
        ("get_float1", "$number", Value::Float(0.0)),
        ("isdefined", "$pos", Value::Bool(true)),
        ("isdefined", "$depthpow2", Value::Bool(true)),
        ("isdefined", "$absent", Value::Bool(false)),
        ("get_integer3", "$absent", Value::Int3([0; 3])),
    ];
    let ids: Vec<_> = cases.iter().map(|(operation, name, _)| processor(&mut graph, operation, name)).collect();
    let mut package = Package::new("Context");
    package.graphs.push(graph);
    let mut session = Session::new(package);
    execute(&mut session, "graph.context", &json!({"physicalSize": [20, 10, 0.5], "pixelRatio": 1, "tiling": [false, true]})).unwrap();
    let environment = json!({"timeSeconds": 2.5, "uvTile": [7, 11], "normalFormat": 1});
    execute(&mut session, "session.environment", &environment).unwrap();
    let bytes = write_sbs(&session.pkg).unwrap();
    let read = read_sbs(&bytes, "context.sbs", &|_| None).unwrap();
    assert!(read.warnings.is_empty(), "{:?}", read.warnings);
    let mut reopened = Session::new(read.pkg);
    execute(&mut reopened, "session.environment", &environment).unwrap();

    for session in [&mut session, &mut reopened] {
        let cooked = session.cook();
        for ((_, name, expected), id) in cases.iter().zip(&ids) {
            let result = &cooked.nodes[id];
            assert_eq!(result.error, None, "{name}");
            assert_eq!(result.outputs[0].as_value(), Some(expected), "{name}");
        }
        assert!(session.cook().nodes.values().all(|result| result.cached));
        let original = session.pkg.clone();
        execute(session, "session.environment", &json!({"timeSeconds": 4.0})).unwrap();
        let cooked = session.cook();
        assert_eq!(cooked.nodes[&ids[0]].outputs[0].as_value(), Some(&Value::Float(4.0)));
        assert!(!cooked.nodes[&ids[0]].cached);
        assert!(cooked.nodes[&ids[1]].cached, "unrelated host variables keep their cache entries");
        assert_eq!(session.pkg, original, "host values are not authored into the package");
    }
}

#[test]
fn pixel_ratio_and_tiling_inherit_and_preserve_native_relative_modes() {
    let mut graph = Graph::new("Inheritance");
    graph.size = [4, 4];
    graph.format = OutputFormat::F32;
    graph.tiling = [true, true];
    let source = graph.add_node("uniform", [0.0; 2]);
    let input = graph.node_mut(source).unwrap();
    input.base.pixel_ratio = 1;
    input.base.pixel_ratio_mode = ParameterInheritance::Absolute;
    input.base.tiling = [true, false];
    input.base.tiling_mode = ParameterInheritance::Absolute;
    let pixel = graph.add_node("pixel_processor", [200.0, 0.0]);
    let mut function = getter("get_integer1", "$pixelratio");
    let ratio = function.output.unwrap();
    let tiling = function.add("get_integer1", &[], Some(Value::Text("$tiling".into())));
    let value = function.add("add", &[ratio, tiling], None);
    function.output = Some(function.add("tofloat", &[value], None));
    graph.node_mut(pixel).unwrap().params.insert("function".into(), Value::Function(Box::new(function)));
    graph.connect(source, "output", pixel, "input0").unwrap();
    let mut package = Package::new("Inheritance");
    package.graphs.push(graph);
    let mut session = Session::new(package);
    session.selection = vec![pixel];

    for (mode, expected) in [("relativeToInput", 2.0), ("relativeToParent", 4.0), ("absolute", 0.0)] {
        execute(&mut session, "graph.node.base", &json!({"pixelRatio": 0, "tiling": false, "pixelRatioMode": mode, "tilingMode": mode})).unwrap();
        let bytes = write_sbs(&session.pkg).unwrap();
        let read = read_sbs(&bytes, "inheritance.sbs", &|_| None).unwrap();

        assert!(read.warnings.is_empty(), "{:?}", read.warnings);

        // SBS represents Inherit as a format value plus a relative mode
        let mut expected_base = session.pkg.graphs[0].node(pixel).unwrap().base.clone();
        expected_base.format = OutputFormat::U16;
        expected_base.format_mode = ParameterInheritance::RelativeToInput;

        assert_eq!(read.pkg.graphs[0].node(pixel).unwrap().base, expected_base);

        let mut reopened = Session::new(read.pkg);

        for session in [&mut session, &mut reopened] {
            let cooked = session.cook();

            assert_eq!(cooked.nodes[&pixel].error, None);
            assert!((cooked.image(pixel, 0).unwrap().mean()[0] - expected).abs() < 1e-6, "{mode}");
        }
    }
}

#[test]
fn pixel_processor_default_format_preserves_input_precision_on_sbs_round_trip() {
    for (input_format, parent_format, expected_value) in
        [(Some(OutputFormat::U8), OutputFormat::F32, 1.0), (Some(OutputFormat::F32), OutputFormat::U8, 1.25), (None, OutputFormat::F32, 1.25)]
    {
        let expected_format = input_format.unwrap_or(parent_format);
        let mut graph = Graph::new("Format inheritance");
        graph.size = [4, 4];
        graph.format = parent_format;
        let input = input_format.map(|format| {
            let input = graph.add_node("uniform", [0.0; 2]);
            graph.node_mut(input).unwrap().base.format = format;
            input
        });
        let pixel = graph.add_node("pixel_processor", [200.0, 0.0]);
        graph.node_mut(pixel).unwrap().params.insert("function".into(), Value::Function(Box::new(FunctionGraph::constant(Value::Float(1.25)))));
        if let Some(input) = input {
            graph.connect(input, "output", pixel, "input0").unwrap();
        }

        let mut package = Package::new("Format inheritance");
        package.graphs.push(graph);
        let mut original = Session::new(package);
        let before = original.cook();

        assert_eq!(before.nodes[&pixel].error, None);
        assert_eq!(before.nodes[&pixel].base.format, expected_format);
        assert_eq!(before.image(pixel, 0).unwrap().get(0, 0, false)[0], expected_value);

        let bytes = write_sbs(&original.pkg).unwrap();
        let read = read_sbs(&bytes, "format-inheritance.sbs", &|_| None).unwrap();

        assert!(read.warnings.is_empty(), "{:?}", read.warnings);

        let mut reopened = Session::new(read.pkg);
        let after = reopened.cook();

        assert_eq!(after.nodes[&pixel].error, None);
        assert_eq!(after.image(pixel, 0).unwrap().get(0, 0, false)[0], expected_value, "input {input_format:?}, parent {parent_format:?}");
        assert_eq!(after.nodes[&pixel].base.format, expected_format);
    }
}

#[test]
fn nested_graph_instances_inherit_host_values_and_invalidate_their_cache() {
    let mut source = Graph::new("Source");
    source.size = [4, 4];
    let value = processor(&mut source, "get_float1", "$time");
    let output = source.add_node("output", [200.0, 0.0]);
    source.connect(value, "output", output, "input").unwrap();
    let mut package = Package::new("Nested");
    package.graphs.push(source);
    for (name, reference) in [("Middle", "Source"), ("Outer", "Middle")] {
        let mut graph = Graph::new(name);
        graph.size = [4, 4];
        let instance = graph.add_node("graph_instance", [0.0; 2]);
        graph.node_mut(instance).unwrap().params.insert("graph".into(), Value::Text(reference.into()));
        let output = graph.add_node("output", [200.0, 0.0]);
        graph.connect(instance, "output", output, "input").unwrap();
        package.graphs.push(graph);
    }
    let mut session = Session::new(package);
    session.graph = 2;
    for seconds in [1.25, 8.5] {
        execute(&mut session, "session.environment", &json!({"timeSeconds": seconds})).unwrap();

        let cooked = session.cook();

        for result in cooked.nodes.values() {
            assert_eq!(result.error, None);
            assert_eq!(result.outputs[0].as_value(), Some(&Value::Float(seconds)));
            assert!(!result.cached);
        }
        assert!(session.cook().nodes.values().all(|result| result.cached));
    }
}

fn function_instance(name: &str, type_code: u32) -> FunctionGraph {
    let mut function = FunctionGraph::default();
    let id = function.add("instance", &[], None);
    function.nodes[0].instance = Some(materialcraft_engine::core::GraphInstance {
        label: String::new(),
        package: String::new(),
        graph: name.into(),
        inputs: Vec::new(),
        outputs: vec![materialcraft_engine::core::GraphPort { identifier: "output".into(), type_code }],
        defaults: Default::default(),
    });
    function.output = Some(id);
    function
}

#[test]
fn nested_function_instances_use_the_processing_callers_variable_scope() {
    let mut package = Package::new("Caller scope");
    let mut source = Graph::new("Position");
    source.function = Some(getter("get_float2", "$pos"));
    package.graphs.push(source);
    let mut wrapper = Graph::new("NestedPosition");
    wrapper.function = Some(function_instance("Position", 512));
    package.graphs.push(wrapper);
    let mut graph = Graph::new("Material");
    graph.size = [4, 4];
    graph.format = OutputFormat::F32;
    let pixel = graph.add_node("pixel_processor", [0.0; 2]);
    let value = graph.add_node("value_processor", [200.0, 0.0]);
    for id in [pixel, value] {
        graph.node_mut(id).unwrap().params.insert("function".into(), Value::Function(Box::new(function_instance("NestedPosition", 512))));
    }
    package.graphs.push(graph);
    let mut session = Session::new(package);
    let bytes = write_sbs(&session.pkg).unwrap();
    let mut reopened = Session::new(read_sbs(&bytes, "scope.sbs", &|_| None).unwrap().pkg);

    for session in [&mut session, &mut reopened] {
        session.graph = 2;
        let cooked = session.cook();

        assert_eq!(cooked.nodes[&pixel].error, None);
        assert_eq!(cooked.nodes[&value].error, None);
        assert_eq!(cooked.nodes[&value].outputs[0].as_value(), Some(&Value::Float2([0.0; 2])));

        let image = cooked.image(pixel, 0).unwrap();

        assert_eq!(&image.get(0, 0, false)[..2], &[0.03125; 2]);
        assert_eq!(&image.get(15, 15, false)[..2], &[0.96875; 2]);
    }
}

#[test]
fn graph_pixel_size_changes_the_filtered_image_and_round_trips_without_resizing() {
    let mut package = materialcraft_engine::atomic_sample().unwrap();
    let graph = &mut package.graphs[0];
    graph.size = [6; 2];
    graph.nodes.iter_mut().find(|node| node.def == "blur").unwrap().base.pixel_size_mode = ParameterInheritance::RelativeToParent;
    let mut session = Session::new(package);
    let filtered = |session: &mut Session| {
        let id = session.graph().unwrap().nodes.iter().find(|node| node.def == "blur").unwrap().id;
        let cooked = session.cook();
        (cooked.nodes[&id].base.pixel_size, cooked.image(id, 0).unwrap().data().to_vec())
    };
    let parent_size = session.graph().unwrap().size_px();
    let initial = filtered(&mut session);
    let factor = [32.0, 0.5];
    execute(&mut session, "graph.context", &json!({"pixelSize":factor,"pixelSizeMode":"relativeToParent"})).unwrap();

    let altered = filtered(&mut session);
    assert_eq!(altered.0, factor);
    assert_ne!(altered.1, initial.1);
    assert_eq!(session.graph().unwrap().size_px(), parent_size);

    let bytes = write_sbs(&session.pkg).unwrap();
    let mut reopened = Session::new(read_sbs(&bytes, "sampling.sbs", &|_| None).unwrap().pkg);
    assert_eq!(reopened.graph().unwrap().pixel_size_mode, ParameterInheritance::RelativeToParent);
    assert_eq!(filtered(&mut reopened), altered);
    session.undo().unwrap();
    assert_eq!(filtered(&mut session), initial);
}

#[test]
fn environment_errors_are_atomic_and_graph_context_is_undoable() {
    let mut session = new_session();
    let original_environment = session.environment;
    let original_package = session.pkg.clone();
    for parameters in [json!({"timeSeconds": -1}), json!({"timeSeconds": 1e100}), json!({"timeSeconds": 2, "uvTile": [1]}), json!({"normalFormat": "invalid"})]
    {
        assert!(execute(&mut session, "session.environment", &parameters).is_err());
        assert_eq!(session.environment, original_environment);
        assert_eq!(session.pkg, original_package);
    }
    for parameters in [
        json!({"physicalSize": [1, 2]}),
        json!({"physicalSize": [-1, 2, 3]}),
        json!({"pixelRatio": 3}),
        json!({"pixelSize": [0.3, 1e100], "tiling": [true, false]}),
        json!({"pixelSizeMode":"relativeToInput","pixelSize":[1,1]}),
        json!({"tiling": [true]}),
    ] {
        assert!(execute(&mut session, "graph.context", &parameters).is_err());
        assert_eq!(session.pkg, original_package);
    }

    execute(&mut session, "graph.context", &json!({"physicalSize": [2, 3, 4], "pixelRatio": 0})).unwrap();
    assert_eq!(session.graph().unwrap().physical_size, [2.0, 3.0, 4.0]);
    assert_eq!(session.graph().unwrap().pixel_ratio_mode, ParameterInheritance::Absolute);
    session.undo().unwrap();
    assert_eq!(session.pkg, original_package);
    session.redo().unwrap();
    assert_eq!(session.graph().unwrap().physical_size, [2.0, 3.0, 4.0]);
}

#[test]
fn reusable_functions_cannot_author_context_that_belongs_to_their_caller() {
    let mut session = new_session();
    execute(&mut session, "file.new", &json!({"kind": "function", "name": "Caller context"})).unwrap();
    let original = session.pkg.clone();

    let error = execute(&mut session, "graph.context", &json!({"physicalSize": [1, 2, 3]})).unwrap_err();

    assert!(error.to_string().contains("caller's evaluation context"));
    assert_eq!(session.pkg, original);
}

#[test]
fn separate_graph_context_requests_have_separate_undo_steps() {
    use materialcraft_engine::commands::execute_request;

    let mut session = new_session();
    let initial = session.graph().unwrap().physical_size;
    let first = [initial[0] + 1.0, initial[1], initial[2]];
    let second = [first[0] + 1.0, first[1], first[2]];

    for size in [first, second] {
        execute_request(&mut session, "graph.context", &json!({"physicalSize": size})).unwrap();

        assert_eq!(session.graph().unwrap().physical_size, size);
    }

    for expected in [first, initial] {
        execute_request(&mut session, "edit.undo", &json!({})).unwrap();

        assert_eq!(session.graph().unwrap().physical_size, expected);
    }
}

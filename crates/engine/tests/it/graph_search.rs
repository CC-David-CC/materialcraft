use materialcraft_engine::{
    Session,
    core::{FunctionGraph, Graph, Value, ValueType},
    execute, new_session,
};
use serde_json::{Value as Json, json};

fn find(session: &mut Session, parameters: Json) -> Vec<u64> {
    execute(session, "graph.find", &parameters).unwrap()["ids"].as_array().unwrap().iter().filter_map(Json::as_u64).collect()
}

#[test]
fn material_type_filters_group_inputs_and_instances() {
    let mut session = new_session();
    let graph = session.graph_mut().unwrap();
    let inputs = ["input_color", "input_grayscale", "input_value"].map(|def| graph.add_node(def, [0.0; 2]).0);
    graph.add_node("output", [0.0; 2]);
    let instance = graph.add_node("graph_instance", [0.0; 2]);
    graph.node_mut(instance).unwrap().params.insert("graph".into(), Value::Text("Wood".into()));

    assert_eq!(find(&mut session, json!({"type":"input"})), inputs);
    assert_eq!(find(&mut session, json!({"type":"input_value"})), [inputs[2]]);
    assert_eq!(find(&mut session, json!({"type":"graph_instance"})), [instance.0]);
}

/// Guards the two search modes: recursive finds a node by what is inside it, through instances and functions, and fuzzy
/// by letters in order; neither is on unless asked for.
#[test]
fn recursive_and_fuzzy_searches_widen_the_plain_one() {
    let mut session = new_session();
    let mut inner = Graph::new("Inner");
    let emboss = inner.add_node("emboss", [0.0; 2]);
    let mut function = FunctionGraph::input("$size", ValueType::Float2);
    function.add("cos", &[], None);
    let graph = session.graph_mut().unwrap();
    let instance = graph.add_node("graph_instance", [0.0; 2]);
    graph.node_mut(instance).unwrap().params.insert("graph".into(), Value::Text("Inner".into()));
    let blend = graph.add_node("blend", [200.0, 0.0]);
    let pixel = graph.add_node("pixel_processor", [400.0, 0.0]);
    graph.node_mut(blend).unwrap().functions.insert("opacity".into(), function);
    inner.node_mut(emboss).unwrap().label = "Chisel".into();
    session.pkg.graphs.push(inner);

    assert!(find(&mut session, json!({"query": "chisel"})).is_empty());
    assert_eq!(find(&mut session, json!({"query": "chisel", "recursive": true})), [instance.0]);
    assert!(find(&mut session, json!({"query": "cosine"})).is_empty());
    assert_eq!(find(&mut session, json!({"query": "cos", "recursive": true})), [blend.0]);
    assert!(find(&mut session, json!({"query": "bld"})).is_empty());
    assert_eq!(find(&mut session, json!({"query": "bld", "fuzzy": true})), [blend.0]);
    assert!(find(&mut session, json!({"query": "dlb", "fuzzy": true})).is_empty(), "the letters keep their order");
    for (query, id) in [("Belnd", blend), ("Poxel processor", pixel), ("Pxiel processor", pixel)] {
        assert!(find(&mut session, json!({"query":query})).is_empty());
        assert_eq!(find(&mut session, json!({"query":query, "fuzzy":true})), [id.0]);
    }
    assert_eq!(find(&mut session, json!({"query":"pxprc", "fuzzy":true})), [pixel.0], "command abbreviations may cross words");
}

/// Guards against endless work on a file whose graph instances itself.
#[test]
fn a_recursive_search_ends_in_a_graph_that_instances_itself() {
    let mut session = new_session();
    let graph = session.graph_mut().unwrap();
    let name = graph.name.clone();
    let instance = graph.add_node("graph_instance", [0.0; 2]);
    graph.node_mut(instance).unwrap().params.insert("graph".into(), Value::Text(name));

    assert!(find(&mut session, json!({"query": "nothing has this name", "recursive": true})).is_empty());
}

#[test]
fn graph_find_searches_an_embedded_pattern_and_its_parameter_function_without_selecting_parent_nodes() {
    use materialcraft_engine::core::{PatternGraph, PatternNodeKind};

    let mut session = new_session();
    let graph = session.graph_mut().unwrap();
    let owner = graph.add_node("fx_map", [0.0; 2]);
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let iter = pattern.add(PatternNodeKind::Iterate).unwrap();
    let mut function = FunctionGraph::input("repeat_amount", ValueType::Integer);
    let cosine = function.add("cos", &[], None);
    pattern.nodes.last_mut().unwrap().parameters.insert("iterations".into(), Value::Function(Box::new(function)));
    graph.node_mut(owner).unwrap().params.insert("pattern".into(), Value::PatternGraph(Box::new(pattern)));
    session.selection = vec![owner];

    assert_eq!(find(&mut session, json!({"pattern":owner, "query":"repeat_amount"})), [u64::from(iter)]);
    assert!(find(&mut session, json!({"pattern":owner, "query":"cos"})).is_empty());
    assert_eq!(find(&mut session, json!({"pattern":owner, "query":"cos", "recursive":true})), [u64::from(iter)]);
    let target = json!({"kind":"pattern", "owner":owner, "node":iter, "parameter":"iterations"});
    assert_eq!(find(&mut session, json!({"function":target, "type":"cos", "query":cosine.to_string()})), [u64::from(cosine)]);
    assert_eq!(session.selection, [owner]);
}

#[test]
fn recursive_search_finds_matches_on_both_sides_of_an_instance_cycle() {
    fn instance(graph: &mut Graph, name: &str) -> materialcraft_engine::core::NodeId {
        let id = graph.add_node("graph_instance", [0.0; 2]);
        graph.node_mut(id).unwrap().params.insert("graph".into(), Value::Text(name.into()));
        id
    }

    let mut session = new_session();
    let root = session.graph_mut().unwrap();
    let first = instance(root, "First");
    let second = instance(root, "Second");
    let mut first_graph = Graph::new("First");
    instance(&mut first_graph, "Second");
    let matching_node = first_graph.add_node("blur", [0.0; 2]);
    first_graph.node_mut(matching_node).unwrap().label = "Imprint".into();
    let mut second_graph = Graph::new("Second");
    instance(&mut second_graph, "First");
    session.pkg.graphs.extend([first_graph, second_graph]);

    let matches = find(&mut session, json!({"query": "imprint", "recursive": true}));

    assert_eq!(matches, [first.0, second.0]);
}

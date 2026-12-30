//! The node search of material and Function canvases: keys, double-click and wires dropped on empty canvas

use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use materialcraft_engine::core::{FunctionGraph, NodeId, Value};
use materialcraft_engine::new_session;
use serde_json::json;

use super::frames::Frames;
use crate::graph::{
    node_search::{SearchPick, SearchWire},
    search::candidates,
};

fn press(key: Key) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
}

fn release(key: Key) -> Event {
    Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE }
}

/// A Function Graph holding one constant, framed in the canvas
fn function_canvas() -> (Frames, u32) {
    let mut frames = Frames::new(new_session());
    frames.app.run("file.new", json!({"kind": "function"})).unwrap();
    let mut graph = FunctionGraph::default();
    let constant = graph.add_constant(Value::Float(2.0));
    graph.output = Some(constant);
    frames.app.run("graph.function.set", json!({"function": graph})).unwrap();
    frames.app.ui.frame_all = true;
    for _ in 0..4 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
    (frames, constant)
}

fn search(frames: &Frames) -> Option<super::node_search::NodeSearch> {
    frames.app.graph.search.clone()
}

fn empty(frames: &Frames) -> Pos2 {
    frames.app.graph.view.min + vec2(40.0, 40.0)
}

fn port(frames: &Frames, node: u32, port: &str) -> Pos2 {
    frames
        .app
        .graph
        .ports
        .iter()
        .find(|hit| hit.node.0 == u64::from(node) && hit.port == port)
        .map(|hit| hit.pos)
        .unwrap_or_else(|| panic!("no port {node}:{port}"))
}

fn drag(frames: &mut Frames, from: Pos2, to: Pos2) {
    frames.run(vec![Event::PointerMoved(from)], Modifiers::NONE);
    frames.run(vec![Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }], Modifiers::NONE);
    for step in 1..=8 {
        frames.run(vec![Event::PointerMoved(from.lerp(to, step as f32 / 8.0))], Modifiers::NONE);
    }
    frames.run(vec![Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
    frames.run(Vec::new(), Modifiers::NONE);
}

/// Type `text` into the open search and pick the first result with Enter
fn choose(frames: &mut Frames, text: &str) {
    frames.run(Vec::new(), Modifiers::NONE);
    frames.run(vec![Event::Text(text.into())], Modifiers::NONE);
    frames.run(Vec::new(), Modifiers::NONE);
    frames.run(vec![press(Key::Enter)], Modifiers::NONE);
    frames.run(Vec::new(), Modifiers::NONE);
}

fn nodes(frames: &Frames) -> Vec<(u32, String, Vec<Option<u32>>)> {
    let function = frames.app.session.graph().unwrap().function.as_ref().unwrap();
    function.nodes.iter().map(|node| (node.id, node.op.clone(), node.inputs.clone())).collect()
}

#[test]
fn space_tab_and_double_click_open_the_search_and_enter_adds() {
    let (mut frames, _) = function_canvas();
    // The canvas's keys follow focus, which a press gives it (S-H12, S-V8)
    frames.app.ui.prefs.tab_opens_node_search = true;
    for key in [Key::Space, Key::Tab] {
        frames.click(empty(&frames), Modifiers::NONE);
        frames.run(vec![press(key)], Modifiers::NONE);
        let opened = search(&frames).unwrap_or_else(|| panic!("{key:?} opens the search"));
        assert_eq!(opened.wire, None);
        // The search's field takes the focus in the pass after it opens; Escape there closes it. Each key is let go,
        // as a key still down when it is pressed again is a repeat, and a repeated Escape closes nothing.
        frames.run(vec![release(key)], Modifiers::NONE);
        frames.run(vec![press(Key::Escape)], Modifiers::NONE);
        frames.run(vec![release(Key::Escape)], Modifiers::NONE);
        assert!(search(&frames).is_none(), "Escape closes it");
    }

    let at = empty(&frames);
    frames.time += 1.0;
    frames.run(vec![Event::PointerMoved(at)], Modifiers::NONE);
    for pressed in [true, false, true, false] {
        frames.run(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }], Modifiers::NONE);
    }
    assert!(search(&frames).is_some(), "a double-click on empty canvas opens the search");

    let before = nodes(&frames).len();
    choose(&mut frames, "add");
    assert!(search(&frames).is_none());
    let nodes = nodes(&frames);
    assert_eq!(nodes.len(), before + 1);
    assert!(nodes.iter().any(|(_, op, _)| op == "add"));
}

#[test]
fn space_on_the_focused_canvas_keeps_the_selection() {
    let (mut frames, constant) = function_canvas();
    // The press focuses the canvas and clears the selection; the selection is set after it, in the session, which a
    // Function Graph document's editor copies its selection from every pass
    frames.click(empty(&frames), Modifiers::NONE);
    frames.app.session.selection = vec![NodeId(u64::from(constant))];
    frames.run(Vec::new(), Modifiers::NONE);

    frames.run(vec![press(Key::Space)], Modifiers::NONE);
    assert!(search(&frames).is_some());
    assert_eq!(frames.app.function_editor.as_ref().unwrap().selection, [constant], "Space on the focused canvas activates nothing");
}

#[test]
fn wires_dropped_on_empty_canvas_search_and_connect_the_new_node() {
    let (mut frames, constant) = function_canvas();

    // From an output: the new node takes the wire on its first input
    let from = port(&frames, constant, "output");
    drag(&mut frames, from, from + vec2(260.0, -60.0));
    assert_eq!(search(&frames).unwrap().wire, Some(SearchWire::From((NodeId(u64::from(constant)), "output".into()))));
    frames.run(Vec::new(), Modifiers::NONE);
    frames.run(vec![Event::Text("add".into())], Modifiers::NONE);
    frames.run(Vec::new(), Modifiers::NONE);
    let row = frames.rect_of(egui::accesskit::Role::ListItem, "Add");
    frames.assert_node_badge(row, super::NodeType::Function("add"), "mc-op-add");
    frames.run(vec![press(Key::Enter)], Modifiers::NONE);
    frames.run(Vec::new(), Modifiers::NONE);
    let (add, _, inputs) = nodes(&frames).into_iter().find(|(_, op, _)| op == "add").unwrap();
    assert_eq!(inputs, [Some(constant), None]);

    // From an unconnected input: the new node's output feeds it
    frames.run(Vec::new(), Modifiers::NONE);
    let input = port(&frames, add, "1");
    let drop = input + vec2(-40.0, 110.0);
    assert!(frames.app.graph.view.contains(input) && frames.app.graph.view.contains(drop));
    drag(&mut frames, input, drop);
    assert_eq!(search(&frames).unwrap().wire, Some(SearchWire::To((NodeId(u64::from(add)), "1".into()))));
    choose(&mut frames, "Float");
    let nodes = nodes(&frames);
    let (_, _, inputs) = nodes.iter().find(|(id, _, _)| *id == add).unwrap();
    let fed = inputs[1].unwrap();
    assert_eq!(nodes.iter().find(|(id, _, _)| *id == fed).unwrap().1, "const_float1");

    // A click on a port is not a drop on empty canvas
    frames.click(port(&frames, constant, "output"), Modifiers::NONE);

    assert!(search(&frames).is_none());
}

#[test]
fn function_quick_add_commands_wire_new_operations_to_the_selection() {
    let (mut frames, constant) = function_canvas();
    let editor = frames.app.function_editor.as_mut().unwrap();
    editor.selection = vec![constant];
    crate::commands::run(&mut frames.app, &frames.ctx, &craft_keymap::CommandRef::with_params("ui.graph.quickAdd", json!({"def": "add"})));
    let (_, _, inputs) = nodes(&frames).into_iter().find(|(_, op, _)| op == "add").unwrap();
    assert_eq!(inputs, [Some(constant), None]);

    // With nothing selected, a constant goes in the middle of the view, unwired
    frames.app.function_editor.as_mut().unwrap().selection.clear();
    crate::commands::run(&mut frames.app, &frames.ctx, &craft_keymap::CommandRef::with_params("ui.graph.quickAdd", json!({"def": "const_float2"})));
    assert!(nodes(&frames).iter().any(|(_, op, _)| op == "const_float2"));
}

#[test]
fn function_search_lists_each_tagged_library_function_once() {
    use materialcraft_engine::core::{Graph, Package};
    use std::collections::BTreeSet;
    use std::sync::Arc;

    let (mut frames, _) = function_canvas();
    let mut graph = Graph::new("TaggedSearchFixture");
    graph.function = Some(FunctionGraph::constant(Value::Float(0.5)));
    graph.attributes.tags = "Maths;Constant".into();
    let mut package = Package::new("Search fixture");
    package.graphs.push(graph);
    for path in ["sbs://search-first.sbs", "sbs://search-second.sbs"] {
        frames.app.session.pkg.dependencies.insert(path.into(), Arc::new(package.clone()));
    }
    let editor = frames.app.function_editor.as_ref().unwrap();

    for text in ["TaggedSearchFixture", "TaggedSearchFixture maths", "TaggedSearchFixture constant"] {
        let candidates = candidates(&frames.app, Some(editor), text);

        assert_eq!(candidates.len(), 2, "one result per package, matching every category: {text}");
        let sources: BTreeSet<_> = candidates
            .iter()
            .map(|candidate| match &candidate.pick {
                SearchPick::Function(crate::function::library::FunctionLibraryDrag::Instance { package, .. }) => package.as_str(),
                _ => panic!("the fixture must be a library function"),
            })
            .collect();
        assert_eq!(sources, BTreeSet::from(["sbs://search-first.sbs", "sbs://search-second.sbs"]));
    }
}

#[test]
fn processor_search_and_toolbar_keep_both_samplers_available() {
    use materialcraft_engine::{FunctionGraphTarget, core::NodeId};

    for definition in ["pixel_processor", "value_processor"] {
        let mut frames = Frames::new(new_session());
        let owner = NodeId(frames.app.run("graph.node.add", json!({"def": definition})).unwrap()["id"].as_u64().unwrap());
        crate::menus::invoke(&mut frames.app, &frames.ctx, "graph.node.edit");
        frames.run(Vec::new(), Modifiers::NONE);
        let target = FunctionGraphTarget::Parameter { node: owner, parameter: "function".into() };
        let parent_count = frames.app.session.graph().unwrap().nodes.len();
        let editor = frames.app.function_editor.take().unwrap();
        let candidates = candidates(&frames.app, Some(&editor), "sample");
        frames.app.function_editor = Some(editor);
        for operation in ["samplelum", "samplecol"] {
            assert!(
                candidates.iter().any(|candidate| matches!(&candidate.pick,
                SearchPick::Function(crate::function::library::FunctionLibraryDrag::Operation(found)) if found == operation)),
                "{definition}: {operation}"
            );

            crate::function::library::add_near_selection(&mut frames.app, operation);

            assert!(target.current(&frames.app.session).unwrap().nodes.iter().any(|node| node.op == operation));
        }
        assert_eq!(frames.app.session.graph().unwrap().nodes.len(), parent_count);
    }
}

#[test]
fn another_function_in_the_editor_drops_the_open_search() {
    use crate::function::{FunctionEditor, FunctionTarget};

    let mut frames = Frames::new(new_session());
    let mut processor = || NodeId(frames.app.run("graph.node.add", json!({"def": "pixel_processor"})).unwrap()["id"].as_u64().unwrap());
    let (first, second) = (processor(), processor());
    let editor = |frames: &Frames, node| FunctionEditor::new(frames.app.session.graph, node, FunctionTarget::Parameter("function".into()));
    frames.app.function_editor = Some(editor(&frames, first));
    frames.run(Vec::new(), Modifiers::NONE);
    let wire = SearchWire::From((NodeId(0), "output".to_owned()));
    crate::graph::search::open(&mut frames.app, crate::graph::editor_target::EditorTarget::Function, Pos2::ZERO, Some(wire));
    frames.run(Vec::new(), Modifiers::NONE);
    assert!(search(&frames).is_some_and(|search| search.function.is_some()), "the search belongs to the first function");

    // Opening another function replaces the editor without a command that closes the search
    frames.app.function_editor = Some(editor(&frames, second));
    frames.run(Vec::new(), Modifiers::NONE);
    assert!(search(&frames).is_none(), "the search, whose wire names the first function's node, is gone");
}

/// A drop from an output offers library filters and connects the selected row
#[test]
fn material_search_places_a_library_graph_and_wires_it() {
    let mut frames = Frames::new(new_session());
    frames.app.run("file.new", json!({})).unwrap();
    let source = frames.app.run("graph.node.add", json!({"def": "uniform", "at": [0.0, 0.0]})).unwrap()["id"].as_u64().unwrap();
    for _ in 0..4 {
        frames.run(Vec::new(), Modifiers::NONE);
    }

    let before = frames.app.session.graph().unwrap().clone();
    let from = frames.app.graph.ports.iter().find(|pin| pin.node == NodeId(source) && pin.output).unwrap().pos;
    let drop = empty(&frames);
    drag(&mut frames, from, drop);

    assert_eq!(search(&frames).unwrap().wire, Some(SearchWire::From((NodeId(source), "output".into()))));

    frames.run(vec![Event::Text("rgba split".into())], Modifiers::NONE);
    frames.run(Vec::new(), Modifiers::NONE);
    let rows = candidates(&frames.app, None, "rgba split");

    assert!(matches!(rows.first().map(|row| &row.pick), Some(SearchPick::Graph { .. })), "{rows:?}");
    frames.rect_of(egui::accesskit::Role::ListItem, &rows[0].label);

    frames.run(vec![press(Key::Enter)], Modifiers::NONE);
    frames.run(vec![release(Key::Enter)], Modifiers::NONE);

    let graph = frames.app.session.graph().unwrap();
    let added = graph.nodes.iter().find(|node| node.def == "graph_instance").expect("the library graph was added");

    assert!(added.instance.as_ref().unwrap().package.starts_with("sbs://"));
    assert!(graph.connections.iter().any(|wire| wire.from == NodeId(source) && wire.to == added.id), "the dragged wire connects");

    let connected = graph.clone();
    frames.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(frames.app.session.graph().unwrap(), &before);
    frames.app.run("edit.redo", json!({})).unwrap();
    assert_eq!(frames.app.session.graph().unwrap(), &connected);
}

fn material_canvas_with_generator() -> (Frames, NodeId) {
    let mut session = new_session();
    let mut generator = materialcraft_engine::core::Graph::new("LocalGenerator");

    // A reverse drag from an image input must skip a scalar and a hidden image output
    let scalar = generator.add_node("value_processor", [0.0; 2]);
    let number = generator.add_node("output", [210.0, 0.0]);
    generator.node_mut(number).unwrap().params.insert("identifier".into(), Value::Text("number".into()));
    generator.connect(scalar, "output", number, "input").unwrap();
    let hidden = generator.add_node("output", [210.0, 105.0]);
    let output = generator.node_mut(hidden).unwrap();
    output.params.insert("identifier".into(), Value::Text("hidden".into()));
    output.port_metadata = Some(materialcraft_engine::core::GraphPortMetadata { visible_if: "false".into(), ..Default::default() }.into());
    let image = generator.add_node("output", [210.0, 210.0]);
    generator.node_mut(image).unwrap().params.insert("identifier".into(), Value::Text("image".into()));

    session.pkg.graphs.push(generator);
    let node = session.graph_mut().unwrap().add_node("blend", [0.0; 2]);
    let mut frames = Frames::new(session);
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    (frames, node)
}

#[test]
fn material_space_search_keeps_the_builtin_catalog() {
    let (mut frames, _) = material_canvas_with_generator();
    frames.click(empty(&frames), Modifiers::NONE);
    frames.run(vec![press(Key::Space)], Modifiers::NONE);
    frames.run(vec![release(Key::Space)], Modifiers::NONE);

    assert_eq!(search(&frames).unwrap().wire, None);

    let rows = candidates(&frames.app, None, "");
    assert!(rows.iter().any(|row| matches!(row.pick, SearchPick::Definition("blend"))));
    assert!(!rows.iter().any(|row| matches!(row.pick, SearchPick::Graph { .. })));
}

#[test]
fn material_wire_from_output_excludes_graphs_without_inputs() {
    let (mut frames, node) = material_canvas_with_generator();
    let from = frames.app.graph.ports.iter().find(|pin| pin.node == node && pin.output).unwrap().pos;
    let drop = empty(&frames);
    drag(&mut frames, from, drop);

    assert!(matches!(search(&frames).unwrap().wire, Some(SearchWire::From(_))));

    assert!(candidates(&frames.app, None, "LocalGenerator").is_empty());

    frames.run(vec![press(Key::Escape)], Modifiers::NONE);
    assert!(search(&frames).is_none());
    assert!(frames.app.session.history().is_empty());
}

#[test]
fn editing_the_graph_dismisses_a_pending_wire_search() {
    let (mut frames, node) = material_canvas_with_generator();
    let input = frames.app.graph.ports.iter().find(|pin| pin.node == node && !pin.output).unwrap().pos;
    let drop = empty(&frames);
    drag(&mut frames, input, drop);

    assert!(search(&frames).is_some());

    frames.app.run("graph.node.add", json!({"def":"uniform"})).unwrap();
    frames.run(Vec::new(), Modifiers::NONE);

    assert!(search(&frames).is_none());
    assert!(frames.app.session.graph().unwrap().instances().next().is_none());
}

#[test]
fn material_wire_from_input_connects_a_current_package_generator() {
    let (mut frames, node) = material_canvas_with_generator();
    let before = frames.app.session.graph().unwrap().clone();
    let input = frames.app.graph.ports.iter().find(|pin| pin.node == node && !pin.output).unwrap().clone();
    let drop = empty(&frames);
    drag(&mut frames, input.pos, drop);

    assert_eq!(search(&frames).unwrap().wire, Some(SearchWire::To((node, input.port.clone()))));

    choose(&mut frames, "LocalGenerator");

    let graph = frames.app.session.graph().unwrap();
    let wire = graph.input_of(node, &input.port).expect("the new graph feeds the dragged input");
    let instance = graph.node(wire.from).unwrap().instance.as_ref().unwrap();

    assert_eq!(wire.from_port, "image");
    assert_eq!(instance.graph, "LocalGenerator");
    assert!(instance.package.is_empty());

    let connected = graph.clone();
    frames.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(frames.app.session.graph().unwrap(), &before);
    frames.app.run("edit.redo", json!({})).unwrap();
    assert_eq!(frames.app.session.graph().unwrap(), &connected);
}

#[test]
fn material_wire_search_excludes_direct_and_transitive_graph_dependents() {
    use materialcraft_engine::{core::Graph, execute};

    let mut session = new_session();
    let active = session.graph_mut().unwrap();
    active.folder = "Folder".into();
    active.add_node("output", [200.0, 0.0]);
    let node = active.add_node("blend", [0.0; 2]);
    for name in ["DirectConsumer", "TransitiveConsumer", "Independent"] {
        let mut graph = Graph::new(name);
        graph.add_node("output", [200.0, 0.0]);
        session.pkg.graphs.push(graph);
    }

    execute(&mut session, "graph.open", &json!({"graph": "DirectConsumer"})).unwrap();
    execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Folder/New_graph"})).unwrap();
    execute(&mut session, "graph.open", &json!({"graph": "TransitiveConsumer"})).unwrap();
    execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "DirectConsumer"})).unwrap();
    execute(&mut session, "graph.open", &json!({"graph": "Folder/New_graph"})).unwrap();
    let mut frames = Frames::new(session);
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    let input = frames.app.graph.ports.iter().find(|pin| pin.node == node && !pin.output).unwrap().pos;
    let drop = empty(&frames);
    drag(&mut frames, input, drop);

    assert!(matches!(search(&frames).unwrap().wire, Some(SearchWire::To(_))));
    let graph_rows: Vec<_> = candidates(&frames.app, None, "")
        .into_iter()
        .filter_map(|row| match row.pick {
            SearchPick::Graph { package: None, graph, .. } => Some(graph),
            _ => None,
        })
        .collect();
    assert_eq!(graph_rows, ["Independent"]);
}

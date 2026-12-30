use crate::{
    MaterialCraftApp, UiState,
    function::{FunctionEditor, FunctionTarget},
    menus,
};
use materialcraft_engine::{
    core::{FunctionGraph, NodeId, PatternGraph, PatternNodeKind, Value},
    new_session,
};
use serde_json::json;

#[test]
fn embedded_function_commands_do_not_edit_the_parent_selection() {
    let mut app = MaterialCraftApp::headless(new_session(), UiState::default());
    let owner = NodeId(app.run("graph.node.add", json!({"def": "pixel_processor"})).unwrap()["id"].as_u64().unwrap());
    let target = materialcraft_engine::FunctionGraphTarget::Parameter { node: owner, parameter: "function".into() };
    app.run("graph.function.set", json!({"target": target, "function": FunctionGraph::constant(Value::Float(0.5))})).unwrap();
    app.function_editor = Some(FunctionEditor::new(app.session.graph, owner, FunctionTarget::Parameter("function".into())));
    app.session.selection = vec![owner];
    let context = egui::Context::default();

    menus::invoke(&mut app, &context, "edit.selectAll");
    menus::invoke(&mut app, &context, "edit.delete");

    let node = app.session.graph().unwrap().node(owner).expect("Delete must stay in the Function editor");
    let Value::Function(function) = &node.params["function"] else { panic!("missing function") };
    assert!(function.nodes.is_empty());
}

#[test]
fn nested_function_commands_take_priority_over_fx_map_selection() {
    let mut app = MaterialCraftApp::headless(new_session(), UiState::default());
    let owner = NodeId(app.run("graph.node.add", json!({"def": "fx_map"})).unwrap()["id"].as_u64().unwrap());
    let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let node = graph.nodes[0].id;
    graph.nodes[0].parameters.insert("patternrotation".into(), Value::Function(Box::new(FunctionGraph::constant(Value::Float(0.0)))));
    app.run("graph.pattern.set", json!({"id": owner.0, "pattern": graph})).unwrap();
    app.pattern_editor = Some(crate::pattern::PatternEditor::new(app.session.graph, owner));
    let context = egui::Context::default();
    menus::invoke(&mut app, &context, "edit.selectAll");
    app.function_editor = Some(FunctionEditor::new(app.session.graph, owner, FunctionTarget::Pattern { node, parameter: "patternrotation".into() }));
    menus::invoke(&mut app, &context, "edit.selectAll");
    let inspected = crate::control::handle(&mut app, &context, "ui.inspect", &json!({}));
    assert_eq!(inspected["result"]["subgraph"]["kind"], "function");
    menus::invoke(&mut app, &context, "edit.delete");
    let Value::PatternGraph(graph) = &app.session.graph().unwrap().node(owner).unwrap().params["pattern"] else { panic!("missing pattern") };
    assert_eq!(graph.nodes.len(), 1);
    let Value::Function(function) = &graph.nodes[0].parameters["patternrotation"] else { panic!("missing function") };
    assert!(function.nodes.is_empty());
    menus::invoke(&mut app, &context, "ui.graph.parent");
    assert!(app.function_editor.is_none());
    assert_eq!(app.pattern_editor.as_ref().unwrap().selection, vec![node]);
    menus::invoke(&mut app, &context, "ui.graph.parent");
    assert!(app.pattern_editor.is_none());
    assert_eq!(app.session.selection, vec![owner]);
}

#[test]
fn processors_edit_inline_and_return_to_the_parent_without_document_changes() {
    use super::{editor_target::EditorTarget, frames::Frames};
    for definition in ["pixel_processor", "value_processor"] {
        let mut frames = Frames::new(new_session());
        let owner = NodeId(frames.app.run("graph.node.add", json!({"def": definition})).unwrap()["id"].as_u64().unwrap());
        frames.run(Vec::new(), egui::Modifiers::NONE);
        let parent_camera = frames.app.ui.graph_camera;
        let original = frames.app.session.pkg.clone();
        let history = frames.app.session.history();
        menus::invoke(&mut frames.app, &frames.ctx, "graph.node.edit");
        for _ in 0..3 {
            frames.run(Vec::new(), egui::Modifiers::NONE);
        }
        assert_eq!(EditorTarget::resolve(&frames.app), EditorTarget::Function);
        let inspected = crate::control::handle(&mut frames.app, &frames.ctx, "ui.inspect", &json!({}));
        assert_eq!(inspected["result"]["graphView"][0], json!(frames.app.graph.view.min.x));
        assert_eq!(inspected["result"]["subgraph"]["kind"], "function");
        let point = frames.app.graph.view.left_bottom() + egui::vec2(20.0, -20.0);
        frames.click(point, egui::Modifiers::NONE);
        assert_eq!(EditorTarget::resolve(&frames.app), EditorTarget::Function);
        menus::invoke(&mut frames.app, &frames.ctx, "ui.graph.parent");
        frames.run(Vec::new(), egui::Modifiers::NONE);
        assert_eq!(EditorTarget::resolve(&frames.app), EditorTarget::Material);
        assert_eq!(frames.app.ui.graph_camera, parent_camera);
        assert_eq!(frames.app.session.selection, vec![owner]);
        assert_eq!(frames.app.session.pkg, original);
        assert_eq!(frames.app.session.history(), history);
    }
}

#[test]
fn instance_navigation_preserves_parent_view_and_material_across_renames() {
    use materialcraft_engine::core::Graph;
    let mut app = MaterialCraftApp::headless(new_session(), UiState::default());
    let owner = app.session.graph_mut().unwrap().add_node("graph_instance", [0.0; 2]);
    app.session.graph_mut().unwrap().node_mut(owner).unwrap().params.insert("graph".into(), Value::Text("Child".into()));
    app.session.pkg.graphs.push(Graph::new("Child"));
    app.session.selection = vec![owner];
    app.ui.graph_camera = crate::state::GraphCamera { pan: [123.0, -456.0], zoom: 1.5, ..Default::default() };
    let camera = app.ui.graph_camera;
    let material = app.session.material_preview.clone();
    let context = egui::Context::default();
    menus::invoke(&mut app, &context, "graph.node.edit");
    assert_eq!(app.session.graph, 1);
    assert_eq!(app.session.material_preview, material);
    assert!(menus::enabled(&app, "ui.graph.parent"));
    app.run("graph.rename", json!({"graph": 0, "name": "Renamed parent"})).unwrap();

    assert_eq!(super::graph_header::labels(&app), ["Renamed parent", "Child"]);
    menus::invoke(&mut app, &context, "ui.graph.parent");
    assert_eq!(app.session.graph, 0);
    assert_eq!(app.session.selection, vec![owner]);
    assert_eq!(app.ui.graph_camera, camera);
    assert_eq!(app.session.material_preview, material);
    assert!(!menus::enabled(&app, "ui.graph.parent"));
    menus::invoke(&mut app, &context, "graph.node.edit");
    app.run("graph.open", json!({"graph": 0})).unwrap();

    assert!(!menus::enabled(&app, "ui.graph.parent"));
}

#[test]
fn dynamic_parameter_functions_return_to_the_owning_node() {
    let mut app = MaterialCraftApp::headless(new_session(), UiState::default());
    let owner = NodeId(app.run("graph.node.add", json!({"def": "blur"})).unwrap()["id"].as_u64().unwrap());
    app.run("graph.node.function", json!({"id": owner, "param": "intensity"})).unwrap();
    super::subgraph_navigation::open_function(&mut app, owner, FunctionTarget::Dynamic("intensity".into()));
    assert_eq!(super::graph_header::labels(&app).last().unwrap(), "Intensity [Blur]");
    let context = egui::Context::default();
    menus::invoke(&mut app, &context, "edit.selectAll");
    menus::invoke(&mut app, &context, "edit.delete");
    assert!(app.session.graph().unwrap().node(owner).unwrap().functions["intensity"].nodes.is_empty());
    menus::invoke(&mut app, &context, "ui.graph.parent");
    assert_eq!(app.session.selection, vec![owner]);
    assert!(app.function_editor.is_none());
}

#[test]
fn idle_ui_frames_preserve_explicit_automation_undo_groups() {
    use super::frames::Frames;
    use egui::{Event, Modifiers, PointerButton};
    let mut frames = Frames::new(new_session());
    frames.app.run("file.new", json!({"kind": "function"})).unwrap();
    let added = frames.app.run("graph.function.edit", json!({"edit": {"action": "add", "operation": "const_float1", "at": [0, 0]}})).unwrap();
    let id = added["id"].as_u64().unwrap();
    frames.run(Vec::new(), Modifiers::NONE);
    frames.app.session.reset_history();
    for value in [1.0, 2.0, 3.0] {
        frames.app.run("graph.function.edit", json!({"merge": true, "edit": {"action": "value", "id": id, "value": Value::Float(value)}})).unwrap();
        frames.run(Vec::new(), Modifiers::NONE);
    }
    assert_eq!(frames.app.session.history().len(), 1);
    frames.app.run("edit.finish", json!({})).unwrap();
    let position = frames.app.graph.view.left_bottom() + egui::vec2(20.0, -20.0);
    frames.run(
        vec![Event::PointerMoved(position), Event::PointerButton { pos: position, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }],
        Modifiers::NONE,
    );
    frames.app.run("graph.function.edit", json!({"merge": true, "edit": {"action": "value", "id": id, "value": Value::Float(4.0)}})).unwrap();
    frames.run(vec![Event::PointerButton { pos: position, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
    frames.app.run("graph.function.edit", json!({"merge": true, "edit": {"action": "value", "id": id, "value": Value::Float(5.0)}})).unwrap();
    assert_eq!(frames.app.session.history().len(), 2);
}

#[test]
fn parent_dimensions_share_the_quick_node_row_and_reset_with_one_undo() {
    use super::frames::Frames;
    use egui::{Modifiers, accesskit::Role};

    let mut frames = Frames::new(new_session());

    // A narrower toolbar folds the parent size
    frames.size.x = 2400.0;
    frames.run(Vec::new(), Modifiers::NONE);
    frames.run(Vec::new(), Modifiers::NONE);
    let pick = |frames: &mut Frames, axis: &str, value: &str| {
        let field = frames.rect_of(Role::ComboBox, axis);
        frames.click(field.center(), Modifiers::NONE);
        let option = frames.rect_of(Role::ListBoxOption, value);
        frames.click(option.center(), Modifiers::NONE);
    };

    let size = |frames: &Frames| frames.app.session.graph().unwrap().size_px();
    let lock = frames.rect_of(Role::Button, "Lock parent width and height");
    let reset = frames.rect_of(Role::Button, "Reset to default value");
    let width = frames.rect_of(Role::ComboBox, "Parent width");
    let height = frames.rect_of(Role::ComboBox, "Parent height");
    let blur = frames.rect_of(Role::Button, "Blur");
    assert!(width.right() <= lock.left() && lock.right() <= height.left() && height.right() <= reset.left());
    assert!([width, lock, height, reset].iter().all(|rect| rect.y_range().contains(blur.center().y)));
    assert!(frames.app.ui.parent_size_linked);
    pick(&mut frames, "Parent height", "128");
    assert_eq!(size(&frames), [128, 128]);
    frames.click(lock.center(), Modifiers::NONE);
    pick(&mut frames, "Parent width", "512");
    assert_eq!(size(&frames), [512, 128]);
    frames.click(reset.center(), Modifiers::NONE);

    assert_eq!(size(&frames), [256, 256]);
    frames.app.session.undo().unwrap();

    assert_eq!(size(&frames), [512, 128]);
    frames.run(Vec::new(), Modifiers::NONE);
    frames.click(lock.center(), Modifiers::NONE);

    assert_eq!(size(&frames), [512, 512]);
}

#[test]
fn two_parent_size_picks_stay_two_undo_steps() {
    use super::frames::Frames;
    let mut frames = Frames::new(new_session());
    frames.app.run("graph.size", json!({"log2": [10, 10]})).unwrap();

    // A narrower toolbar folds the parent size
    frames.size.x = 2400.0;
    frames.run(Vec::new(), egui::Modifiers::NONE);
    frames.run(Vec::new(), egui::Modifiers::NONE);
    let lock = frames.rect_of(egui::accesskit::Role::Button, "Lock parent width and height");
    frames.click(lock.center(), egui::Modifiers::NONE);
    let before = frames.app.session.history().len();
    let width = frames.rect_of(egui::accesskit::Role::ComboBox, "Parent width");
    frames.click(width.center(), egui::Modifiers::NONE);
    let option = frames.rect_of(egui::accesskit::Role::ListBoxOption, "512");
    frames.click(option.center(), egui::Modifiers::NONE);
    let width = frames.rect_of(egui::accesskit::Role::ComboBox, "Parent width");
    frames.click(width.center(), egui::Modifiers::NONE);
    let option = frames.rect_of(egui::accesskit::Role::ListBoxOption, "256");
    frames.click(option.center(), egui::Modifiers::NONE);

    assert_eq!(frames.app.session.history().len(), before + 2);
    frames.app.session.undo().unwrap();

    assert_eq!(frames.app.session.graph().unwrap().size, [9, 10]);
}

#[test]
fn undo_closes_an_embedded_editor_when_its_owning_graph_changes() {
    let mut app = MaterialCraftApp::headless(new_session(), UiState::default());
    let owner = NodeId(app.run("graph.node.add", json!({"def": "pixel_processor"})).unwrap()["id"].as_u64().unwrap());
    app.run("graph.duplicate", json!({})).unwrap();
    app.session.reset_history();
    app.run("graph.open", json!({"graph": 0})).unwrap();
    app.run("graph.size", json!({"log2": [8, 8]})).unwrap();
    app.run("graph.open", json!({"graph": 1})).unwrap();
    app.function_editor = Some(FunctionEditor::new(app.session.graph, owner, FunctionTarget::Parameter("function".into())));
    let context = egui::Context::default();
    menus::invoke(&mut app, &context, "edit.selectAll");
    menus::invoke(&mut app, &context, "edit.undo");
    assert_eq!(app.session.graph, 0);
    assert!(app.function_editor.is_none());
    for graph in &app.session.pkg.graphs {
        let node = graph.node(owner).unwrap();
        assert!(!matches!(node.params.get("function"), Some(Value::Function(graph)) if graph.nodes.is_empty()));
    }
}

#[test]
fn large_duplicate_selects_the_new_nodes_and_rejected_paste_keeps_that_selection() {
    let mut app = MaterialCraftApp::headless(new_session(), UiState::default());
    app.run("file.new", json!({"kind": "function"})).unwrap();
    let mut graph = FunctionGraph::default();
    for _ in 0..2049 {
        graph.add("passthrough", &[], None);
    }
    app.run("graph.function.set", json!({"function": graph})).unwrap();
    app.function_editor = Some(FunctionEditor::standalone(app.session.graph));
    let context = egui::Context::default();
    menus::invoke(&mut app, &context, "edit.selectAll");
    let before = app.function_editor.as_ref().unwrap().selection.clone();
    menus::invoke(&mut app, &context, "edit.duplicate");
    let duplicated = app.function_editor.as_ref().unwrap().selection.clone();
    assert_eq!(duplicated.len(), before.len());
    assert!(duplicated.iter().min() > before.iter().max());
    let nodes = 2 * before.len();
    assert_eq!(app.session.graph().unwrap().function.as_ref().unwrap().nodes.len(), nodes);

    menus::invoke(&mut app, &context, "edit.copy");
    let Some(materialcraft_engine::EmbeddedClipboard::Function { nodes: copied, .. }) = &mut app.session.embedded_clipboard else {
        panic!("expected function clipboard");
    };
    copied[1].id = copied[0].id;
    menus::invoke(&mut app, &context, "edit.paste");
    assert_eq!(app.function_editor.as_ref().unwrap().selection, duplicated);
    assert_eq!(app.session.graph().unwrap().function.as_ref().unwrap().nodes.len(), nodes);
}

#[test]
fn properties_and_library_follow_the_active_embedded_function() {
    use super::{editor_target::EditorTarget, frames::Frames};
    let mut frames = Frames::new(new_session());
    let owner = NodeId(frames.app.run("graph.node.add", json!({"def": "pixel_processor"})).unwrap()["id"].as_u64().unwrap());
    let target = materialcraft_engine::FunctionGraphTarget::Parameter { node: owner, parameter: "function".into() };
    frames.app.run("graph.function.set", json!({"target": target, "function": FunctionGraph::constant(Value::Float(0.5))})).unwrap();
    frames.app.function_editor = Some(FunctionEditor::new(frames.app.session.graph, owner, FunctionTarget::Parameter("function".into())));
    menus::invoke(&mut frames.app, &frames.ctx, "edit.selectAll");
    assert_eq!(EditorTarget::resolve(&frames.app), EditorTarget::Function);
    let label = materialcraft_engine::nodes::function::definition("const_float1").unwrap().label;
    assert!(crate::properties::title(&frames.app).starts_with(label));
    frames.app.ui.library_search.clear();
    let mut output = frames
        .ctx
        .run_ui(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 800.0))), ..Default::default() }, |ui| {
            crate::library::show(&mut frames.app, ui)
        });
    output.textures_delta.clear();
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text.contains("Search functions"))));
    menus::invoke(&mut frames.app, &frames.ctx, "ui.graph.parent");
    assert_eq!(EditorTarget::resolve(&frames.app), EditorTarget::Material);
    assert!(crate::properties::title(&frames.app).starts_with("Pixel processor"));
}

#[test]
fn standalone_function_creation_keeps_selection_after_the_next_frame() {
    use super::frames::Frames;
    let mut frames = Frames::new(new_session());
    frames.app.run("file.new", json!({"kind": "function"})).unwrap();
    frames.run(Vec::new(), egui::Modifiers::NONE);
    let mut editor = frames.app.function_editor.take().unwrap();
    editor.edit(&mut frames.app, materialcraft_engine::FunctionEdit::Add { operation: "const_float1".into(), at: [0.0; 2], snap: false }, false);
    let selected = editor.selection.clone();
    frames.app.function_editor = Some(editor);
    frames.run(Vec::new(), egui::Modifiers::NONE);
    assert!(!selected.is_empty());
    assert_eq!(frames.app.function_editor.as_ref().unwrap().selection, selected);
    menus::invoke(&mut frames.app, &frames.ctx, "edit.delete");
    menus::invoke(&mut frames.app, &frames.ctx, "edit.undo");
    frames.run(Vec::new(), egui::Modifiers::NONE);
    assert_eq!(frames.app.function_editor.as_ref().unwrap().selection, selected);
}

#[test]
fn fx_map_menu_set_as_root_moves_the_root() {
    let mut app = MaterialCraftApp::headless(new_session(), UiState::default());
    let owner = NodeId(app.run("graph.node.add", json!({"def": "fx_map"})).unwrap()["id"].as_u64().unwrap());
    let graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let root = graph.root;
    app.run("graph.pattern.set", json!({"id": owner.0, "pattern": graph})).unwrap();
    app.pattern_editor = Some(crate::pattern::PatternEditor::new(app.session.graph, owner));
    let context = egui::Context::default();
    super::actions::invoke(&mut app, &context, "ui.pattern.add", &json!({"kind": PatternNodeKind::Quadrant.native_id(), "at": [100.0, 0.0]}));
    let Value::PatternGraph(added) = &app.session.graph().unwrap().node(owner).unwrap().params["pattern"] else { panic!("missing pattern") };
    let other = added.nodes.iter().map(|node| node.id).find(|id| Some(*id) != root).expect("the added node");

    // The context menu's row fires this command with the selected node
    crate::commands::run(&mut app, &context, &craft_menu::CommandRef::with_params("ui.pattern.setRoot", json!({"id": other})));
    let Value::PatternGraph(graph) = &app.session.graph().unwrap().node(owner).unwrap().params["pattern"] else { panic!("missing pattern") };
    assert_eq!(graph.root, Some(other));
}

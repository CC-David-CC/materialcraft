use egui::vec2;
use materialcraft_engine::core::NodeId;
use serde_json::json;

use super::frames::Frames;
use crate::MaterialCraftApp;

/// Three primitive nodes framed on screen
fn three_nodes() -> (Frames, [NodeId; 3]) {
    let mut s = materialcraft_engine::sample_session();
    materialcraft_engine::execute(&mut s, "file.new", &json!({"template": "empty", "size": 256})).unwrap();
    let ids = ["uniform", "uniform", "channels_shuffle"].iter().enumerate().map(|(i, def)| {
        let added = materialcraft_engine::execute(&mut s, "graph.node.add", &json!({"def": def, "at": [i as f32 * 300.0, 0.0]})).unwrap();
        NodeId(added["id"].as_u64().unwrap())
    });
    let ids: [NodeId; 3] = ids.collect::<Vec<_>>().try_into().unwrap();
    s.selection.clear();
    (Frames::new(s), ids)
}

#[test]
fn a_reference_with_many_outputs_keeps_distinct_labels_and_room_when_stacked() {
    use materialcraft_engine::core::{GraphInstance, GraphPort};
    let mut session = materialcraft_engine::new_session();
    let graph = session.graph_mut().unwrap();
    let reference = graph.add_node("graph_instance", [0.0, 0.0]);
    let other = graph.add_node("uniform", [240.0, 30.0]);
    let labels: Vec<_> = (0..12).map(|i| format!("Channel {i}")).collect();
    graph.node_mut(reference).unwrap().instance = Some(GraphInstance {
        package: String::new(),
        graph: "Channels".into(),
        label: String::new(),
        inputs: vec![GraphPort { identifier: "Source".into(), type_code: 1 }],
        outputs: labels.iter().map(|label| GraphPort { identifier: label.clone(), type_code: 1 }).collect(),
        defaults: Default::default(),
    });

    let mut frames = Frames::new(session);
    frames.app.ui.frame_all = true;
    frames.app.ui.prefs.display_connector_names = true;
    let bounds = |frames: &Frames, id: NodeId| frames.app.graph.rects.iter().find(|(node, _)| *node == id).unwrap().1;
    for _ in 0..4 {
        frames.run(Vec::new(), egui::Modifiers::NONE);
    }
    let card = bounds(&frames, reference);
    assert!(card.height() > card.width());
    assert!(frames.app.graph.view.contains_rect(card));
    frames.run(vec![egui::Event::PointerMoved(card.center())], egui::Modifiers::NONE);
    let names: Vec<_> = labels.iter().map(|label| frames.canvas_runs.iter().find(|(name, ..)| name == label).unwrap().1).collect();
    assert!(names.windows(2).all(|pair| pair[0].bottom() < pair[1].top()), "{names:?}");

    frames.app.run("graph.align", json!({"ids":[reference.0, other.0], "mode":"left", "stack":true})).unwrap();
    frames.run(Vec::new(), egui::Modifiers::NONE);
    assert!(bounds(&frames, reference).bottom() < bounds(&frames, other).top());
}

#[test]
fn selection_and_dragging_keep_the_2d_view_on_its_chosen_source() {
    let (mut frames, [noise, checker, split]) = three_nodes();

    // Shown explicitly first (a double-click, an output port or "View in 2D view")
    frames.app.run("view.2d", json!({"node": noise.0}));
    assert_eq!(frames.shown(), Some(noise));
    let at = frames.center(checker);
    frames.click(at, egui::Modifiers::NONE);
    assert_eq!(frames.app.session.selection, vec![checker]);
    assert_eq!(frames.app.session.view2d.node, Some(noise));
    assert_eq!(frames.shown(), Some(noise));

    // Selecting the displayed node again also leaves the image alone
    let at = frames.center(noise);
    frames.click(at, egui::Modifiers::NONE);
    assert_eq!(frames.app.session.view2d.node, Some(noise));
    assert_eq!(frames.shown(), Some(noise));

    // The platform command modifier changes only the selection
    let at = frames.center(checker);
    frames.click(at, egui::Modifiers::COMMAND);
    assert_eq!(frames.app.session.selection, vec![noise, checker]);
    assert_eq!(frames.shown(), Some(noise));
    frames.app.session.selection = vec![noise, checker];
    frames.app.run("view.2d", json!({"node": checker.0}));
    frames.click(frames.center(noise), egui::Modifiers::COMMAND);
    assert_eq!(frames.app.session.selection, vec![checker]);
    assert_eq!(frames.shown(), Some(checker));

    frames.app.run("view.2d", json!({"node": noise.0}));
    let from = frames.center(checker);
    let before = frames.app.session.graph().unwrap().node(checker).unwrap().pos;
    frames.run(vec![egui::Event::PointerMoved(from)], egui::Modifiers::NONE);
    frames.run(
        vec![egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }],
        egui::Modifiers::NONE,
    );
    for step in 1..=8 {
        frames.run(vec![egui::Event::PointerMoved(from + vec2(5.0 * step as f32, 0.0))], egui::Modifiers::NONE);
    }
    frames.run(
        vec![egui::Event::PointerButton {
            pos: from + vec2(40.0, 0.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
        egui::Modifiers::NONE,
    );
    let after = frames.app.session.graph().unwrap().node(checker).unwrap().pos;

    assert_ne!(after, before);
    assert_eq!(frames.shown(), Some(noise));

    frames.app.run("view.2d", json!({"node": split.0, "port": 2}));
    frames.click(frames.center(split), egui::Modifiers::NONE);
    assert_eq!((frames.app.session.view2d.node, frames.app.session.view2d.port), (Some(split), 2));
    frames.click(frames.center(noise), egui::Modifiers::NONE);
    assert_eq!(crate::view2d::active_target(&frames.app), Some((split, 2)));
    frames.click(frames.center(checker), egui::Modifiers::ALT);
    assert_eq!(frames.shown(), Some(checker));
}

#[test]
fn selection_preserves_the_initial_2d_image_before_an_explicit_preview() {
    let (mut frames, [first, second, ..]) = three_nodes();
    frames.app.run("graph.select", json!({"ids":[first]})).unwrap();
    frames.run(Vec::new(), egui::Modifiers::NONE);
    assert_eq!(frames.shown(), Some(first));
    frames.click(frames.center(second), egui::Modifiers::NONE);
    assert_eq!(frames.app.session.selection, [second]);
    assert_eq!(frames.shown(), Some(first));
    frames.app.run("graph.select", json!({"ids":[]})).unwrap();
    assert_eq!(crate::view2d::active_target(&frames.app), Some((first, 0)));
}

#[test]
fn initial_preview_does_not_require_painting_the_image_panel() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    let source = app.run("graph.node.add", json!({"def":"uniform"})).unwrap()["id"].clone();
    let output = app.run("graph.node.add", json!({"def":"output","connectFrom":{"node":source}})).unwrap()["id"].clone();
    app.session.cook();
    let ctx = egui::Context::default();
    MaterialCraftApp::install_headless_runtime(&ctx, None).unwrap();

    app.step(&ctx);
    app.run("graph.select", json!({"ids":[source]})).unwrap();

    assert_eq!(app.session.view2d_target(), Some((NodeId(output.as_u64().unwrap()), 0)));
}

#[test]
fn preview_clicks_respect_the_circular_dot_body() {
    let (mut frames, [source, ..]) = three_nodes();
    let dot = NodeId(frames.app.run("graph.node.add", json!({"def":"dot","at":[150, 180]})).unwrap()["id"].as_u64().unwrap());
    frames.app.run("view.2d", json!({"node":source})).unwrap();
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), egui::Modifiers::NONE);
    let rect = frames.app.graph.rects.iter().find(|(id, _)| *id == dot).unwrap().1;
    let corner = rect.left_top().lerp(rect.center(), 0.1);

    frames.click(corner, egui::Modifiers::ALT);
    assert_eq!(frames.app.session.view2d.node, Some(source));

    frames.click(rect.center(), egui::Modifiers::ALT);
    assert_eq!(frames.app.session.view2d.node, Some(dot));
}

#[test]
fn clicked_wires_swap_with_x_and_delete_together() {
    let mut frames = Frames::new(materialcraft_engine::sample_session());
    frames.app.run("file.new", json!({"template": "empty"}));
    let id = |v: Option<serde_json::Value>| v.and_then(|v| v["id"].as_u64()).unwrap();
    let a = id(frames.app.run("graph.node.add", json!({"def": "uniform", "at": [0, -150]})));
    let b = id(frames.app.run("graph.node.add", json!({"def": "uniform", "at": [0, 150]})));
    let blend = id(frames.app.run("graph.node.add", json!({"def": "blend", "at": [450, 0]})));
    frames.app.run("graph.connect", json!({"from": a, "to": blend, "toPort": "foreground"}));
    frames.app.run("graph.connect", json!({"from": b, "to": blend, "toPort": "background"}));
    for _ in 0..3 {
        frames.run(Vec::new(), egui::Modifiers::NONE);
    }
    let mid = |frames: &Frames, port: &str| {
        frames.app.graph.wires.iter().find(|(w, _)| w.0.0 == blend && w.1 == port).map(|(_, c)| Frames::wire_midpoint(c)).unwrap()
    };
    frames.click(mid(&frames, "foreground"), egui::Modifiers::NONE);
    frames.click(mid(&frames, "background"), egui::Modifiers::SHIFT);
    assert_eq!(frames.app.graph.selected_wire_refs().len(), 2);
    let key = |k| egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let src = |app: &MaterialCraftApp, port: &str| app.session.graph().unwrap().input_of(NodeId(blend), port).unwrap().from.0;
    frames.run(vec![key(egui::Key::X)], egui::Modifiers::NONE);
    assert_eq!((src(&frames.app, "foreground"), src(&frames.app, "background")), (b, a));
    // Still selected: X again swaps back
    frames.run(vec![key(egui::Key::X)], egui::Modifiers::NONE);
    assert_eq!((src(&frames.app, "foreground"), src(&frames.app, "background")), (a, b));

    frames.app.run("graph.connect", json!({"from": a, "to": blend, "toPort": "background"})).unwrap();
    let package = frames.app.session.pkg.clone();
    let history = frames.app.session.history();
    assert!(!crate::menus::enabled(&frames.app, "graph.wire.swap"));
    frames.run(vec![key(egui::Key::X)], egui::Modifiers::NONE);
    crate::menus::invoke(&mut frames.app, &frames.ctx, "graph.wire.swap");
    assert_eq!(frames.app.session.pkg, package);
    assert_eq!(frames.app.session.history(), history);

    frames.run(vec![key(egui::Key::Delete)], egui::Modifiers::NONE);
    assert!(frames.app.session.graph().unwrap().connections.is_empty());
    assert!(frames.app.graph.selected_wire_refs().is_empty());
}

/// Two joined nodes dragged together fast past the canvas's edge and let go stay drawn where the canvas maps them:
/// every card's title is painted at the top of the place the canvas published for it, as its wires and size caption
/// are. The graph's node list once scrolled itself under the canvas, leaving the cards away from their wires.
#[test]
fn a_fast_drag_of_joined_nodes_keeps_every_card_on_its_wires() {
    use egui::{Event, Modifiers, PointerButton, Pos2};
    let mut frames = Frames::new(materialcraft_engine::new_session());
    let mut pairs = Vec::new();
    for row in 0..6 {
        let y = row as f32 * 200.0;
        let from = NodeId(frames.app.run("graph.node.add", json!({"def": "uniform", "at": [0.0, y]})).unwrap()["id"].as_u64().unwrap());
        let to = NodeId(frames.app.run("graph.node.add", json!({"def": "blur", "at": [320.0, y]})).unwrap()["id"].as_u64().unwrap());
        frames.app.run("graph.connect", json!({"from": from.0, "to": to.0})).unwrap();
        pairs.push((from, to));
    }
    frames.app.ui.frame_all = true;
    for _ in 0..4 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
    let on_cards = |frames: &Frames, when: &str| {
        let view = frames.app.graph.view;
        for (id, card) in frames.app.graph.rects.iter().filter(|(_, card)| view.contains_rect(*card)) {
            let titled =
                frames.canvas_runs.iter().any(|(_, run, ..)| card.x_range().contains(run.center().x) && (run.top() - card.top()).abs() < card.height() * 0.25);

            assert!(titled, "{when}: node {id:?}'s title is painted at the top of its card {card:?}: {:?}", frames.canvas_runs);
        }
    };
    on_cards(&frames, "at rest");

    let (a, b) = pairs[0];
    frames.app.run("graph.select", json!({"ids": [a.0, b.0]})).unwrap();
    frames.run(Vec::new(), Modifiers::NONE);
    let start = frames.center(a);
    let bottom = Pos2::new(start.x, frames.app.graph.view.bottom() + 40.0);
    let top = Pos2::new(start.x + 60.0, frames.app.graph.view.top() + 10.0);
    frames.time += 1.0;
    frames.run(vec![Event::PointerMoved(start)], Modifiers::NONE);
    frames.run(vec![Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }], Modifiers::NONE);
    for at in [start.lerp(bottom, 0.5), bottom, bottom, bottom, top, top, top, start + vec2(80.0, 40.0)] {
        frames.run(vec![Event::PointerMoved(at)], Modifiers::NONE);
    }
    let end = start + vec2(80.0, 40.0);
    frames.run(vec![Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
    for _ in 0..4 {
        frames.run(Vec::new(), Modifiers::NONE);
    }

    // Move off the canvas so hover cannot hide a standard card title
    frames.run(vec![Event::PointerGone], Modifiers::NONE);
    on_cards(&frames, "after the drag");
}

/// Fit Layers frames the nodes as Fit on Screen does: the same graph units around them, and the same zoom.
#[test]
fn fit_layers_leaves_what_fit_on_screen_leaves() {
    use craft_behavior::kurbo::Rect;

    let layers = Rect::new(0.0, 0.0, 300.0, 100.0);
    let room = vec2(800.0, 600.0);
    let frame = super::canvas::layers_frame(layers, room);
    assert_eq!(frame.center(), layers.center());
    // The framework fits the frame inside the room less its fixed margin on each side
    let zoom_of_frame = (f64::from(room.x) - 40.0) / frame.width();
    let zoom_of_padded = f64::from(room.x) / (layers.width() + 2.0 * super::canvas::FIT_PAD);
    assert!((zoom_of_frame - zoom_of_padded).abs() < 1e-9, "{zoom_of_frame} against {zoom_of_padded}");
    assert!(frame.width() > layers.width(), "the frame has room around the nodes");
}

#[test]
fn selecting_a_node_ends_the_graph_inspection_started_in_the_explorer() {
    let (mut f, [noise, checker, _]) = three_nodes();
    let inspect_graph = |f: &mut Frames| {
        let target = crate::explorer::ExplorerTarget::Graph { document: f.app.session.document_id, index: f.app.session.graph };
        crate::explorer::select(&mut f.app, target);
        f.run(Vec::new(), egui::Modifiers::NONE);

        assert!(f.app.inspected_graph.is_some(), "an inspection stands while the selection is unchanged");
    };

    inspect_graph(&mut f);
    f.app.run("graph.select", json!({"ids": [noise.0]}));
    f.run(Vec::new(), egui::Modifiers::NONE);

    assert_eq!(f.app.session.selection, vec![noise]);
    assert!(f.app.inspected_graph.is_none());

    inspect_graph(&mut f);
    f.app.inspected_folder = Some((f.app.session.document_id, "Folder".into()));
    let at = f.center(checker);
    f.click(at, egui::Modifiers::NONE);

    assert_eq!(f.app.session.selection, vec![checker]);
    assert!(f.app.inspected_graph.is_none() && f.app.inspected_folder.is_none());
}

#[test]
fn an_inspection_an_explorer_action_requests_after_activating_a_package_is_kept() {
    let (mut f, [noise, ..]) = three_nodes();
    let source = f.app.session.document_id;
    f.app.run("graph.select", json!({"ids": [noise.0]}));
    f.run(Vec::new(), egui::Modifiers::NONE);

    // The other package, with no selection, is the active one; the source keeps its selected node
    f.app.run("file.newPackage", json!({"name": "Other"}));
    f.run(Vec::new(), egui::Modifiers::NONE);

    assert!(f.app.session.document_id != source && f.app.session.selection.is_empty());

    crate::explorer::invoke(&mut f.app, &f.ctx, crate::explorer::ExplorerTarget::Package { document: source }, "folder.create").unwrap();
    f.run(Vec::new(), egui::Modifiers::NONE);

    assert!(!f.app.session.selection.is_empty(), "the activated package keeps its selection");
    assert!(f.app.inspected_folder.is_some(), "the new folder stays inspected");
}

#[test]
fn material_multi_selection_keeps_inspection_without_a_corner_marker() {
    let (mut frames, [first, second, _]) = three_nodes();
    frames.app.run("graph.select", json!({"ids": [first, second]})).unwrap();

    assert!(!frames.paints_inspected_marker(first));
    assert!(!frames.paints_inspected_marker(second));
    assert_eq!(frames.app.graph.inspected_node, Some(first));

    let document = frames.app.session.document_id;
    crate::explorer::select(&mut frames.app, crate::explorer::ExplorerTarget::Package { document });

    assert!(!frames.paints_inspected_marker(first));
    assert_eq!(frames.app.session.selection, [first, second]);

    frames.app.clear_inspection();
    let target = materialcraft_engine::GraphTarget::active(&frames.app.session);
    crate::properties::inspect_graph(&mut frames.app, target);

    assert!(crate::properties::toggle_pin(&mut frames.app));
    frames.app.clear_inspection();

    assert!(!frames.paints_inspected_marker(first));
}

#[test]
fn function_multi_selection_keeps_inspection_without_a_corner_marker() {
    use materialcraft_engine::core::{FunctionGraph, Value};

    let mut frames = Frames::new(materialcraft_engine::new_session());
    frames.app.run("file.new", json!({"kind": "function"})).unwrap();
    let mut graph = FunctionGraph::default();
    let first = graph.add("const_float1", &[], Some(Value::Float(0.25)));
    let second = graph.add("const_float1", &[], Some(Value::Float(0.5)));
    frames.app.run("graph.function.set", json!({"function": graph})).unwrap();
    frames.app.run("graph.select", json!({"ids": [first, second]})).unwrap();
    frames.run(Vec::new(), egui::Modifiers::NONE);

    assert!(!frames.paints_inspected_marker(NodeId(u64::from(first))));
    assert!(!frames.paints_inspected_marker(NodeId(u64::from(second))));
    assert_eq!(frames.app.function_editor.as_ref().unwrap().inspected_node, Some(first));

    crate::view3d::inspect(&mut frames.app, crate::view3d::Subject::Camera);

    assert!(!frames.paints_inspected_marker(NodeId(u64::from(first))));
    assert_eq!(crate::view3d::inspected(&frames.app), Some(crate::view3d::Subject::Camera));
}

#[test]
fn pattern_multi_selection_keeps_inspection_without_a_corner_marker() {
    use materialcraft_engine::core::{PatternGraph, PatternNodeKind};

    let mut frames = Frames::new(materialcraft_engine::new_session());
    let owner = NodeId(frames.app.run("graph.node.add", json!({"def": "fx_map"})).unwrap()["id"].as_u64().unwrap());
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let first = pattern.nodes[0].id;
    let second = pattern.add(PatternNodeKind::Quadrant).unwrap();
    frames.app.run("graph.pattern.set", json!({"id": owner, "pattern": pattern})).unwrap();
    frames.app.pattern_editor = Some(crate::pattern::PatternEditor::new(frames.app.session.graph, owner));
    frames.app.run("graph.select", json!({"pattern": owner, "ids": [first, second]})).unwrap();
    frames.run(Vec::new(), egui::Modifiers::NONE);

    assert!(!frames.paints_inspected_marker(NodeId(u64::from(first))));
    assert!(!frames.paints_inspected_marker(NodeId(u64::from(second))));
    assert_eq!(frames.app.pattern_editor.as_ref().unwrap().inspected_node, Some(first));

    crate::view3d::inspect(&mut frames.app, crate::view3d::Subject::Camera);

    assert!(!frames.paints_inspected_marker(NodeId(u64::from(first))));
    assert_eq!(crate::view3d::inspected(&frames.app), Some(crate::view3d::Subject::Camera));
}

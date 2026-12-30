use craft_behavior::CursorIcon;
use craft_ui::runtime::cursor;
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use materialcraft_engine::{core::NodeId, new_session};
use serde_json::json;

use super::frames::Frames;
use crate::{MaterialCraftApp, UiState, menus};

fn drag(frames: &mut Frames, from: Pos2, to: Pos2) {
    drag_with(frames, from, to, Modifiers::NONE);
}

fn drag_with(frames: &mut Frames, from: Pos2, to: Pos2, modifiers: Modifiers) {
    frames.run(vec![Event::PointerMoved(from)], modifiers);
    frames.run(vec![Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers }], modifiers);
    for step in 1..=8 {
        frames.run(vec![Event::PointerMoved(from.lerp(to, step as f32 / 8.0))], modifiers);
    }
    frames.run(vec![Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers }], modifiers);
    // The first frame resolves the target; the next delivers, then the source and canvas publish the committed graph.
    frames.run(Vec::new(), Modifiers::NONE);
    frames.run(Vec::new(), Modifiers::NONE);
}

#[test]
fn output_port_drags_branch_to_two_fresh_processors() {
    let mut frames = Frames::new(new_session());
    let mut ids = Vec::new();
    for (definition, position) in [("input_value", [0, 64]), ("value_processor", [320, 0]), ("value_processor", [320, 256])] {
        ids.push(NodeId(frames.app.run("graph.node.add", json!({"def": definition, "at": position})).unwrap()["id"].as_u64().unwrap()));
    }
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    for target in &ids[1..] {
        let source = frames.app.graph.ports.iter().find(|port| port.node == ids[0] && port.output).unwrap().pos;
        let destination = frames.app.graph.ports.iter().find(|port| port.node == *target && port.port == "value1").unwrap().pos;
        drag(&mut frames, source, destination);
    }
    let graph = frames.app.session.graph().unwrap();
    assert_eq!(graph.connections.len(), 2);
    assert!(graph.connections.iter().all(|wire| wire.from == ids[0]));
}

#[test]
fn a_wire_released_outside_overlapping_cards_finds_the_nearer_socket() {
    let mut frames = Frames::new(new_session());
    let mut add = |def, x| NodeId(frames.app.run("graph.node.add", json!({"def":def,"at":[x,0],"snapToGrid":false})).unwrap()["id"].as_u64().unwrap());
    let source = add("uniform", 0);
    let near = add("blur", 320);
    let far = add("blur", 321);
    frames.app.ui.frame_all = true;
    for _ in 0..4 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
    let socket = |id| frames.app.graph.ports.iter().find(|port| port.node == id && port.output == (id == source)).unwrap().pos;
    let (output, first, last) = (socket(source), socket(near), socket(far));
    let radius = frames.app.graph.port_radius;
    let from = output + vec2(radius * 0.8, 0.0);
    let at = first - vec2(radius * 0.6, 0.0);
    assert!(at.distance(first) < at.distance(last) && at.distance(last) < radius, "{at:?} {first:?} {last:?} {radius}");
    drag(&mut frames, from, at);
    let wires = &frames.app.session.graph().unwrap().connections;
    assert!(wires.iter().any(|wire| wire.from == source && wire.to == near), "{from:?} -> {at:?} {first:?} {last:?} {radius}, wires {wires:?}");
}

/// Guards the new-graph view: an empty graph opens at the default camera, with the graph origin near the canvas's
/// top left, and a resize keeps it there (the canvas keeps a view's centre, the graph camera its top left).
#[test]
fn a_new_empty_graph_opens_with_its_origin_at_the_top_left() {
    let mut frames = Frames::new(new_session());
    frames.app.run("graph.node.add", json!({"def": "uniform", "at": [2000, 2000]}));
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    frames.app.run("package.closeAll", json!({"discard": true}));
    frames.app.run("file.new", json!({"template": "empty", "name": "New_graph"}));
    frames.run(Vec::new(), Modifiers::NONE);
    let node = NodeId(frames.app.run("graph.node.add", json!({"def": "curve", "at": [0, 0]})).unwrap()["id"].as_u64().unwrap());
    // A resize keeps the graph's top left where it is, as in production, not the view's centre.
    frames.size = vec2(1200.0, 1180.0);
    frames.run(Vec::new(), Modifiers::NONE);
    frames.run(Vec::new(), Modifiers::NONE);
    let canvas = frames.app.graph.view;
    let card = frames.app.graph.rects.iter().find(|(id, _)| *id == node).map(|(_, rect)| *rect).expect("the node is on screen");
    assert!(canvas.contains_rect(card), "the node {card:?} lies inside the canvas {canvas:?}");
    assert!(card.max.x < canvas.center().x && card.max.y < canvas.center().y, "the node {card:?} sits in the top-left quarter of {canvas:?}");
}

fn right_click(frames: &mut Frames, pos: Pos2) {
    frames.run(vec![Event::PointerMoved(pos)], Modifiers::NONE);
    for pressed in [true, false] {
        frames.run(vec![Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }], Modifiers::NONE);
    }
    for _ in 0..3 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
}

#[test]
fn right_click_in_a_frame_keeps_the_selected_nodes_and_opens_the_node_menu() {
    for def in ["uniform", "dot"] {
        let mut frames = Frames::new(new_session());
        let [node, other] = [(def, [64, 96]), ("blur", [320, 32])]
            .map(|(def, at)| NodeId(frames.app.run("graph.node.add", json!({"def":def, "at":at})).unwrap()["id"].as_u64().unwrap()));
        frames.app.run("graph.frame.add", json!({"rect":[0, 0, 512, 256]})).unwrap();
        frames.app.run("graph.select", json!({"ids":[node, other]})).unwrap();
        frames.app.ui.frame_all = true;
        frames.run(Vec::new(), Modifiers::NONE);
        let pos = frames.center(node);

        assert!(frames.app.graph.frames[0].1.contains(pos));
        right_click(&mut frames, pos);
        assert_eq!(frames.app.session.annotation_selection, None, "{def}");
        assert_eq!(frames.app.session.selection, [other, node], "{def}");
        assert_eq!(frames.app.graph.inspected_node, Some(node), "Properties keeps the first selected node");
        assert!(has_menu_row(&frames, "Edit graph"), "{def}");

        for pressed in [true, false] {
            frames.run(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
        }
        let blank = frames.app.graph.frames[0].1.left_top() + vec2(12.0, 8.0);
        right_click(&mut frames, blank);
        assert!(frames.app.session.annotation_selection.is_some());
        assert!(frames.app.session.selection.is_empty());
        assert!(has_menu_row(&frames, "Add Node") && !has_menu_row(&frames, "Edit graph"));
    }
}

#[test]
fn right_click_in_a_frame_opens_the_function_and_fx_map_node_actions() {
    let mut session = new_session();
    materialcraft_engine::execute(&mut session, "file.new", &json!({"kind":"function"})).unwrap();
    let mut function = materialcraft_engine::core::FunctionGraph::default();
    function.add_constant(materialcraft_engine::core::Value::Float(1.0));
    materialcraft_engine::execute(&mut session, "graph.function.set", &json!({"function":function})).unwrap();

    for (mut frames, action) in [(Frames::new(session), "Copy info to clipboard"), (open_embedded("fx_map"), "Set as root")] {
        frames.app.run("graph.frame.add", json!({"rect":[-512,-512,1024,1024]})).unwrap();
        frames.run(Vec::new(), Modifiers::NONE);
        let pos = frames.app.graph.rects[0].1.center();

        assert!(frames.app.graph.frames[0].1.contains(pos));
        right_click(&mut frames, pos);
        assert_eq!(frames.app.session.annotation_selection, None, "{action}");
        assert!(has_menu_row(&frames, action), "{action}");
    }
}

#[test]
fn the_first_function_graph_context_menu_opens_at_the_pointer() {
    use egui::accesskit::Role;

    let mut frames = Frames::new(new_session());
    frames.app.run("package.closeAll", json!({"discard":true})).unwrap();
    menus::invoke(&mut frames.app, &frames.ctx, "file.newPackage");
    for _ in 0..4 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
    let (document, package, path, modified) = frames.app.session.open_packages()[0];
    let package = frames.rect_of(Role::TreeItem, &crate::explorer::package_row_name(package, path, modified));
    right_click(&mut frames, package.center());
    let new = frames.rect_of(Role::MenuItem, "New").center();
    frames.run(vec![Event::PointerMoved(new)], Modifiers::NONE);
    for _ in 0..10 {
        if has_menu_row(&frames, "Function Graph") {
            break;
        }

        frames.run(Vec::new(), Modifiers::NONE);
    }
    frames.click(frames.rect_of(Role::MenuItem, "Function Graph").center(), Modifiers::NONE);
    for _ in 0..4 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
    assert_eq!(frames.app.session.document_id, document);
    assert!(frames.app.session.graph().unwrap().function.is_some());

    frames.app.ui.prefs.snap_to_grid = false;
    let pos = frames.app.graph.view.left_top().lerp(frames.app.graph.view.center(), 0.3);
    right_click(&mut frames, pos);

    let add = frames.rect_of(Role::MenuItem, "Add Node");

    assert!(add.left_top().distance(pos) < add.height(), "Add Node at {add:?} should open next to the first click at {pos:?}");

    frames.click(frames.rect_of(Role::MenuItem, "Add Dot Node").center(), Modifiers::NONE);
    frames.run(Vec::new(), Modifiers::NONE);
    let graph = frames.app.session.graph().unwrap().function.as_ref().unwrap();
    let dot = graph.nodes.iter().find(|node| node.op == "passthrough").unwrap();

    assert!(frames.center(NodeId(u64::from(dot.id))).distance(pos) < 1.0, "place the Dot at the original click");
    assert!(!has_menu_row(&frames, "Add Node"));
}

#[test]
fn window_find_replaces_a_wire_selection_only_on_success() {
    let mut frames = Frames::new(new_session());
    let mut ids = Vec::new();
    for (def, at) in [("uniform", [0, 0]), ("blur", [320, 0]), ("curve", [320, 224])] {
        ids.push(NodeId(frames.app.run("graph.node.add", json!({"def": def, "at": at})).unwrap()["id"].as_u64().unwrap()));
    }

    frames.app.run("graph.connect", json!({"from": ids[0], "to": ids[1]})).unwrap();
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    let (wire, curve) = frames.app.graph.wires.iter().find(|(wire, _)| wire.0 == ids[1]).unwrap().clone();
    frames.click(Frames::wire_midpoint(&curve), Modifiers::NONE);

    let empty = json!({"id": "graph.find", "params": {"query": ""}});
    assert_eq!(crate::control::handle(&mut frames.app, &frames.ctx, "command.run", &empty)["ok"], false);
    assert_eq!(frames.app.graph.selected_wire_refs(), [wire]);

    let request = json!({"id": "graph.find", "params": {"type": "curve"}});
    let reply = crate::control::handle(&mut frames.app, &frames.ctx, "command.run", &request);

    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(frames.app.session.selection, [ids[2]]);
    assert!(frames.app.graph.selected_wire_refs().is_empty());
}

#[test]
fn delete_key_removes_selected_nodes_and_independent_wires_in_one_edit() {
    let mut frames = Frames::new(new_session());
    let mut ids = Vec::new();
    for (def, at) in [("uniform", [0, 0]), ("blur", [320, 0]), ("blur", [320, 224])] {
        ids.push(NodeId(frames.app.run("graph.node.add", json!({"def": def, "at": at})).unwrap()["id"].as_u64().unwrap()));
    }
    for to in &ids[1..] {
        frames.app.run("graph.connect", json!({"from": ids[0], "to": to})).unwrap();
    }
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    let (wire, curve) = frames.app.graph.wires.iter().find(|(wire, _)| wire.0 == ids[1]).unwrap().clone();
    frames.click(Frames::wire_midpoint(&curve), Modifiers::NONE);
    frames.click(frames.center(ids[2]), Modifiers::SHIFT);
    assert_eq!(frames.app.session.selection, [ids[2]]);
    assert_eq!(frames.app.graph.selected_wire_refs(), [wire]);
    let original = frames.app.session.pkg.clone();
    frames.app.session.reset_history();
    frames.run(vec![Event::Key { key: egui::Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
    let graph = frames.app.session.graph().unwrap();
    assert!(graph.node(ids[2]).is_err());
    assert!(graph.node(ids[0]).is_ok() && graph.node(ids[1]).is_ok());
    assert!(graph.connections.is_empty());
    assert_eq!(frames.app.session.history().len(), 1);
    frames.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(frames.app.session.pkg, original);
}

#[test]
fn held_node_tracks_the_pointer_beyond_its_original_card_and_commits_once() {
    let mut frames = Frames::new(new_session());
    frames.app.ui.prefs.snap_to_grid = false;
    let node = NodeId(frames.app.run("graph.node.add", json!({"def": "uniform", "at": [0, 0]})).unwrap()["id"].as_u64().unwrap());
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    frames.click(frames.center(node), Modifiers::NONE);
    frames.run(Vec::new(), Modifiers::NONE);
    let start = frames.center(node);
    let position = frames.app.session.graph().unwrap().node(node).unwrap().pos;
    let history = frames.app.session.history().len();
    let epoch = frames.app.session.cook_epoch;
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    frames.time += 1.0;
    frames.run(vec![button(start, true)], Modifiers::NONE);
    assert_ne!(cursor::current(&frames.ctx), Some(CursorIcon::Grabbing.into()));
    let width = frames.app.graph.rects.iter().find(|(id, _)| *id == node).unwrap().1.width();
    let mut pointer = start;
    for fraction in [0.2, 0.6, 1.1, 1.5, 1.2] {
        pointer = start + vec2(width * fraction, 0.0);
        frames.run(vec![Event::PointerMoved(pointer)], Modifiers::NONE);
        if fraction > 1.0 {
            assert!(frames.center(node).distance(pointer) < 1.0, "held at {:?} with pointer at {pointer:?}", frames.center(node));
            assert_eq!(cursor::current(&frames.ctx), Some(CursorIcon::Grabbing.into()));
        }
        assert_eq!(frames.app.session.graph().unwrap().node(node).unwrap().pos, position);
    }
    frames.run(vec![button(pointer, false)], Modifiers::NONE);
    assert_ne!(cursor::current(&frames.ctx), Some(CursorIcon::Grabbing.into()));
    frames.run(Vec::new(), Modifiers::NONE);
    assert!(frames.center(node).distance(pointer) < 1.0);
    assert_eq!(frames.app.session.history().len(), history + 1);
    assert_eq!(frames.app.session.cook_epoch, epoch);
}

#[test]
fn placement_and_dragging_snap_by_default_and_can_be_disabled() {
    let mut frames = Frames::new(new_session());
    assert!(frames.app.ui.prefs.snap_to_grid);
    let node = NodeId(frames.app.run("graph.node.add", json!({"def": "uniform", "at": [19, -19]})).unwrap()["id"].as_u64().unwrap());
    assert_eq!(frames.app.session.graph().unwrap().node(node).unwrap().pos, [32.0, -32.0]);
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);

    for snapping in [true, false] {
        let before = frames.app.session.graph().unwrap().node(node).unwrap().pos;
        let from = frames.center(node);
        let zoom = frames.app.ui.graph_camera.zoom;
        drag(&mut frames, from, from + vec2(23.0, 7.0));
        let expected = materialcraft_engine::graph_grid::snap_position([before[0] + 23.0 / zoom, before[1] + 7.0 / zoom], snapping.then_some(32));
        let after = frames.app.session.graph().unwrap().node(node).unwrap().pos;
        assert!((after[0] - expected[0]).abs() < 0.001 && (after[1] - expected[1]).abs() < 0.001, "{after:?} != {expected:?}");
        menus::invoke(&mut frames.app, &frames.ctx, "ui.graph.snapToGrid");
    }
}

#[test]
fn pin_navigation_wraps_and_thumbnail_commands_keep_the_document() {
    let mut app = MaterialCraftApp::headless(new_session(), UiState::default());
    app.graph.view = egui::Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    let context = egui::Context::default();
    for position in [[100, 200], [700, 400]] {
        app.run("graph.pin.add", json!({"at": position}));
    }
    let original = app.session.pkg.clone();
    menus::invoke(&mut app, &context, "ui.graph.nextPin");
    let first = app.ui.graph_camera.pan;
    menus::invoke(&mut app, &context, "ui.graph.nextPin");
    assert_ne!(first, app.ui.graph_camera.pan);
    menus::invoke(&mut app, &context, "ui.graph.nextPin");
    assert_eq!(first, app.ui.graph_camera.pan);
    menus::invoke(&mut app, &context, "ui.graph.previousPin");
    assert_ne!(first, app.ui.graph_camera.pan);

    menus::invoke(&mut app, &context, "ui.graph.clearThumbnails");
    assert_eq!(original, app.session.pkg);
    menus::invoke(&mut app, &context, "ui.graph.computeThumbnails");
    assert!(app.session.dirty);
    assert_eq!(original, app.session.pkg);
}

#[test]
fn dragging_a_connected_dot_in_a_frame_moves_only_the_dot_and_keeps_its_ports_live() {
    let mut frames = Frames::new(new_session());
    let [source, dot, target] = [("uniform", [32, 32]), ("dot", [224, 96]), ("blur", [320, 32])]
        .map(|(def, at)| NodeId(frames.app.run("graph.node.add", json!({"def":def, "at":at})).unwrap()["id"].as_u64().unwrap()));
    for (from, to) in [(source, dot), (dot, target)] {
        frames.app.run("graph.connect", json!({"from":from, "to":to})).unwrap();
    }
    frames.app.run("graph.frame.add", json!({"rect":[0, 0, 480, 256]})).unwrap();
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);

    let before = frames.app.session.graph().unwrap().clone();
    let center = frames.center(dot);
    let zoom = frames.app.ui.graph_camera.zoom;
    drag(&mut frames, center, center + vec2(32.0, 64.0) * zoom);
    let after = frames.app.session.graph().unwrap();

    assert_ne!(after.node(dot).unwrap().pos, before.node(dot).unwrap().pos);
    assert_eq!(after.frames, before.frames);
    for id in [source, target] {
        assert_eq!(after.node(id).unwrap().pos, before.node(id).unwrap().pos);
    }
    assert_eq!(after.connections, before.connections);
    assert_eq!(frames.app.session.selection, [dot]);
    assert_eq!(frames.app.session.annotation_selection, None);

    let port = |frames: &Frames, id, output| frames.app.graph.ports.iter().find(|p| p.node == id && p.output == output).unwrap().pos;
    frames.click(port(&frames, dot, false), Modifiers::ALT);
    assert_eq!(frames.app.session.graph().unwrap().connections.len(), before.connections.len() - 1);
    let (start, end) = (port(&frames, source, true), port(&frames, dot, false));
    drag(&mut frames, start, end);
    let reconnected = &frames.app.session.graph().unwrap().connections;

    assert_eq!(reconnected.len(), before.connections.len());
    assert!(before.connections.iter().all(|wire| reconnected.contains(wire)));

    frames.click(frames.app.graph.frames[0].1.left_top() + vec2(12.0, 8.0), Modifiers::NONE);
    assert!(frames.app.session.annotation_selection.is_some());
    frames.click(frames.center(dot), Modifiers::NONE);
    assert_eq!(frames.app.session.selection, [dot]);
    assert_eq!(frames.app.session.annotation_selection, None);
}

#[test]
fn batched_frame_press_keeps_the_edge_and_initial_motion() {
    for (release, outside) in [(false, false), (true, false), (true, true)] {
        let mut frames = Frames::new(new_session());
        frames.app.ui.prefs.snap_to_grid = false;
        frames.app.run("graph.frame.add", json!({"rect":[0,0,400,260]})).unwrap();
        frames.app.ui.frame_all = true;
        let modifiers = Modifiers::NONE;
        frames.run(Vec::new(), modifiers);
        let from = frames.app.graph.frames[0].1.left_center();
        let to = if outside { egui::pos2(frames.app.graph.view.left() - 12.0, from.y) } else { from + vec2(48.0, 0.0) };
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
        let mut events = vec![button(from, true), Event::PointerMoved(to)];
        if release {
            events.push(button(to, false));
        }

        frames.run(events, modifiers);

        // The runtime delivers the events after the press on the next frame
        frames.run(Vec::new(), modifiers);
        if !release {
            assert!(frames.app.graph.frame_owns_press());
            frames.run(vec![button(to, false)], modifiers);
        }

        let rect = frames.app.session.graph().unwrap().frames[0].rect;
        assert!((rect[0] * frames.app.ui.graph_camera.zoom - (to.x - from.x)).abs() < 1.0, "{rect:?} release={release}");
        assert_eq!(rect[1], 0.0);
        assert!(!frames.app.graph.frame_owns_press());
    }
}

#[test]
fn batched_presses_keep_canvas_and_foreground_ownership() {
    let mut frames = Frames::new(new_session());
    let modifiers = Modifiers::NONE;
    let [first, second] = [("uniform", 96), ("blur", 480)]
        .map(|(def, x)| NodeId(frames.app.run("graph.node.add", json!({"def":def,"at":[x,128]})).unwrap()["id"].as_u64().unwrap()));
    frames.app.run("graph.connect", json!({"from":first,"to":second})).unwrap();
    frames.app.run("graph.node.add", json!({"def":"dot","at":[320,320]})).unwrap();
    let dot = frames.app.session.selection[0];
    frames.app.run("graph.pin.add", json!({"at":[448,384]})).unwrap();
    frames.app.run("graph.frame.add", json!({"rect":[0,0,704,448]})).unwrap();
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), modifiers);
    let frame = frames.app.graph.frames[0].1;
    let starts = [
        frames.center(first),
        frames.center(dot),
        frames.app.graph.ports.iter().find(|port| port.node == first).unwrap().pos,
        frames.app.graph.pins[0].1.center(),
        Frames::wire_midpoint(&frames.app.graph.wires[0].1),
        frame.left_center() - vec2(24.0, 0.0),
    ];
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };

    for from in starts {
        let to = frame.left_center();
        frames.run(vec![button(from, true), Event::PointerMoved(to)], modifiers);

        assert!(!frames.app.graph.frame_owns_press(), "{from:?}");

        let escape = |pressed| Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers };
        frames.run(vec![escape(true), button(to, false)], modifiers);
        frames.run(vec![escape(false)], modifiers);

        assert_eq!(frames.app.graph.frames[0].1, frame);
    }
}

#[test]
fn returning_to_an_off_grid_corner_preserves_geometry_and_history() {
    let mut frames = Frames::new(new_session());
    let modifiers = Modifiers::NONE;
    frames.app.run("graph.frame.add", json!({"rect":[-413,-271,400,260]})).unwrap();
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), modifiers);
    let from = frames.app.graph.frames[0].1.right_bottom();
    let to = from + vec2(48.0, 0.0);
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
    let original = frames.app.session.graph().unwrap().frames[0].rect;
    let history = frames.app.session.history();

    frames.run(vec![button(from, true)], modifiers);
    frames.run(vec![Event::PointerMoved(to)], modifiers);
    frames.run(vec![Event::PointerMoved(from), button(from, false)], modifiers);

    assert_eq!(frames.app.session.graph().unwrap().frames[0].rect, original);
    assert_eq!(frames.app.session.history(), history);
}

#[test]
fn frame_sweep_respects_the_viewport_on_release() {
    for subtract in [false, true] {
        let mut frames = Frames::new(new_session());
        let [first, second, third] = [("uniform", 160), ("blur", 2000), ("blur", 2400)]
            .map(|(def, x)| NodeId(frames.app.run("graph.node.add", json!({"def":def,"at":[x,160]})).unwrap()["id"].as_u64().unwrap()));
        frames.app.run("graph.connect", json!({"from":first,"to":second})).unwrap();
        frames.app.run("graph.connect", json!({"from":second,"to":third})).unwrap();
        frames.app.run("graph.frame.add", json!({"rect":[0,0,400,400]})).unwrap();
        frames.app.ui.frame_all = true;
        frames.run(Vec::new(), Modifiers::NONE);
        frames.app.ui.graph_camera.zoom = 1.0;
        frames.app.ui.graph_camera.pan = [-40.0, -40.0];
        frames.run(Vec::new(), Modifiers::NONE);
        let from = frames.app.graph.frames[0].1.left_top() + vec2(40.0, 60.0);
        let to = frames.center(third) + vec2(64.0, 100.0);
        let (wire, curve) = frames.app.graph.wires.iter().find(|(wire, _)| wire.0 == third).unwrap().clone();

        assert!(frames.app.graph.view.contains(from));
        assert!(frames.app.graph.view.contains(frames.center(first)));
        assert!(!frames.app.graph.view.contains(to));
        assert!(!super::graph_view::crosses(curve, frames.app.graph.view));
        assert!(super::graph_view::crosses(curve, egui::Rect::from_two_pos(from, to)));

        if subtract {
            let id = super::wire_id(&wire);
            frames.app.graph.selected_wires = craft_behavior::Selection::new(vec![id], Some(id), Some(id));
            frames.app.session.selection = vec![first, second];
        }

        let modifiers = if subtract { Modifiers::SHIFT } else { Modifiers::NONE };
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
        frames.run(vec![button(from, true)], modifiers);
        frames.run(vec![Event::PointerMoved(frames.center(first))], modifiers);
        frames.run(vec![Event::PointerMoved(to), button(to, false)], modifiers);

        assert_eq!(frames.app.session.selection, [if subtract { second } else { first }]);
        assert_eq!(frames.app.graph.selected_wire_refs().contains(&wire), subtract);
    }
}

#[test]
fn frame_resize_follows_each_edge_and_corner_without_carrying_nodes() {
    use craft_behavior::CursorIcon::{ResizeHorizontal, ResizeNeSw, ResizeNwSe, ResizeVertical};
    let mut frames = Frames::new(new_session());
    frames.app.ui.prefs.snap_to_grid = false;
    let node = NodeId(frames.app.run("graph.node.add", json!({"def":"uniform","at":[160,128]})).unwrap()["id"].as_u64().unwrap());
    frames.app.run("graph.frame.add", json!({"rect":[0,0,512,384]})).unwrap();
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    let original = frames.app.session.pkg.clone();
    let before = frames.app.graph.frames[0].1;
    let center = frames.center(node);
    for (x, y, cursor) in [
        (-1, 0, ResizeHorizontal),
        (1, 0, ResizeHorizontal),
        (0, -1, ResizeVertical),
        (0, 1, ResizeVertical),
        (-1, -1, ResizeNwSe),
        (1, 1, ResizeNwSe),
        (-1, 1, ResizeNeSw),
        (1, -1, ResizeNeSw),
    ] {
        let side = vec2(x as f32, y as f32);
        let from = before.center() + side * (before.size() * 0.5 + vec2(2.0, -2.0));
        let delta = vec2(24.0, 36.0);
        frames.run(vec![Event::PointerMoved(from)], Modifiers::NONE);
        assert_eq!(craft_ui::runtime::cursor::current(&frames.ctx), Some(cursor.into()), "at {from:?}");
        drag(&mut frames, from, from + delta);
        let after = frames.app.graph.frames[0].1;
        let expected = egui::Rect::from_min_max(before.min + delta * (-side).max(egui::Vec2::ZERO), before.max + delta * side.max(egui::Vec2::ZERO));

        assert!(after.min.distance(expected.min) < 1.0 && after.max.distance(expected.max) < 1.0, "{cursor:?} {after:?} expected {expected:?}");
        assert_eq!(frames.center(node), center);
        frames.app.session.undo().unwrap();
        assert_eq!(frames.app.session.pkg, original);
        frames.run(Vec::new(), Modifiers::NONE);
    }
}

#[test]
fn frame_resize_snaps_only_the_dragged_sides_to_the_current_grid() {
    let mut frames = Frames::new(new_session());
    frames.app.run("graph.grid.size", json!({"size":40})).unwrap();
    frames.app.run("graph.frame.add", json!({"rect":[13,17,400,320]})).unwrap();
    frames.app.ui.frame_all = true;
    let modifiers = Modifiers::NONE;
    frames.run(Vec::new(), modifiers);
    let zoom = frames.app.ui.graph_camera.zoom;
    let before = frames.app.graph.frames[0].1;
    let from = before.right_center() + vec2(2.0, 0.0);
    let to = from + vec2(-34.0, 27.0) * zoom;
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
    frames.run(vec![Event::PointerMoved(from), button(from, true)], modifiers);
    frames.run(vec![Event::PointerMoved(to)], modifiers);
    frames.run(Vec::new(), modifiers);
    let preview = frames.app.graph.frames[0].1;

    assert_eq!(frames.app.session.graph().unwrap().frames[0].rect, [13.0, 17.0, 400.0, 320.0]);

    frames.run(vec![button(to, false)], modifiers);
    frames.run(Vec::new(), modifiers);
    let edge = frames.app.graph.frames[0].1;

    assert_eq!(edge, preview, "release keeps the snapped preview");

    // The right edge at 413 moves to 379 and snaps to 360. The left, top and bottom stay off grid
    assert_eq!(frames.app.session.graph().unwrap().frames[0].rect, [13.0, 17.0, 347.0, 320.0]);

    drag(&mut frames, edge.left_bottom(), edge.left_bottom() + vec2(34.0, -59.0) * zoom);

    // The corner at (13, 337) moves to (47, 278) and snaps to (40, 280)
    assert_eq!(frames.app.session.graph().unwrap().frames[0].rect, [40.0, 17.0, 320.0, 263.0]);
}

#[test]
fn frame_title_and_top_strip_select_but_the_body_is_canvas() {
    let mut frames = Frames::new(new_session());
    let node = NodeId(frames.app.run("graph.node.add", json!({"def":"uniform","at":[128,96]})).unwrap()["id"].as_u64().unwrap());
    let added = frames.app.run("graph.frame.add", json!({"rect":[0,0,512,320],"title":"Backdrop"})).unwrap();
    let id = added["id"].as_u64().unwrap();
    let selected = Some(materialcraft_engine::AnnotationSelection::Frame(id));
    frames.app.run("graph.annotation.select", json!({})).unwrap();
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    let frame = frames.app.graph.frames[0].1;
    let title = frames.canvas_runs.iter().find(|(text, ..)| text == "Backdrop").unwrap().1.center();
    let strip = frame.center_top() + vec2(0.0, 8.0);
    let blank = frame.left_top() + vec2(30.0, 40.0);
    let original = frames.app.session.pkg.clone();
    for at in [strip, title] {
        frames.run(vec![Event::PointerMoved(at)], Modifiers::NONE);
        assert_eq!(frames.app.graph.hovered_frame, Some(id), "{at:?}");
        frames.click(at, Modifiers::NONE);
        assert_eq!(frames.app.session.annotation_selection, selected);
        frames.click(blank, Modifiers::NONE);
        assert_eq!(frames.app.session.annotation_selection, None);
        assert_eq!(frames.app.graph.hovered_frame, None);
    }
    frames.click(frame.right_center(), Modifiers::NONE);
    assert_eq!(frames.app.graph.hovered_frame, Some(id));
    assert_eq!(frames.app.session.annotation_selection, None);
    let center = frames.center(node);
    drag(&mut frames, blank, center);
    assert_eq!(frames.app.session.selection, [node]);
    assert_eq!(frames.app.session.pkg, original);

    let modifiers = Modifiers::NONE;
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
    let to = title + vec2(64.0, 64.0);
    frames.run(vec![button(title, true), Event::PointerMoved(to), button(to, false)], modifiers);
    frames.run(Vec::new(), modifiers);
    assert_eq!(frames.app.session.annotation_selection, selected);
    assert_ne!(frames.app.graph.frames[0].1.min, frame.min);
    assert_ne!(frames.center(node), center);
    frames.app.session.undo().unwrap();
    assert_eq!(frames.app.session.pkg, original);
    frames.run(Vec::new(), Modifiers::NONE);
    frames.app.run("graph.annotation.select", json!({})).unwrap();
    right_click(&mut frames, blank);
    assert_eq!(frames.app.session.annotation_selection, None);
    assert!(has_menu_row(&frames, "Add Node"));
}

#[test]
fn frame_sweep_uses_the_release_position_for_nodes_and_wires() {
    let mut frames = Frames::new(new_session());
    let [first, second] = [("uniform", [128, 96]), ("blur", [640, 320])]
        .map(|(def, at)| NodeId(frames.app.run("graph.node.add", json!({"def":def, "at":at})).unwrap()["id"].as_u64().unwrap()));
    frames.app.run("graph.connect", json!({"from":first, "to":second})).unwrap();
    frames.app.run("graph.frame.add", json!({"rect":[0,0,960,640]})).unwrap();
    frames.app.ui.frame_all = true;
    let modifiers = Modifiers::NONE;
    frames.run(Vec::new(), modifiers);

    let from = frames.app.graph.frames[0].1.left_top() + vec2(30.0, 40.0);
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
    let release = frames.center(second);

    frames.run(vec![Event::PointerMoved(from)], modifiers);
    frames.run(vec![button(from, true)], modifiers);
    frames.run(vec![Event::PointerMoved(frames.center(first))], modifiers);

    assert_eq!(frames.app.session.selection, [first]);
    assert!(frames.app.graph.selected_wire_refs().is_empty());

    frames.run(vec![Event::PointerMoved(release), button(release, false)], modifiers);

    assert_eq!(frames.app.graph.selected_wire_refs().len(), 1);
    assert_eq!(frames.app.session.selection, [first, second]);
    assert!(!frames.app.graph.frame_owns_press());
}

#[test]
fn blank_canvas_subtract_uses_the_release_position_for_nodes_and_wires() {
    let mut frames = Frames::new(new_session());
    let [first, second] = [("uniform", [0, 0]), ("blur", [512, 256])]
        .map(|(def, at)| NodeId(frames.app.run("graph.node.add", json!({"def":def, "at":at})).unwrap()["id"].as_u64().unwrap()));
    frames.app.run("graph.connect", json!({"from":first, "to":second})).unwrap();
    frames.app.run("graph.select", json!({"ids":[first, second]})).unwrap();
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    let wire = super::wire_id(&frames.app.graph.wires[0].0);
    frames.app.graph.selected_wires = craft_behavior::Selection::new(vec![wire], Some(wire), Some(wire));
    let from = frames.app.graph.rects[0].1.left_top() - vec2(24.0, 24.0);
    let release = frames.center(second);
    let modifiers = Modifiers::SHIFT;
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };

    frames.run(vec![Event::PointerMoved(from)], modifiers);
    frames.run(vec![button(from, true)], modifiers);
    frames.run(vec![Event::PointerMoved(frames.center(first))], modifiers);

    assert_eq!(frames.app.session.selection, [second]);
    assert_eq!(frames.app.graph.selected_wire_refs().len(), 1);

    frames.run(vec![Event::PointerMoved(release), button(release, false)], modifiers);

    assert!(frames.app.session.selection.is_empty());
    assert!(frames.app.graph.selected_wire_refs().is_empty());
}

#[test]
fn opening_the_canvas_menu_preserves_a_selected_frame() {
    for edge in [true, false] {
        let mut frames = Frames::new(new_session());
        frames.app.run("graph.frame.add", json!({"rect":[0,0,512,320]})).unwrap();
        frames.app.ui.frame_all = true;
        frames.run(Vec::new(), Modifiers::NONE);
        let (id, frame) = frames.app.graph.frames[0];
        frames.click(frame.center_top() + vec2(0.0, 8.0), Modifiers::NONE);

        right_click(&mut frames, if edge { frame.right_center() } else { frame.center() });

        assert_eq!(frames.app.session.annotation_selection, Some(materialcraft_engine::AnnotationSelection::Frame(id)));
        assert!(has_menu_row(&frames, "Add Node"));
    }
}

#[test]
fn frame_moves_and_resizes_leave_the_marquee_to_empty_space_in_every_editor() {
    let mut function = new_session();
    materialcraft_engine::execute(&mut function, "file.new", &json!({"kind":"function"})).unwrap();
    let modifiers = Modifiers::NONE;
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
    let sweep = |frames: &mut Frames, from: Pos2, visible: bool, expected: Option<CursorIcon>| {
        frames.run(vec![Event::PointerMoved(from)], modifiers);
        frames.run(vec![button(from, true)], modifiers);
        let to = from + vec2(64.0, 38.0);

        // Inspect both the start of the drag and the preview after the frame has moved
        for at in [from.lerp(to, 0.6), to] {
            let shapes = frames.draw_frame(vec![Event::PointerMoved(at)], modifiers);
            if let Some(icon) = expected {
                assert_eq!(cursor::current(&frames.ctx), Some(icon.into()));
            } else {
                assert_ne!(cursor::current(&frames.ctx), Some(CursorIcon::Grabbing.into()));
            }

            let on_top = |point: Pos2| (point.y - from.y).abs() < 0.5 && (from.x..=at.x).contains(&point.x);
            let dashes = shapes
                .iter()
                .filter(|part| matches!(&part.shape, egui::Shape::LineSegment { points, stroke } if !stroke.is_empty() && points.iter().copied().all(on_top)))
                .count();
            assert_eq!(dashes > 1, visible, "{dashes} dashes from {from:?} to {at:?}");
        }
        frames.run(vec![button(to, false)], modifiers);
        frames.run(Vec::new(), modifiers);
    };

    for mut frames in [Frames::new(new_session()), Frames::new(function), open_embedded("fx_map")] {
        let view = crate::annotation::camera(&frames.app);
        let at = view.to_doc(view.rect.left_top().lerp(view.rect.center(), 0.25));
        frames.app.run("graph.frame.add", json!({"rect":[at.x,at.y,220,200],"title":"Backdrop"})).unwrap();
        frames.run(Vec::new(), modifiers);

        let before = frames.app.graph.frames[0].1;
        let title = frames.canvas_runs.iter().find(|(text, ..)| text == "Backdrop").unwrap().1.center();
        sweep(&mut frames, title, false, Some(CursorIcon::Grabbing));
        let moved = frames.app.graph.frames[0].1;

        assert!(moved.left() > before.left() && moved.top() > before.top());

        sweep(&mut frames, moved.left_center() - vec2(2.0, 0.0), false, Some(CursorIcon::ResizeHorizontal));
        let resized = frames.app.graph.frames[0].1;

        assert!(resized.width() < moved.width());

        sweep(&mut frames, resized.left_top() + vec2(24.0, 40.0), true, None);
        assert_eq!(frames.app.graph.frames[0].1, resized);
    }
}

#[test]
fn an_overlapping_frame_body_leaves_the_lower_title_and_resize_handles_active() {
    let mut frames = Frames::new(new_session());
    let added = frames.app.run("graph.frame.add", json!({"rect":[0,0,512,320],"title":"Outer"})).unwrap();
    let id = added["id"].as_u64().unwrap();
    frames.app.run("graph.frame.add", json!({"rect":[-96,-96,320,320],"title":"Upper"})).unwrap();
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    let title = frames.canvas_runs.iter().find(|(text, ..)| text == "Outer").unwrap().1.center();
    let outer = frames.app.graph.frames[0].1;
    let upper = frames.app.graph.frames[1].1;

    assert!(upper.contains(title) && upper.contains(outer.left_center()));
    frames.click(title, Modifiers::NONE);
    assert_eq!(frames.app.session.annotation_selection, Some(materialcraft_engine::AnnotationSelection::Frame(id)));
    frames.app.run("graph.annotation.select", json!({})).unwrap();
    let edge = outer.left_center();
    drag(&mut frames, edge, edge + vec2(64.0, 0.0));
    assert!(frames.app.graph.frames[0].1.width() < outer.width());
    assert_eq!(frames.app.graph.frames[1].1, upper);
    assert_eq!(frames.app.session.annotation_selection, None);
}

#[test]
fn frame_resize_cancel_discards_the_preview() {
    check_resize_cancellation(false);
}

#[test]
fn frame_resize_cancel_on_release_discards_the_preview() {
    check_resize_cancellation(true);
}

fn check_resize_cancellation(release_with_escape: bool) {
    let mut frames = Frames::new(new_session());
    frames.app.run("graph.frame.add", json!({"rect":[0,0,400,320]})).unwrap();
    frames.app.ui.frame_all = true;
    let modifiers = Modifiers::NONE;
    frames.run(Vec::new(), modifiers);
    let before = frames.app.graph.frames[0].1;
    let history = frames.app.session.history();
    let from = before.left_center();
    let to = from + vec2(60.0, 20.0);
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
    let escape = |pressed| Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers };

    frames.run(vec![Event::PointerMoved(from), button(from, true)], modifiers);
    frames.run(vec![Event::PointerMoved(to)], modifiers);
    frames.run(Vec::new(), modifiers);

    assert!(frames.app.graph.frames[0].1.width() < before.width());

    if release_with_escape {
        let release = to + vec2(20.0, 0.0);
        frames.run(vec![escape(true), Event::PointerMoved(release), button(release, false)], modifiers);
        frames.run(vec![escape(false)], modifiers);
    } else {
        frames.run(vec![escape(true)], modifiers);
        frames.run(vec![escape(false)], modifiers);
        frames.run(vec![button(to, false)], modifiers);
    }
    frames.run(Vec::new(), modifiers);

    assert_eq!(frames.app.session.history(), history);
    assert_eq!(frames.app.graph.frames[0].1, before);
    assert!(!frames.app.graph.frame_owns_press());
}

#[test]
fn frame_resize_preserves_a_selected_wire_on_an_outer_edge_press() {
    let mut frames = Frames::new(new_session());
    let [first, second] = [("uniform", [128, 96]), ("blur", [640, 320])]
        .map(|(def, at)| NodeId(frames.app.run("graph.node.add", json!({"def":def, "at":at})).unwrap()["id"].as_u64().unwrap()));
    frames.app.run("graph.connect", json!({"from":first, "to":second})).unwrap();
    frames.app.run("graph.frame.add", json!({"rect":[0,0,960,640]})).unwrap();
    frames.app.ui.frame_all = true;
    let modifiers = Modifiers::NONE;
    frames.run(Vec::new(), modifiers);
    let (wire, curve) = frames.app.graph.wires[0].clone();
    frames.click(Frames::wire_midpoint(&curve), modifiers);
    let selected = frames.app.graph.selected_wire_refs();

    assert_eq!(selected, [wire]);

    let before = frames.app.graph.frames[0].1;
    let from = before.left_center() - vec2(2.0, 0.0);
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };

    frames.run(vec![Event::PointerMoved(from)], modifiers);
    frames.run(vec![button(from, true)], modifiers);

    assert!(frames.app.graph.frame_owns_press());
    assert_eq!(frames.app.graph.selected_wire_refs(), selected);

    let to = from + vec2(48.0, 0.0);
    frames.run(vec![Event::PointerMoved(to)], modifiers);
    frames.run(vec![button(to, false)], modifiers);
    frames.run(Vec::new(), modifiers);

    assert!(frames.app.graph.frames[0].1.left() > before.left());
    assert_eq!(frames.app.graph.selected_wire_refs(), selected);
}

#[test]
fn frame_resize_keeps_wires_and_ports_above_the_edge() {
    let mut frames = Frames::new(new_session());
    let [first, second] = [("uniform", 0), ("blur", 352)]
        .map(|(def, x)| NodeId(frames.app.run("graph.node.add", json!({"def":def,"at":[x,0]})).unwrap()["id"].as_u64().unwrap()));
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    let port = |id| frames.app.graph.ports.iter().find(|p| p.node == id && p.output == (id == first)).unwrap().pos;
    let (start, end) = (port(first), port(second));
    let at = crate::annotation::camera(&frames.app).to_doc(start);
    frames.app.run("graph.frame.add", json!({"rect":[at.x - 128.0,at.y,512,200]})).unwrap();
    frames.run(Vec::new(), Modifiers::NONE);
    let before = frames.app.graph.frames[0].1;

    assert!((start.y - before.top()).abs() < 1.0);
    drag(&mut frames, start, end);
    let (wire, curve) = frames.app.graph.wires[0].clone();
    let middle = Frames::wire_midpoint(&curve);

    assert!((middle.y - before.top()).abs() < 1.0);
    frames.run(vec![Event::PointerMoved(middle)], Modifiers::NONE);
    assert!(frames.app.graph.hovered_frame.is_none());
    frames.click(middle, Modifiers::NONE);
    assert_eq!(frames.app.graph.selected_wire_refs(), [wire]);
    frames.click(middle + vec2(0.0, 48.0), Modifiers::NONE);
    assert!(frames.app.graph.selected_wire_refs().is_empty());
    assert_eq!(frames.app.session.annotation_selection, None);
    assert_eq!(frames.app.graph.frames[0].1, before);
}

#[test]
fn frame_resize_edits_the_active_function_and_fx_map_graph() {
    let mut session = new_session();
    materialcraft_engine::execute(&mut session, "file.new", &json!({"kind":"function"})).unwrap();
    for mut frames in [Frames::new(session), open_embedded("fx_map")] {
        let view = crate::annotation::camera(&frames.app);
        let at = view.to_doc(view.rect.left_top().lerp(view.rect.center(), 0.25));
        frames.app.run("graph.frame.add", json!({"rect":[at.x,at.y,220,200]})).unwrap();
        frames.run(Vec::new(), Modifiers::NONE);
        let original = frames.app.session.pkg.clone();
        let before = frames.app.graph.frames[0].1;
        let to = before.min + vec2(20.0, 24.0);
        let moved = view.to_doc(to);
        let [x, y] = materialcraft_engine::graph_grid::snap_position([moved.x as f32, moved.y as f32], frames.app.session.snap_grid(true));
        let expected = view.to_screen(craft_behavior::kurbo::Point::new(f64::from(x), f64::from(y)));
        drag(&mut frames, before.min, to);
        let after = frames.app.graph.frames[0].1;

        assert!(after.min.distance(expected) < 1.0 && after.max.distance(before.max) < 1.0, "{before:?} -> {after:?} expected {expected:?}");
        frames.app.session.undo().unwrap();
        assert_eq!(frames.app.session.pkg, original);
    }
}

#[test]
fn frame_drag_selects_the_border_and_moves_comments_and_nodes_together() {
    let mut frames = Frames::new(new_session());
    let node = NodeId(frames.app.run("graph.node.add", json!({"def": "uniform", "at": [64, 64]})).unwrap()["id"].as_u64().unwrap());
    frames.app.run("graph.comment.add", json!({"at": [64, 220], "text": "Follow the frame", "snapToGrid": false}));
    let id =
        frames.app.run("graph.frame.add", json!({"rect": [0, 0, 400, 320], "description": "Follow the frame description"})).unwrap()["id"].as_u64().unwrap();
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    assert!(frames.canvas_text.iter().any(|text| text == "Follow the frame description"));
    let from = frames.app.graph.frames.iter().find(|(candidate, _)| *candidate == id).unwrap().1.left_top() + vec2(12.0, 8.0);
    let original = frames.app.session.pkg.clone();
    let zoom = frames.app.ui.graph_camera.zoom;
    drag(&mut frames, from, from + vec2(64.0, 32.0) * zoom);
    let graph = frames.app.session.graph().unwrap();

    assert_eq!(graph.node(node).unwrap().pos, [128.0, 96.0]);
    assert_eq!(graph.comments[0].pos, [128.0, 252.0]);
    assert_eq!(frames.app.session.annotation_selection, Some(materialcraft_engine::AnnotationSelection::Frame(id)));
    frames.app.session.undo().unwrap();
    assert_eq!(frames.app.session.pkg, original);

    frames.run(Vec::new(), Modifiers::NONE);
    let comment = frames.app.graph.comments[0].1.center();
    frames.click(comment, Modifiers::NONE);
    assert!(matches!(frames.app.session.annotation_selection, Some(materialcraft_engine::AnnotationSelection::Comment(_))));
    assert_eq!(crate::properties::title(&frames.app), "Comment - Properties");
}

#[test]
fn standalone_function_canvas_wires_constants_and_marks_an_output() {
    let mut session = new_session();
    materialcraft_engine::execute(&mut session, "file.new", &json!({"kind": "function"})).unwrap();
    let mut function = materialcraft_engine::core::FunctionGraph::default();
    let first = function.add_constant(materialcraft_engine::core::Value::Float(2.0));
    let second = function.add_constant(materialcraft_engine::core::Value::Float(3.0));
    let multiply = function.add("mul", &[], None);
    function.nodes[1].pos = [0.0, 128.0];
    function.nodes[2].pos = [256.0, 64.0];
    function.output = Some(multiply);
    materialcraft_engine::execute(&mut session, "graph.function.set", &json!({"function": function})).unwrap();
    let mut frames = Frames::new(session);
    let port =
        |frames: &Frames, node: u32, slot: &str| frames.app.graph.ports.iter().find(|port| port.node.0 == u64::from(node) && port.port == slot).unwrap().pos;
    let wire = |frames: &mut Frames, (from, from_slot): (u32, &str), (to, to_slot): (u32, &str)| {
        let (start, end) = (port(frames, from, from_slot), port(frames, to, to_slot));
        drag(frames, start, end);
    };

    // An unconnected input dropped on empty canvas or on its own node's output stays unconnected
    let input = port(&frames, multiply, "1");
    let empty = input + vec2(0.0, 160.0);
    assert!(!frames.app.graph.rects.iter().any(|(_, rect)| rect.expand(12.0).contains(empty)), "the drop point must be empty canvas");
    let before = frames.app.session.pkg.clone();
    drag(&mut frames, input, empty);
    wire(&mut frames, (multiply, "1"), (multiply, "output"));
    assert_eq!(frames.app.session.pkg, before);

    // From an output to an input, and from an unconnected input to an output
    wire(&mut frames, (first, "output"), (multiply, "0"));
    wire(&mut frames, (multiply, "1"), (second, "output"));
    let function = frames.app.session.graph().unwrap().function.as_ref().unwrap();
    assert_eq!(function.node(multiply).unwrap().inputs, vec![Some(first), Some(second)]);
    assert_eq!(function.output, Some(multiply));

    // Pressing a connected input does not pull a wire
    wire(&mut frames, (multiply, "0"), (second, "output"));
    let function = frames.app.session.graph().unwrap().function.as_ref().unwrap();
    assert_eq!(function.node(multiply).unwrap().inputs, vec![Some(first), Some(second)]);
}

fn function_overview() -> (Frames, u32, u32) {
    use crate::docking::Panel;
    use materialcraft_engine::core::{FunctionGraph, Value};

    // Fit a dense overview with one uniquely named card away from the edges
    const SIDE: usize = 12;
    let mut function = FunctionGraph::default();
    let center = SIDE / 2 * SIDE + SIDE / 2;
    for index in 0..SIDE * SIDE {
        if index == center + 2 {
            function.add("abs", &[], None);
        } else {
            function.add_constant(if index == center { Value::Int(1) } else { Value::Float(0.5) });
        }
        function.nodes[index].pos = [(index % SIDE) as f32 * 140.0, (index / SIDE) as f32 * 140.0];
    }
    function.output = Some(function.nodes[0].id);
    let source = function.nodes[center].id;
    let destination = function.nodes[center + 2].id;
    let mut session = new_session();
    materialcraft_engine::execute(&mut session, "file.new", &json!({"kind": "function"})).unwrap();
    materialcraft_engine::execute(&mut session, "graph.function.set", &json!({"function": function})).unwrap();
    let mut frames = Frames::new(session);
    frames.size = vec2(1800.0, 1080.0);
    for panel in [Panel::Properties, Panel::Library, Panel::Explorer, Panel::View2d, Panel::View3d] {
        frames.app.ui.dock.close(panel);
    }
    frames.app.ui.frame_all = true;
    for _ in 0..4 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
    assert!(frames.app.graph.rects.iter().all(|(_, rect)| frames.app.graph.view.contains(rect.center())));
    (frames, source, destination)
}

// Font atlas and layout changes can require another live pass before replay
fn replay_function_card(frames: &mut Frames, center: Pos2) -> Vec<egui::epaint::ClippedShape> {
    for _ in 0..8 {
        let shapes = frames.draw_frame(Vec::new(), Modifiers::NONE);
        if shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::PaintChunk(entries) if entries.iter().any(|entry| {
                matches!(&entry.shape, egui::Shape::Mesh(mesh) if mesh.calc_bounds().contains(center))
            }))
        }) {
            return shapes;
        }
    }
    panic!("the chosen card must exercise the retained overview");
}

#[test]
fn function_overview_replays_current_values_and_accepts_a_press_without_a_hover_frame() {
    use craft_ui::runtime::access::Role;
    use egui::epaint::{Primitive, Vertex};
    use materialcraft_engine::core::Value;

    // Compare the painted card, independent of how the renderer batches the meshes
    fn draw_card(frames: &mut Frames, card: egui::Rect, replay: bool) -> Vec<Vertex> {
        let shapes = if replay { replay_function_card(frames, card.center()) } else { frames.draw_frame(Vec::new(), Modifiers::NONE) };
        let mut vertices = Vec::new();
        for clipped in frames.ctx.tessellate(shapes, frames.ctx.pixels_per_point()) {
            if let Primitive::Mesh(mesh) = clipped.primitive {
                let inside = clipped.clip_rect.intersect(card);
                vertices.extend(mesh.vertices.into_iter().filter(|v| inside.contains(v.pos)));
            }
        }
        vertices
    }

    fn check_replay(frames: &mut Frames, card: egui::Rect, live: &[Vertex]) {
        let warm = draw_card(frames, card, true);
        assert!(!live.is_empty());
        assert_eq!(warm.len(), live.len());
        for (actual, expected) in warm.iter().zip(live) {
            assert_eq!((actual.color, actual.uv), (expected.color, expected.uv));
            assert!(actual.pos.distance(expected.pos) < 0.01, "replay shifted a vertex from {:?} to {:?}", expected.pos, actual.pos);
        }
    }

    let (mut frames, id, _) = function_overview();
    let card = frames.app.graph.rects.iter().find(|(node, _)| node.0 == u64::from(id)).unwrap().1;
    assert!(frames.app.graph.view.contains_rect(card));
    let initial = draw_card(&mut frames, card, false);
    frames.ctx.disable_accesskit();
    check_replay(&mut frames, card, &initial);

    // Neither the topology nor the camera changes when this literal changes
    let edit = materialcraft_engine::FunctionEdit::Value { id, value: Value::Int(-73) };
    frames.app.run("graph.function.edit", json!({"edit": edit})).unwrap();
    let edited = draw_card(&mut frames, card, false);
    assert!(frames.canvas_runs.iter().any(|(text, bounds, ..)| text == "-73" && card.contains(bounds.center())));
    assert!(initial != edited, "the edited value should replace the old glyphs immediately");
    check_replay(&mut frames, card, &edited);

    let pos = card.center();
    let press = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    frames.run(vec![Event::PointerMoved(pos), press(true)], Modifiers::NONE);
    frames.run(vec![press(false)], Modifiers::NONE);
    assert_eq!(frames.app.session.selection, [NodeId(u64::from(id))]);

    frames.ctx.enable_accesskit();
    frames.run(Vec::new(), Modifiers::NONE);
    let tree = frames.access.as_ref().unwrap();
    let cards = tree.with_role(Role::GRAPHICS_OBJECT);
    let selected = cards.iter().find(|&&key| tree.name_of(key) == Some("Integer")).unwrap();
    assert_eq!(tree.selected_of(*selected), Some(true));
    assert!(cards.iter().any(|&key| tree.name_of(key) == Some("Float")));
}

#[test]
fn function_overview_keyboard_navigation_visits_cached_neighbors() {
    let (mut frames, source, destination) = function_overview();
    frames.ctx.disable_accesskit();
    let card = frames.app.graph.rects.iter().find(|(node, _)| node.0 == u64::from(source)).unwrap().1;
    let at = card.center();
    frames.run(vec![Event::PointerMoved(at)], Modifiers::NONE);
    for pressed in [true, false] {
        frames.run(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }], Modifiers::NONE);
    }
    assert_eq!(frames.app.session.selection, [NodeId(u64::from(source))]);
    let far = frames.app.graph.view.left_top() + vec2(10.0, 10.0);
    frames.run(vec![Event::PointerMoved(far)], Modifiers::NONE);
    let right = frames.app.graph.rects.iter().find(|(node, _)| node.0 == u64::from(destination)).unwrap().1;
    replay_function_card(&mut frames, right.center());
    for _ in 0..2 {
        for pressed in [true, false] {
            frames
                .run(vec![Event::Key { key: egui::Key::ArrowRight, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
        }
    }
    assert_eq!(frames.app.session.selection, [NodeId(u64::from(destination))]);
}

#[test]
fn function_overview_wires_in_both_directions_without_a_hover_frame() {
    for reverse in [false, true] {
        let (mut frames, source, destination) = function_overview();
        frames.ctx.disable_accesskit();
        let far = frames.app.graph.view.left_top() + vec2(20.0, 20.0);
        frames.run(vec![Event::PointerMoved(far)], Modifiers::NONE);
        let origin = if reverse { destination } else { source };
        let center = frames.center(NodeId(u64::from(origin)));
        replay_function_card(&mut frames, center);

        let port = |node: u32, output| frames.app.graph.ports.iter().find(|port| port.node.0 == u64::from(node) && port.output == output).unwrap().pos;
        let (output, input) = (port(source, true), port(destination, false));
        let (from, to) = if reverse { (input, output) } else { (output, input) };
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frames.run(vec![Event::PointerMoved(from), button(from, true)], Modifiers::NONE);
        for step in 1..=8 {
            frames.run(vec![Event::PointerMoved(from.lerp(to, step as f32 / 8.0))], Modifiers::NONE);
        }
        frames.run(vec![button(to, false)], Modifiers::NONE);
        frames.run(Vec::new(), Modifiers::NONE);
        frames.run(Vec::new(), Modifiers::NONE);

        let function = frames.app.session.graph().unwrap().function.as_ref().unwrap();
        assert_eq!(function.node(destination).unwrap().inputs, [Some(source)], "reverse={reverse}");
        assert_eq!(frames.center(NodeId(u64::from(origin))), center, "dragging a port must not move the card");
    }
}

#[test]
fn function_wire_hits_follow_the_ports_after_deletion_and_reordering() {
    use materialcraft_engine::core::{FunctionGraph, Value};

    let mut session = new_session();
    materialcraft_engine::execute(&mut session, "file.new", &json!({"kind": "function"})).unwrap();
    let mut function = FunctionGraph::default();
    let source = function.add_constant(Value::Float(-2.0));
    let removed = function.add_constant(Value::Float(3.0));
    let result = function.add("abs", &[source], None);
    function.nodes.retain(|node| node.id != removed);
    function.nodes.reverse();
    function.output = Some(result);
    materialcraft_engine::execute(&mut session, "graph.function.set", &json!({"function": function})).unwrap();

    let frames = Frames::new(session);
    let canvas = &frames.app.graph;
    let port = |node: u32, output| canvas.ports.iter().find(|port| port.node.0 == u64::from(node) && port.output == output).unwrap().pos;
    let (_, curve) = canvas.wires.iter().find(|(wire, _)| wire.0 == NodeId(u64::from(result))).unwrap();
    assert_eq!(curve[0], port(source, true));
    assert_eq!(curve[3], port(result, false));
}

#[test]
fn function_port_hits_follow_the_active_processor_even_when_card_ids_and_positions_match() {
    use materialcraft_engine::{FunctionGraphTarget, core::FunctionGraph};

    let mut session = new_session();
    let mut processor = |op| {
        let result = materialcraft_engine::execute(&mut session, "graph.node.add", &json!({"def": "pixel_processor"})).unwrap();
        let node = NodeId(result["id"].as_u64().unwrap());
        let target = FunctionGraphTarget::Parameter { node, parameter: "function".into() };
        let mut function = FunctionGraph::default();
        function.add(op, &[], None);
        materialcraft_engine::execute(&mut session, "graph.function.set", &json!({"target": target, "function": function})).unwrap();
        node
    };
    let compare = processor("gt");
    let interpolate = processor("lerp");
    let mut frames = Frames::new(session);
    let inputs = |frames: &Frames| frames.app.graph.ports.iter().filter(|port| !port.output).map(|port| port.label.clone()).collect::<Vec<_>>();
    let parent = inputs(&frames);
    let open = |frames: &mut Frames, node| {
        super::subgraph_navigation::open_function(&mut frames.app, node, crate::function::FunctionTarget::Parameter("function".into()));
        frames.run(Vec::new(), Modifiers::NONE);
        inputs(frames)
    };

    let first = open(&mut frames, compare);
    let second = open(&mut frames, interpolate);
    assert!(second.len() > first.len());
    assert_eq!(open(&mut frames, compare), first);

    super::subgraph_navigation::parent(&mut frames.app);
    frames.run(Vec::new(), Modifiers::NONE);
    assert_eq!(inputs(&frames), parent);
    assert_eq!(open(&mut frames, compare), first);
}

#[test]
fn embedded_graphs_open_with_control_e_but_not_double_click() {
    for definition in ["fx_map", "pixel_processor", "value_processor"] {
        let mut frames = Frames::new(new_session());
        let node = NodeId(frames.app.run("graph.node.add", json!({"def": definition})).unwrap()["id"].as_u64().unwrap());
        frames.app.ui.frame_all = true;
        frames.run(Vec::new(), Modifiers::NONE);
        let original = frames.app.session.pkg.clone();
        let history = frames.app.session.history();
        let position = frames.center(node);

        frames.time += 1.0;
        frames.run(vec![Event::PointerMoved(position)], Modifiers::NONE);
        for pressed in [true, false, true, false] {
            frames.run(vec![Event::PointerButton { pos: position, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }], Modifiers::NONE);
        }

        assert!(frames.app.function_editor.is_none(), "{definition} double-click opened a function");
        assert!(frames.app.pattern_editor.is_none(), "{definition} double-click opened a pattern");
        assert_eq!(frames.app.session.selection, vec![node]);
        assert_eq!(frames.app.session.view2d.node, Some(node));

        let control = Modifiers::COMMAND;
        for pressed in [true, false] {
            frames.run(vec![Event::Key { key: egui::Key::E, physical_key: Some(egui::Key::E), pressed, repeat: false, modifiers: control }], control);
        }

        if definition == "fx_map" {
            assert_eq!(frames.app.pattern_editor.as_ref().map(|editor| editor.node), Some(node));
            assert!(frames.app.function_editor.is_none());
        } else {
            assert_eq!(frames.app.function_editor.as_ref().and_then(|editor| editor.node), Some(node));
            assert!(frames.app.pattern_editor.is_none());
        }
        assert_eq!(frames.app.session.pkg, original);
        assert_eq!(frames.app.session.history(), history);
    }
}

#[test]
fn selected_pattern_subgraph_opens_with_control_e() {
    let mut frames = Frames::new(new_session());
    let node = NodeId(frames.app.run("graph.node.add", json!({"def": "fx_map"})).unwrap()["id"].as_u64().unwrap());
    frames.app.run("graph.select", json!({"ids": [node.0]}));
    frames.run(Vec::new(), Modifiers::NONE);
    let original = frames.app.session.pkg.clone();
    let history = frames.app.session.history();

    let control = Modifiers::COMMAND;
    frames.run(vec![Event::Key { key: egui::Key::E, physical_key: Some(egui::Key::E), pressed: true, repeat: false, modifiers: control }], control);
    frames.run(vec![Event::Key { key: egui::Key::E, physical_key: Some(egui::Key::E), pressed: false, repeat: false, modifiers: control }], control);
    assert_eq!(frames.app.pattern_editor.as_ref().map(|editor| editor.node), Some(node));
    assert_eq!(frames.app.session.pkg, original);
    assert_eq!(frames.app.session.history(), history);
    assert_eq!(frames.app.graph.rects.len(), 1);
    assert_eq!(frames.app.graph.ports.len(), 5);
    assert!(frames.canvas_text.iter().any(|label| label == "Quadrant"));

    menus::invoke(&mut frames.app, &frames.ctx, "ui.graph.parent");
    assert!(frames.app.pattern_editor.is_none());
    let response = crate::control::handle(&mut frames.app, &frames.ctx, "ui.menu.invoke", &json!({"id": "graph.node.edit"}));
    assert_eq!(response["ok"], true);
    assert_eq!(frames.app.pattern_editor.as_ref().map(|editor| editor.node), Some(node));

    frames.app.pattern_editor = None;
    frames.app.run("graph.node.add", json!({"def": "uniform"}));
    assert!(!menus::enabled(&frames.app, "graph.node.edit"));
    menus::invoke(&mut frames.app, &frames.ctx, "graph.node.edit");
    assert!(frames.app.pattern_editor.is_none());
}

#[test]
fn pattern_canvas_wires_moves_and_deletes_only_embedded_nodes() {
    use materialcraft_engine::core::{PatternGraph, PatternNodeKind, Value};

    let mut frames = Frames::new(new_session());
    let owner = NodeId(frames.app.run("graph.node.add", json!({"def": "fx_map"})).unwrap()["id"].as_u64().unwrap());
    let mut pattern = PatternGraph::default();
    let root = pattern.add(PatternNodeKind::Quadrant).unwrap();
    let child = pattern.add(PatternNodeKind::Switch).unwrap();
    let leaf = pattern.add(PatternNodeKind::Iterate).unwrap();
    pattern.nodes[0].position = [0.0, 0.0];
    pattern.nodes[1].position = [0.0, 192.0];
    pattern.nodes[2].position = [192.0, 384.0];
    frames.app.run("graph.pattern.set", json!({"id": owner.0, "pattern": pattern})).unwrap();
    let parent_camera = frames.app.ui.graph_camera;
    menus::invoke(&mut frames.app, &frames.ctx, "graph.node.edit");
    frames.run(Vec::new(), Modifiers::NONE);
    assert_eq!(frames.app.graph.rects.len(), 3);
    assert_eq!(frames.app.graph.ports.len(), 11);
    assert!(!menus::enabled(&frames.app, "graph.node.edit"));

    for (source, slot, target) in [(root, "output0", child), (root, "output1", leaf), (child, "output0", leaf)] {
        let from = frames.app.graph.ports.iter().find(|port| port.node.0 == u64::from(source) && port.port == slot).unwrap().pos;
        let to = frames.app.graph.ports.iter().find(|port| port.node.0 == u64::from(target) && !port.output).unwrap().pos;
        drag(&mut frames, from, to);
    }
    let current = |frames: &Frames| {
        let Value::PatternGraph(graph) = &frames.app.session.graph().unwrap().node(owner).unwrap().params["pattern"] else { panic!("missing pattern") };
        (**graph).clone()
    };
    assert_eq!(current(&frames).nodes[0].children, vec![Some(child), Some(leaf), None, None]);
    assert_eq!(current(&frames).nodes[1].children, vec![Some(leaf), None]);
    let before_cycle = frames.app.session.pkg.clone();
    let history = frames.app.session.history();
    let from = frames.app.graph.ports.iter().find(|port| port.node.0 == u64::from(leaf) && port.output).unwrap().pos;
    let to = frames.app.graph.ports.iter().find(|port| port.node.0 == u64::from(root) && !port.output).unwrap().pos;
    drag(&mut frames, from, to);
    assert_eq!(frames.app.session.pkg, before_cycle);
    assert_eq!(frames.app.session.history(), history);
    assert!(frames.app.status.contains("cycle"));

    let from = frames.center(NodeId(u64::from(child)));
    drag(&mut frames, from, from + vec2(35.0, 12.0));
    let moved = current(&frames).nodes[1].position;
    assert_ne!(moved, [0.0, 192.0]);
    assert!(moved.iter().all(|coordinate| coordinate % 32.0 == 0.0));
    assert_eq!(crate::properties::title(&frames.app), "Switch - Properties");
    frames.app.session.undo().unwrap();
    assert_eq!(frames.app.session.pkg, before_cycle);

    frames.app.graph.selected_wires.items.push(super::wire_id(&(owner, "parent-wire".into())));
    frames.run(vec![Event::Key { key: egui::Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
    frames.run(vec![Event::Key { key: egui::Key::Delete, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
    assert_eq!(current(&frames).nodes.len(), 2);
    assert_eq!(current(&frames).nodes[0].children[0], None);
    assert_eq!(frames.app.session.graph().unwrap().nodes.len(), 1);
    frames.app.session.undo().unwrap();
    assert_eq!(frames.app.session.pkg, before_cycle);
    for command in ["edit.selectAll", "edit.copy", "edit.paste"] {
        menus::invoke(&mut frames.app, &frames.ctx, command);
    }
    let pasted = current(&frames);
    assert_eq!(pasted.nodes.len(), 6);
    assert_eq!(pasted.nodes[3].children, vec![Some(pasted.nodes[4].id), Some(pasted.nodes[5].id), None, None]);
    assert_eq!(pasted.nodes[4].children, vec![Some(pasted.nodes[5].id), None]);
    frames.app.session.undo().unwrap();
    assert_eq!(frames.app.session.pkg, before_cycle);
    menus::invoke(&mut frames.app, &frames.ctx, "ui.graph.parent");
    frames.run(Vec::new(), Modifiers::NONE);
    assert!(frames.app.pattern_editor.is_none());
    assert_eq!(frames.app.ui.graph_camera, parent_camera);
    assert_eq!(frames.app.graph.rects.len(), 1);
}

#[test]
fn replacing_the_document_closes_the_embedded_graph() {
    let mut frames = Frames::new(new_session());
    frames.app.run("graph.node.add", json!({"def": "fx_map"})).unwrap();
    menus::invoke(&mut frames.app, &frames.ctx, "graph.node.edit");
    assert!(frames.app.pattern_editor.is_some());
    let response = crate::control::handle(&mut frames.app, &frames.ctx, "command.run", &json!({"id": "file.new", "params": {}}));
    assert_eq!(response["ok"], true);
    assert!(frames.app.pattern_editor.is_none());
}

#[test]
fn pattern_dot_has_vertical_ports_and_can_be_wired_and_moved() {
    use materialcraft_engine::core::{PatternGraph, PatternNodeKind, Value};

    let mut frames = Frames::new(new_session());
    let owner = NodeId(frames.app.run("graph.node.add", json!({"def": "fx_map"})).unwrap()["id"].as_u64().unwrap());
    let mut pattern = PatternGraph::default();
    let dot = pattern.add(PatternNodeKind::Dot).unwrap();
    let quadrant = pattern.add(PatternNodeKind::Quadrant).unwrap();
    pattern.nodes[0].position = [48.0, 0.0];
    pattern.nodes[1].position = [0.0, 192.0];
    frames.app.run("graph.pattern.set", json!({"id": owner.0, "pattern": pattern})).unwrap();
    menus::invoke(&mut frames.app, &frames.ctx, "graph.node.edit");
    frames.run(Vec::new(), Modifiers::NONE);

    let input = frames.app.graph.ports.iter().find(|port| port.node.0 == u64::from(dot) && !port.output).unwrap().pos;
    let output = frames.app.graph.ports.iter().find(|port| port.node.0 == u64::from(dot) && port.output).unwrap().pos;
    assert_eq!(input.x, output.x);
    assert!(input.y < output.y);
    let destination = frames.app.graph.ports.iter().find(|port| port.node.0 == u64::from(quadrant) && !port.output).unwrap().pos;
    drag(&mut frames, output, destination);
    let from = frames.center(NodeId(u64::from(dot)));
    drag(&mut frames, from, from + vec2(32.0, 16.0));
    let Value::PatternGraph(graph) = &frames.app.session.graph().unwrap().node(owner).unwrap().params["pattern"] else { panic!("missing pattern") };
    assert_eq!(graph.nodes[0].children, vec![Some(quadrant)]);
    assert_ne!(graph.nodes[0].position, [48.0, 0.0]);
    assert_eq!(crate::properties::title(&frames.app), "Dot - Properties");
}

#[test]
fn function_dots_wire_move_and_save_with_regular_card_geometry() {
    use materialcraft_engine::core::{FunctionGraph, Value};
    use materialcraft_engine::formats::sbs::{read_sbs, write_sbs};

    let mut frames = Frames::new(new_session());
    frames.app.run("file.new", json!({"kind": "function", "name": "Dot_sample"}));
    let mut function = FunctionGraph::default();
    let source = function.add_constant(Value::Float(3.0));
    let dot = function.add("passthrough", &[], None);
    let multiply = function.add("mul", &[], None);
    function.nodes[1].pos = [224.0, 64.0];
    function.nodes[2].pos = [416.0, 0.0];
    function.output = Some(multiply);
    frames.app.run("graph.function.set", json!({"function": function}));
    frames.run(Vec::new(), Modifiers::NONE);
    let zoom = frames.app.ui.graph_camera.zoom;
    let dot_bounds = frames.app.graph.rects.iter().find(|(id, _)| id.0 == u64::from(dot)).unwrap().1;
    let card = frames.app.graph.rects.iter().find(|(id, _)| id.0 == u64::from(multiply)).unwrap().1;

    assert!((dot_bounds.width() - frames.app.graph.port_radius * 2.0).abs() < 0.01);
    assert!((dot_bounds.height() - dot_bounds.width()).abs() < 0.01);
    assert!((card.width() / zoom - 100.0).abs() < 0.01);

    // An operator's card is the square every graph's cards share
    assert!((card.height() / zoom - 100.0).abs() < 0.01);
    assert!(!frames.canvas_text.iter().any(|text| text.contains("Reroute")));

    let dot_ports: Vec<_> = frames.app.graph.ports.iter().filter(|port| port.node.0 == u64::from(dot)).collect();

    assert_eq!(dot_ports.len(), 2);
    assert!((dot_ports[0].pos.y - dot_ports[1].pos.y).abs() < 0.01);
    assert!(dot_ports[0].pos.x < dot_ports[1].pos.x);
    assert!(frames.app.graph.ports.iter().any(|port| port.node.0 == u64::from(multiply) && port.port == "1"));

    for (from, to, input) in [(source, dot, "0"), (dot, multiply, "0"), (dot, multiply, "1")] {
        let start = frames.app.graph.ports.iter().find(|port| port.node.0 == u64::from(from) && port.output).unwrap().pos;
        let end = frames.app.graph.ports.iter().find(|port| port.node.0 == u64::from(to) && port.port == input).unwrap().pos;
        drag(&mut frames, start, end);
    }

    let graph = frames.app.session.graph().unwrap().function.as_ref().unwrap();

    assert_eq!(graph.node(dot).unwrap().inputs, vec![Some(source)]);
    assert_eq!(graph.node(multiply).unwrap().inputs, vec![Some(dot), Some(dot)]);

    let before_move = frames.app.session.pkg.clone();
    let center = frames.center(NodeId(u64::from(dot)));
    drag(&mut frames, center, center + vec2(64.0, 32.0) * zoom);
    let graph = frames.app.session.graph().unwrap().function.as_ref().unwrap();

    assert_eq!(graph.node(dot).unwrap().pos, [288.0, 96.0]);
    assert_eq!(graph.node(multiply).unwrap().inputs, vec![Some(dot), Some(dot)]);

    let bytes = write_sbs(&frames.app.session.pkg).unwrap();

    assert!(std::str::from_utf8(&bytes).unwrap().contains("<function v=\"passthrough\"/>"));

    let read = read_sbs(&bytes, "dot_sample.sbs", &|_| None).unwrap();

    assert!(read.warnings.is_empty(), "{:?}", read.warnings);

    let saved = read.pkg.graphs.iter().find(|graph| graph.name == "Dot_sample").unwrap().function.as_ref().unwrap();
    let saved_dot = saved.nodes.iter().find(|node| node.op == "passthrough").unwrap();

    assert_eq!(saved_dot.pos, [288.0, 96.0]);

    let saved_multiply = saved.nodes.iter().find(|node| node.op == "mul").unwrap();

    assert_eq!(saved_multiply.inputs, vec![Some(saved_dot.id), Some(saved_dot.id)]);

    frames.app.session.undo().unwrap();

    assert_eq!(frames.app.session.pkg, before_move);
}

#[test]
fn fixed_material_inputs_remain_visible_and_stationary_when_connected() {
    let mut frames = Frames::new(new_session());
    let source = frames.app.run("graph.node.add", json!({"def": "uniform", "at": [0, 0]})).unwrap()["id"].as_u64().unwrap();
    let target = frames.app.run("graph.node.add", json!({"def": "blend", "at": [320, 0]})).unwrap()["id"].as_u64().unwrap();
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    let visible =
        |frames: &Frames| frames.app.graph.ports.iter().filter(|port| port.node.0 == target && !port.output).map(|port| port.port.clone()).collect::<Vec<_>>();
    let inputs = frames.app.session.input_ports(NodeId(target));
    let positions: Vec<_> = frames.app.graph.ports.iter().filter(|port| port.node.0 == target).map(|port| port.pos).collect();
    assert_eq!(visible(&frames), inputs);
    for input in &inputs {
        frames.app.run("graph.connect", json!({"from": source, "to": target, "toPort": input})).unwrap();
        frames.run(Vec::new(), Modifiers::NONE);
        assert_eq!(frames.app.graph.ports.iter().filter(|port| port.node.0 == target).map(|port| port.pos).collect::<Vec<_>>(), positions);
    }
    assert_eq!(visible(&frames), inputs);
    frames.app.run("graph.disconnect", json!({"to": target, "toPort": inputs[0]})).unwrap();
    frames.run(Vec::new(), Modifiers::NONE);
    assert_eq!(visible(&frames), inputs);
    for input in &inputs[1..] {
        frames.app.run("graph.disconnect", json!({"to": target, "toPort": input})).unwrap();
    }
    frames.run(Vec::new(), Modifiers::NONE);
    assert_eq!(visible(&frames), inputs);
}

#[test]
fn processor_image_inputs_reveal_the_next_slot_and_keep_later_connections_visible() {
    for definition in ["pixel_processor", "value_processor", "fx_map"] {
        let mut frames = Frames::new(new_session());
        let source = frames.app.run("graph.node.add", json!({"def": "uniform", "at": [0, 0]})).unwrap()["id"].as_u64().unwrap();
        let target = frames.app.run("graph.node.add", json!({"def": definition, "at": [320, 0]})).unwrap()["id"].as_u64().unwrap();
        frames.app.ui.frame_all = true;
        frames.run(Vec::new(), Modifiers::NONE);
        let prefix = materialcraft_engine::nodes::image_input_prefix(definition).unwrap();
        let visible = |frames: &Frames| {
            frames
                .app
                .graph
                .ports
                .iter()
                .filter(|port| port.node.0 == target && !port.output && port.port.starts_with(prefix))
                .map(|port| port.port.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(visible(&frames), [format!("{prefix}0")], "{definition}");
        frames.app.run("graph.connect", json!({"from": source, "to": target, "toPort": format!("{prefix}0")})).unwrap();
        frames.run(Vec::new(), Modifiers::NONE);
        assert_eq!(visible(&frames), [format!("{prefix}0"), format!("{prefix}1")], "{definition}");
        frames.app.run("graph.connect", json!({"from": source, "to": target, "toPort": format!("{prefix}1")})).unwrap();
        frames.run(Vec::new(), Modifiers::NONE);
        let pair = [format!("{prefix}0"), format!("{prefix}1"), format!("{prefix}2")];

        assert_eq!(visible(&frames), pair, "{definition}");
        frames.app.run("graph.disconnect", json!({"to": target, "toPort": pair[0]})).unwrap();
        frames.run(Vec::new(), Modifiers::NONE);
        assert_eq!(visible(&frames), pair, "{definition}");
        let graph = frames.app.session.graph().unwrap();
        let sources = pair.each_ref().map(|port| graph.input_of(NodeId(target), port).map(|wire| wire.from.0));

        assert_eq!(sources, [None, Some(source), None], "{definition}");
        for slot in [0, 2, 3] {
            frames.app.run("graph.connect", json!({"from": source, "to": target, "toPort": format!("{prefix}{slot}")})).unwrap();
        }
        for slot in 0..3 {
            frames.app.run("graph.disconnect", json!({"to": target, "toPort": format!("{prefix}{slot}")})).unwrap();
        }
        frames.run(Vec::new(), Modifiers::NONE);
        assert_eq!(visible(&frames), (0..=4).map(|slot| format!("{prefix}{slot}")).collect::<Vec<_>>(), "{definition}");
        frames.app.run("graph.disconnect", json!({"to": target, "toPort": format!("{prefix}3")})).unwrap();
        frames.run(Vec::new(), Modifiers::NONE);
        assert_eq!(visible(&frames), [format!("{prefix}0")], "{definition}");
    }
}

#[test]
fn every_canvas_keeps_properties_after_deselection() {
    use materialcraft_engine::core::{FunctionGraph, Value};

    for kind in ["graph", "function", "pattern"] {
        let mut frames = Frames::new(new_session());
        let (id, title) = match kind {
            "function" => {
                frames.app.run("file.new", json!({"kind": "function"})).unwrap();
                let mut graph = FunctionGraph::default();
                let source = graph.add_constant(Value::Float(2.0));
                let id = graph.add("mul", &[source, source], None);
                graph.nodes[1].pos = [256.0, 0.0];
                graph.output = Some(id);
                frames.app.run("graph.function.set", json!({"function": graph})).unwrap();
                (NodeId(u64::from(id)), "Multiplication - Properties")
            }
            "pattern" => {
                let owner = NodeId(frames.app.run("graph.node.add", json!({"def": "fx_map"})).unwrap()["id"].as_u64().unwrap());
                frames.app.pattern_editor = Some(crate::pattern::PatternEditor::new(frames.app.session.graph, owner));
                let Value::PatternGraph(graph) = &frames.app.session.graph().unwrap().node(owner).unwrap().params["pattern"] else {
                    panic!("missing pattern graph");
                };

                (NodeId(u64::from(graph.root.unwrap())), "Quadrant - Properties")
            }
            _ => {
                let id = NodeId(frames.app.run("graph.node.add", json!({"def": "uniform"})).unwrap()["id"].as_u64().unwrap());
                (id, "Uniform color - Properties")
            }
        };
        frames.app.ui.frame_all = true;
        frames.run(Vec::new(), Modifiers::NONE);
        frames.run(Vec::new(), Modifiers::NONE);
        let original = frames.app.session.pkg.clone();
        let center = frames.center(id);
        frames.click(center, Modifiers::NONE);
        assert_eq!(crate::properties::title(&frames.app), title, "{kind}");

        let blank = frames.app.graph.view.left_bottom() + vec2(12.0, -12.0);
        for deselect in [blank, center] {
            frames.click(center, Modifiers::NONE);
            let modifiers = if deselect == center { Modifiers::CTRL | Modifiers::COMMAND } else { Modifiers::NONE };
            frames.click(deselect, modifiers);
            frames.run(Vec::new(), Modifiers::NONE);

            let empty = match kind {
                "function" => frames.app.function_editor.as_ref().unwrap().selection.is_empty(),
                "pattern" => frames.app.pattern_editor.as_ref().unwrap().selection.is_empty(),
                _ => frames.app.session.selection.is_empty(),
            };
            assert!(empty, "{kind} remained selected");
            assert_eq!(crate::properties::title(&frames.app), title, "{kind}");
            assert_eq!(frames.app.session.pkg, original);
        }
    }
}

#[test]
fn pattern_links_use_the_shared_pair_shortcut_and_preserve_node_selection() {
    use materialcraft_engine::core::{PatternGraph, PatternNodeKind, Value};

    let mut session = new_session();
    let owner = NodeId(materialcraft_engine::execute(&mut session, "graph.node.add", &json!({"def": "fx_map"})).unwrap()["id"].as_u64().unwrap());
    let mut graph = PatternGraph::with_root(PatternNodeKind::Switch);
    let first = graph.add(PatternNodeKind::Quadrant).unwrap();
    let second = graph.add(PatternNodeKind::Quadrant).unwrap();
    graph.nodes[0].children = vec![Some(first), Some(second)];
    for (node, position) in graph.nodes.iter_mut().zip([[0.0, 0.0], [-200.0, 300.0], [200.0, 300.0]]) {
        node.position = position;
    }
    materialcraft_engine::execute(&mut session, "graph.pattern.set", &json!({"id": owner.0, "pattern": graph})).unwrap();
    let original = session.pkg.clone();
    let mut frames = Frames::new(session);
    frames.app.pattern_editor = Some(crate::pattern::PatternEditor::new(frames.app.session.graph, owner));
    frames.run(Vec::new(), Modifiers::NONE);
    for (port, modifiers) in [("output1", Modifiers::NONE), ("output0", Modifiers::SHIFT)] {
        let curve = frames.app.graph.wires.iter().find(|(wire, _)| wire.0 == NodeId(1) && wire.1 == port).unwrap().1;
        frames.click(Frames::wire_midpoint(&curve), modifiers);
    }
    frames.click(frames.center(NodeId(u64::from(first))), Modifiers::SHIFT);
    assert_eq!(frames.app.pattern_editor.as_ref().unwrap().selected_wires.items.len(), 2);
    let picks = frames.app.pattern_editor.as_ref().unwrap().selected_wire_refs(&frames.app);
    assert_eq!(picks, [(NodeId(1), "output1".into()), (NodeId(1), "output0".into())]);
    assert_eq!(frames.app.pattern_editor.as_ref().unwrap().selection, vec![first]);
    let key = |key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    frames.run(vec![key(egui::Key::X)], Modifiers::NONE);
    let Value::PatternGraph(swapped) = &frames.app.session.graph().unwrap().node(owner).unwrap().params["pattern"] else { panic!() };
    assert_eq!(swapped.nodes[0].children, vec![Some(second), Some(first)]);
    assert_eq!(frames.app.pattern_editor.as_ref().unwrap().selection, vec![first]);
    frames.run(vec![key(egui::Key::X)], Modifiers::NONE);
    assert_eq!(frames.app.session.pkg, original);
    frames.run(vec![key(egui::Key::Delete)], Modifiers::NONE);
    let Value::PatternGraph(deleted) = &frames.app.session.graph().unwrap().node(owner).unwrap().params["pattern"] else { panic!() };
    assert_eq!(deleted.nodes[0].children, vec![None, None]);
    assert!(!deleted.nodes.iter().any(|node| node.id == first));
    assert!(deleted.nodes.iter().any(|node| node.id == second));
    frames.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(frames.app.session.pkg, original);
}

#[test]
fn function_output_diagnostics_use_the_canvas_corner_without_resizing_the_view() {
    use egui::accesskit::Role;
    use materialcraft_engine::{
        FunctionGraphTarget,
        core::{FunctionGraph, Value},
    };

    let mut frames = Frames::new(new_session());
    let owner = NodeId(frames.app.run("graph.node.add", json!({"def": "pixel_processor"})).unwrap()["id"].as_u64().unwrap());
    let target = FunctionGraphTarget::Parameter { node: owner, parameter: "function".into() };
    let mut graph = FunctionGraph::default();
    let source = graph.add_constant(Value::Float4([0.5; 4]));
    frames.app.run("graph.function.set", json!({"target": target, "function": graph})).unwrap();
    super::subgraph_navigation::open_function(&mut frames.app, owner, crate::function::FunctionTarget::Parameter("function".into()));
    for _ in 0..3 {
        frames.run(Vec::new(), Modifiers::NONE);
    }

    let canvas = frames.app.graph.view;
    let expected = "Expected output: Float4";
    let warning = "No output node defined";
    for message in [expected, warning] {
        let bounds = frames.rect_of(Role::Label, message);

        assert!(
            canvas.contains_rect(bounds) && bounds.center().x < canvas.center().x && bounds.top() > canvas.center().y,
            "{message} {bounds:?} in {canvas:?}"
        );
    }

    graph.output = Some(source);
    frames.app.run("graph.function.set", json!({"target": target, "function": graph})).unwrap();
    frames.run(Vec::new(), Modifiers::NONE);
    assert_eq!(frames.app.graph.view, canvas);
    assert!(frames.canvas_text.iter().any(|text| text == expected));
    assert!(!frames.canvas_text.iter().any(|text| text == warning));

    // Even a sampler outside the result branch needs its disconnected input warning while inspected
    let sampler = graph.add("samplecol", &[], Some(Value::Int2([0, 0])));
    frames.app.run("graph.function.set", json!({"target": target, "function": graph})).unwrap();
    frames.app.function_editor.as_mut().unwrap().selection = vec![sampler];
    frames.run(Vec::new(), Modifiers::NONE);
    let missing = "Image input 0 · No source connected. Sampling returns zero.";
    let bounds = frames.rect_of(Role::Label, missing);

    assert!(canvas.contains_rect(bounds) && bounds.center().x < canvas.center().x && bounds.top() > canvas.center().y);
    frames.app.function_editor.as_mut().unwrap().selection = vec![source];
    frames.run(Vec::new(), Modifiers::NONE);
    assert!(!frames.canvas_text.iter().any(|text| text == missing));
}

#[test]
fn fixed_function_inputs_remain_visible_and_stationary_when_connected() {
    use materialcraft_engine::{FunctionGraphTarget, core::FunctionGraph};

    for definition in ["function", "pixel_processor"] {
        let mut session = new_session();
        let (target, owner) = if definition == "function" {
            materialcraft_engine::execute(&mut session, "file.new", &json!({"kind": "function"})).unwrap();
            (FunctionGraphTarget::Graph, None)
        } else {
            let id = materialcraft_engine::execute(&mut session, "graph.node.add", &json!({"def": definition})).unwrap()["id"].as_u64().unwrap();
            (FunctionGraphTarget::Parameter { node: NodeId(id), parameter: "function".into() }, Some(NodeId(id)))
        };
        let mut graph = FunctionGraph::default();
        let source = graph.add_constant(materialcraft_engine::core::Value::Float(0.5));
        let greater = graph.add("gt", &[], None);
        let interpolation = graph.add("lerp", &[], None);
        for (node, position) in graph.nodes.iter_mut().zip([[0.0, 100.0], [350.0, 0.0], [350.0, 220.0]]) {
            node.pos = position;
        }
        materialcraft_engine::execute(&mut session, "graph.function.set", &json!({"target": target, "function": graph})).unwrap();
        let mut frames = Frames::new(session);
        if let Some(owner) = owner {
            super::subgraph_navigation::open_function(&mut frames.app, owner, crate::function::FunctionTarget::Parameter("function".into()));
            frames.run(Vec::new(), Modifiers::NONE);
        }
        let inputs = |frames: &Frames, id: u32| {
            frames
                .app
                .graph
                .ports
                .iter()
                .filter(|port| port.node == NodeId(u64::from(id)) && !port.output)
                .map(|port| (port.label.clone(), port.pos))
                .collect::<Vec<_>>()
        };
        let greater_ports = inputs(&frames, greater);
        let interpolation_ports = inputs(&frames, interpolation);
        assert_eq!(greater_ports.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), ["A", "B"], "{definition}");
        assert_eq!(interpolation_ports.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), ["A", "B", "Factor"], "{definition}");
        for (id, slot) in [(greater, 1), (interpolation, 2)] {
            let from = frames.app.graph.ports.iter().find(|port| port.node == NodeId(u64::from(source)) && port.output).unwrap().pos;
            let to = inputs(&frames, id)[slot].1;
            drag(&mut frames, from, to);
            assert_eq!(target.current(&frames.app.session).unwrap().node(id).unwrap().inputs[slot], Some(source));
            assert_eq!(inputs(&frames, greater), greater_ports);
            assert_eq!(inputs(&frames, interpolation), interpolation_ports);
        }
        frames.app.run("edit.undo", json!({})).unwrap();
        frames.run(Vec::new(), Modifiers::NONE);
        assert_eq!(inputs(&frames, interpolation), interpolation_ports);
    }
}

#[test]
fn function_links_swap_and_delete_without_editing_the_parent_graph() {
    use materialcraft_engine::{FunctionGraphTarget, core::FunctionGraph};

    for definition in ["function", "value_processor"] {
        let mut session = materialcraft_engine::new_session();
        let (target, owner) = if definition == "function" {
            materialcraft_engine::execute(&mut session, "file.new", &json!({"kind": "function"})).unwrap();
            (FunctionGraphTarget::Graph, None)
        } else {
            let id = materialcraft_engine::execute(&mut session, "graph.node.add", &json!({"def": definition})).unwrap()["id"].as_u64().unwrap();
            (FunctionGraphTarget::Parameter { node: NodeId(id), parameter: "function".into() }, Some(NodeId(id)))
        };
        let mut graph = FunctionGraph::default();
        let a = graph.add_constant(materialcraft_engine::core::Value::Float(1.0));
        let b = graph.add_constant(materialcraft_engine::core::Value::Float(2.0));
        let subtract = graph.add("sub", &[a, b], None);
        graph.output = Some(subtract);
        for (node, position) in graph.nodes.iter_mut().zip([[0.0, -150.0], [0.0, 150.0], [450.0, 0.0]]) {
            node.pos = position;
        }
        materialcraft_engine::execute(&mut session, "graph.function.set", &json!({"target": target, "function": graph})).unwrap();
        let mut frames = Frames::new(session);
        if let Some(owner) = owner {
            super::subgraph_navigation::open_function(&mut frames.app, owner, crate::function::FunctionTarget::Parameter("function".into()));
            frames.run(Vec::new(), egui::Modifiers::NONE);
        }
        let original = frames.app.session.pkg.clone();
        frames.app.session.reset_history();
        for (input, modifiers) in [("1", egui::Modifiers::NONE), ("0", egui::Modifiers::SHIFT)] {
            let curve = frames.app.graph.wires.iter().find(|(wire, _)| wire.0 == NodeId(u64::from(subtract)) && wire.1 == input).unwrap().1;
            frames.click(Frames::wire_midpoint(&curve), modifiers);
        }
        let picks = frames.app.function_editor.as_ref().unwrap().selected_wire_refs(&frames.app);
        let target_id = NodeId(u64::from(subtract));
        assert_eq!(picks, [(target_id, "1".into()), (target_id, "0".into())]);
        let header = frames.app.graph.rects.iter().find(|(id, _)| *id == NodeId(u64::from(a))).unwrap().1.min + vec2(12.0, 12.0);
        frames.click(header, egui::Modifiers::SHIFT);
        assert_eq!(frames.app.function_editor.as_ref().unwrap().selection, vec![a]);
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        frames.run(vec![key(egui::Key::X)], egui::Modifiers::NONE);
        assert_eq!(target.current(&frames.app.session).unwrap().node(subtract).unwrap().inputs, vec![Some(b), Some(a)], "{definition}");
        assert_eq!(frames.app.function_editor.as_ref().unwrap().selection, vec![a]);
        assert_eq!(frames.app.session.history().len(), 1);
        frames.run(vec![key(egui::Key::X)], egui::Modifiers::NONE);
        assert_eq!(frames.app.session.pkg, original);
        frames.run(vec![key(egui::Key::Delete)], egui::Modifiers::NONE);
        let remaining = target.current(&frames.app.session).unwrap();
        assert_eq!(remaining.node(subtract).unwrap().inputs, vec![None, None]);
        assert!(remaining.node(a).is_none());
        assert!(remaining.node(b).is_some());
        frames.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(frames.app.session.pkg, original);

        frames.app.run("graph.function.edit", json!({"target": target, "edit": {"action": "connect", "from": a, "to": subtract, "input": 1}})).unwrap();
        frames.app.function_editor.as_mut().unwrap().selected_wires.items =
            vec![super::wire_id(&(NodeId(u64::from(subtract)), "0".into())), super::wire_id(&(NodeId(u64::from(subtract)), "1".into()))];
        let package = frames.app.session.pkg.clone();
        let history = frames.app.session.history();
        assert!(!menus::enabled(&frames.app, "graph.wire.swap"));
        frames.run(vec![key(egui::Key::X)], egui::Modifiers::NONE);
        menus::invoke(&mut frames.app, &frames.ctx, "graph.wire.swap");
        assert_eq!(frames.app.session.pkg, package);
        assert_eq!(frames.app.session.history(), history);
    }
}

#[test]
fn wires_pulled_from_an_unconnected_input_connect_on_an_output() {
    let mut frames = Frames::new(new_session());
    let source = NodeId(frames.app.run("graph.node.add", json!({"def": "uniform", "at": [0, 0]})).unwrap()["id"].as_u64().unwrap());
    let target = NodeId(frames.app.run("graph.node.add", json!({"def": "blend", "at": [320, 0]})).unwrap()["id"].as_u64().unwrap());
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    let ports = |frames: &Frames, node: NodeId, output: bool| {
        frames.app.graph.ports.iter().filter(|port| port.node == node && port.output == output).cloned().collect::<Vec<_>>()
    };

    let (inputs, output) = (ports(&frames, target, false), ports(&frames, source, true)[0].clone());
    let wires = |frames: &Frames| {
        frames
            .app
            .session
            .graph()
            .unwrap()
            .connections
            .iter()
            .map(|wire| (wire.from, wire.from_port.clone(), wire.to, wire.to_port.clone()))
            .collect::<Vec<_>>()
    };
    let empty = frames.app.graph.view.left_bottom() + vec2(24.0, -24.0);

    assert!(!frames.app.graph.rects.iter().any(|(_, rect)| rect.expand(12.0).contains(empty)), "the drop point must be empty canvas");

    // A click, and drops on another input and on the node's own output leave the input unconnected
    let history = frames.app.session.history();
    frames.click(inputs[0].pos, Modifiers::NONE);
    frames.time += 1.0;

    assert!(frames.app.graph.search.is_none(), "a click on an input opens nothing");

    for end in [inputs[1].pos, ports(&frames, target, true)[0].pos] {
        drag(&mut frames, inputs[0].pos, end);
    }

    assert!(frames.app.graph.search.is_none());

    // Dropped on empty canvas, it searches for a node to feed the input, as an output wire does
    drag(&mut frames, inputs[0].pos, empty);

    assert!(frames.app.graph.search.as_ref().is_some_and(|search| search.wire == Some(super::node_search::SearchWire::To((target, inputs[0].port.clone())))));

    frames.app.graph.search = None;

    assert!(wires(&frames).is_empty());
    assert_eq!(frames.app.session.history(), history, "a missed wire must not add an undo step");

    // While dragging, the wire is pulled from the input; dropped on the output, it connects
    let midway = inputs[0].pos.lerp(output.pos, 0.5);
    frames.run(vec![Event::PointerMoved(inputs[0].pos)], Modifiers::NONE);
    frames.run(vec![Event::PointerButton { pos: inputs[0].pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }], Modifiers::NONE);
    frames.run(vec![Event::PointerMoved(midway)], Modifiers::NONE);

    frames.run(vec![Event::PointerMoved(output.pos)], Modifiers::NONE);
    frames.run(vec![Event::PointerButton { pos: output.pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
    frames.run(Vec::new(), Modifiers::NONE);

    assert_eq!(wires(&frames), [(source, output.port.clone(), target, inputs[0].port.clone())]);

    // The second input too; then the connected first input is unplugged by pulling its wire, as before
    drag(&mut frames, inputs[1].pos, output.pos);

    assert_eq!(wires(&frames)[1], (source, output.port.clone(), target, inputs[1].port.clone()));

    drag(&mut frames, inputs[0].pos, empty);

    assert_eq!(wires(&frames), [(source, output.port.clone(), target, inputs[1].port.clone())]);

    frames.app.session.undo().unwrap();

    assert_eq!(wires(&frames).len(), 2);
}

#[test]
fn library_annotations_follow_the_drag_modifier_in_every_editor() {
    let mut function = new_session();
    materialcraft_engine::execute(&mut function, "file.new", &json!({"kind":"function"})).unwrap();

    for mut frames in [Frames::new(new_session()), Frames::new(function), open_embedded("fx_map")] {
        frames.app.ui.prefs.library_list = true;
        frames.app.ui.library_category = "Graph items".into();
        frames.app.run("graph.grid.size", json!({"size": 32})).unwrap();
        frames.run(Vec::new(), Modifiers::NONE);

        for (label, modifiers) in [("Comment", Modifiers::CTRL | Modifiers::COMMAND), ("Pin", Modifiers::NONE)] {
            let from = frames.rect_of(egui::accesskit::Role::ListItem, label).center();
            let view = crate::annotation::camera(&frames.app);
            let center = view.center;
            let to = view.to_screen(craft_behavior::kurbo::Point::new(center.x + 11.0, center.y + 7.0));
            assert!(view.rect.contains(to));

            drag_with(&mut frames, from, to, modifiers);

            let items = frames.app.graph.annotation_target.items(&frames.app.session).unwrap();
            let pos = if label == "Comment" { items.comments.last().unwrap().pos } else { items.pins.last().unwrap().pos };
            let snapped = materialcraft_engine::graph_grid::snap_position(pos, Some(32));

            assert_eq!(pos == snapped, modifiers.is_none(), "{label} at {pos:?}");
        }
    }
}

#[test]
fn pins_and_comments_snap_on_creation_and_drag_unless_moving_freely() {
    for command in ["graph.pin.add", "graph.comment.add"] {
        let mut frames = Frames::new(new_session());
        frames.app.run("graph.grid.size", json!({"size": 20})).unwrap();
        let center = crate::annotation::camera(&frames.app).center;
        let [x, y] = materialcraft_engine::graph_grid::snap_position([center.x as f32, center.y as f32], Some(20));
        frames.app.run(command, json!({"at": [x + 12.0, y - 7.0]})).unwrap();
        frames.run(Vec::new(), Modifiers::NONE);
        let position = |frames: &Frames| {
            let graph = frames.app.session.graph().unwrap();
            egui::Vec2::from(if command == "graph.pin.add" { graph.pins[0].pos } else { graph.comments[0].pos })
        };
        let point = |frames: &Frames| {
            let graph = &frames.app.graph;
            if command == "graph.pin.add" { graph.pins[0].1.center() } else { graph.comments[0].1.center() }
        };
        assert_eq!(position(&frames), vec2(x + 20.0, y), "{command}");

        // Return to snapping from an off-grid position. The tip or origin must land on the grid even then
        for (snap, modifiers) in [(true, Modifiers::NONE), (true, Modifiers::CTRL | Modifiers::COMMAND), (false, Modifiers::NONE), (true, Modifiers::NONE)] {
            frames.app.ui.prefs.snap_to_grid = snap;
            let zoom = crate::annotation::camera(&frames.app).zoom as f32;
            let before = position(&frames);
            let from = point(&frames);
            let delta = vec2(27.0, -9.0);
            let target = before + delta;
            let expected = if snap && modifiers.is_none() { (target / 20.0).round() * 20.0 - before } else { delta };
            let to = from + delta * zoom;
            let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
            frames.run(vec![Event::PointerMoved(from)], modifiers);
            frames.run(vec![button(from, true)], modifiers);
            frames.run(vec![Event::PointerMoved(to)], modifiers);
            frames.run(Vec::new(), modifiers);
            let preview = point(&frames);

            assert_eq!(cursor::current(&frames.ctx), Some(CursorIcon::Grabbing.into()), "{command}");
            assert!(preview.distance(from + expected * zoom) < 1.0, "{command} preview {from:?} -> {preview:?}, expected {expected:?} at {zoom}");
            assert_eq!(position(&frames), before, "preview must not edit the graph");
            frames.run(vec![button(to, false)], modifiers);
            assert_ne!(cursor::current(&frames.ctx), Some(CursorIcon::Grabbing.into()), "{command}");
            frames.run(Vec::new(), Modifiers::NONE);
            assert!((position(&frames) - before - expected).length() < 0.01, "{command} commit with {modifiers:?}");
            assert!(point(&frames).distance(preview) < 1.0, "{command} jumped on release");
        }
    }
}

/// Both standalone canvases hit the pin marker and description and preserve drag undo.
#[test]
fn navigation_pins_can_be_selected_dragged_and_deleted() {
    for function in [false, true] {
        let mut session = new_session();
        if function {
            materialcraft_engine::execute(&mut session, "file.new", &json!({"kind": "function"})).unwrap();
        }
        let mut frames = Frames::new(session);
        let camera = &frames.app.ui.graph_camera;
        let center = camera.view(frames.app.graph.view).center;
        let position = egui::pos2(center.x as f32, center.y as f32);
        let id = frames.app.run("graph.pin.add", json!({"at": [position.x, position.y], "name": "Review checkpoint"})).unwrap()["id"].as_u64().unwrap();
        frames.app.run("graph.annotation.select", json!({}));
        frames.run(Vec::new(), Modifiers::NONE);
        let bounds = frames.app.graph.pins[0].1;
        let from = bounds.left_bottom() + vec2(41.0, -10.0) * (bounds.height() / 46.0);
        frames.click(from, Modifiers::NONE);
        assert_eq!(serde_json::to_value(frames.app.session.annotation_selection).unwrap(), json!({"kind": "pin", "id": id}));
        assert_eq!(crate::properties::title(&frames.app), "Navigation Pin - Properties");

        // Re-click the same marker after another inspector took over and the dock was closed
        let selected = frames.app.session.annotation_selection;
        crate::view3d::inspect(&mut frames.app, crate::view3d::Subject::Camera);
        frames.app.ui.dock.close(crate::docking::Panel::Properties);
        frames.run(Vec::new(), Modifiers::NONE);
        frames.run(Vec::new(), Modifiers::NONE);
        assert_eq!(frames.app.session.annotation_selection, selected);
        assert!(!frames.app.ui.dock.is_visible(crate::docking::Panel::Properties));
        let bounds = frames.app.graph.pins[0].1;
        let marker = bounds.left_top() + vec2(11.0, 7.0) * (bounds.height() / 46.0);
        frames.click(marker, Modifiers::NONE);
        assert!(
            frames.app.ui.dock.is_visible(crate::docking::Panel::Properties),
            "function={function} press {marker:?}, published {:?}, selected {:?}",
            frames.app.graph.pins,
            frames.app.session.annotation_selection
        );
        assert_eq!(crate::properties::title(&frames.app), "Navigation Pin - Properties");
        frames.run(Vec::new(), Modifiers::NONE);
        let from = frames.app.graph.pins[0].1.center();
        let before = frames.app.session.graph().unwrap().pins[0].pos;
        let zoom = frames.app.ui.graph_camera.zoom;
        drag(&mut frames, from, from + vec2(64.0, 32.0) * zoom);
        let after = frames.app.session.graph().unwrap().pins[0].pos;

        assert!((after[0] - before[0] - 64.0).abs() < 0.01);
        assert!((after[1] - before[1] - 32.0).abs() < 0.01);
        frames.app.session.undo().unwrap();
        assert_eq!(frames.app.session.graph().unwrap().pins[0].pos, before);
        menus::invoke(&mut frames.app, &frames.ctx, "edit.delete");
        assert!(frames.app.session.graph().unwrap().pins.is_empty());
    }
}

/// Guards production's graph navigation (prod `graph_camera.rs`): a middle drag, over empty canvas or over a node, pans
/// the view without moving a node, and the wheel zooms about the pointer.
#[test]
fn middle_drags_pan_and_the_wheel_zooms_at_the_pointer() {
    let mut frames = Frames::new(new_session());
    let node = NodeId(frames.app.run("graph.node.add", json!({"def": "uniform", "at": [0, 0]})).unwrap()["id"].as_u64().unwrap());
    frames.app.ui.frame_all = true;
    frames.run(Vec::new(), Modifiers::NONE);
    frames.run(Vec::new(), Modifiers::NONE);
    let empty = frames.app.graph.view.left_bottom() + vec2(80.0, -80.0);
    let gestures = [(empty, PointerButton::Middle, Modifiers::NONE), (frames.center(node), PointerButton::Middle, Modifiers::NONE)];
    for (from, button, modifiers) in gestures {
        let (pos, before) = (frames.app.session.graph().unwrap().node(node).unwrap().pos, frames.center(node));
        let to = from + vec2(90.0, -40.0);
        frames.run(vec![Event::PointerMoved(from)], modifiers);
        frames.run(vec![Event::PointerButton { pos: from, button, pressed: true, modifiers }], modifiers);
        for step in 1..=6 {
            frames.run(vec![Event::PointerMoved(from.lerp(to, step as f32 / 6.0))], modifiers);
        }
        frames.run(vec![Event::PointerButton { pos: to, button, pressed: false, modifiers }], modifiers);
        frames.run(Vec::new(), Modifiers::NONE);
        let moved = frames.center(node) - before;
        assert!((moved - (to - from)).length() < 1.0, "{button:?} {modifiers:?} from {from:?} panned the node on screen by {moved:?}");
        assert_eq!(frames.app.session.graph().unwrap().node(node).unwrap().pos, pos, "{button:?} {modifiers:?} moved the node");
    }

    let at = frames.center(node) + vec2(40.0, 30.0);
    let (zoom, before) = (frames.app.ui.graph_camera.zoom, frames.center(node));
    frames.run(vec![Event::PointerMoved(at)], Modifiers::NONE);
    frames.run(
        vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, 2.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        }],
        Modifiers::NONE,
    );
    frames.run(Vec::new(), Modifiers::NONE);
    assert!(frames.app.ui.graph_camera.zoom > zoom, "the wheel zooms in");
    let (was, now) = (before - at, frames.center(node) - at);
    assert!(
        now.length() > was.length() && (now.normalized() - was.normalized()).length() < 0.01,
        "the zoom holds the point under the pointer: {was:?} -> {now:?}"
    );
}

/// Distant nodes fit together. Both wheel units and a pinch can keep zooming out past that view.
#[test]
fn the_wheel_zooms_out_past_the_fit() {
    let mut frames = Frames::new(new_session());
    let mut ids = Vec::new();
    for x in [0, 32_000_000] {
        ids.push(NodeId(frames.app.run("graph.node.add", json!({"def": "uniform", "at": [x, 0]})).unwrap()["id"].as_u64().unwrap()));
    }
    frames.app.ui.frame_all = true;
    for _ in 0..4 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
    let at = frames.app.graph.view.left_bottom() + vec2(80.0, -80.0);
    frames.run(vec![Event::PointerMoved(at)], Modifiers::NONE);
    let wheel = |unit, dy| Event::MouseWheel {
        unit,
        delta: vec2(0.0, dy),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    };
    let fitted = frames.app.ui.graph_camera.zoom;
    let distance = frames.app.session.graph().unwrap().node(ids[1]).unwrap().pos[0];
    assert_eq!(distance, 32_000_000.0);
    assert!(fitted <= frames.app.graph.view.width() / distance, "fit {fitted} for {:?} across {distance} graph units", frames.app.graph.view);
    assert!(ids.iter().all(|id| frames.app.graph.view.contains(frames.center(*id))));
    let mut zooms = vec![fitted];
    for event in [wheel(egui::MouseWheelUnit::Line, -3.0), wheel(egui::MouseWheelUnit::Point, -120.0), Event::Zoom(0.5)] {
        frames.run(vec![event], Modifiers::NONE);
        for _ in 0..10 {
            frames.time += 1.0 / 30.0;
            frames.run(Vec::new(), Modifiers::NONE);
        }
        zooms.push(frames.app.ui.graph_camera.zoom);
    }
    frames.app.graph.request_view(craft_ui::canvas::ViewRequest::Command(craft_ui::canvas::ViewCommands::ZoomOut));
    for _ in 0..4 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
    zooms.push(frames.app.ui.graph_camera.zoom);
    assert!(zooms.windows(2).all(|pair| pair[1] < pair[0]), "wheel, pinch and stepped zoom continue past the fitted view: {zooms:?}");
}

/// A context row named `name` in the last frame, if a menu shows one.
fn has_menu_row(frames: &Frames, name: &str) -> bool {
    frames.access.as_ref().is_some_and(|tree| {
        tree.keys()
            .into_iter()
            .any(|key| tree.role_of(key) == Some(craft_ui::runtime::access::Role::Node(egui::accesskit::Role::MenuItem)) && tree.name_of(key) == Some(name))
    })
}

/// Guards box selection (review on #347): a drag from empty canvas selects the nodes its box touches and the links it
/// crosses, without the box having to hold a whole node or a whole link.
#[test]
fn a_drag_from_empty_canvas_selects_the_nodes_and_links_its_box_touches() {
    let mut frames = Frames::new(new_session());
    let a = NodeId(frames.app.run("graph.node.add", json!({"def": "uniform", "at": [0, 0]})).unwrap()["id"].as_u64().unwrap());
    let b = NodeId(frames.app.run("graph.node.add", json!({"def": "blur", "at": [512, 256]})).unwrap()["id"].as_u64().unwrap());
    frames.app.run("graph.connect", json!({"from": a.0, "to": b.0})).unwrap();
    frames.app.run("graph.select", json!({"ids": []}));
    frames.app.ui.frame_all = true;
    for _ in 0..3 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
    let rect = frames.app.graph.rects.iter().find(|(id, _)| *id == a).unwrap().1;
    frames.time += 1.0;
    drag(&mut frames, rect.left_top() - vec2(24.0, 24.0), rect.center());
    assert_eq!(frames.app.session.selection, vec![a], "the box over part of a node selects it");

    let curve = frames.app.graph.wires.first().unwrap().1;
    let middle = Frames::wire_midpoint(&curve);
    assert!(!frames.app.graph.rects.iter().any(|(_, rect)| rect.expand(30.0).contains(middle)), "the link's middle lies on empty canvas");
    frames.time += 1.0;
    // The link runs down to the right, so the box starts beside it and sweeps across it: a press on the link pulls it.
    let (from, to) = (middle + vec2(24.0, -48.0), middle + vec2(-24.0, 48.0));
    assert!(!frames.app.graph.rects.iter().any(|(_, rect)| rect.contains(from)), "the box starts on empty canvas");
    drag(&mut frames, from, to);
    assert_eq!(frames.app.graph.selected_wire_refs().len(), 1, "the box across a link selects it");
}

/// The side of the largest textured shape (an icon) painted inside `rect` last frame.
fn icon_side_in(frames: &Frames, rect: egui::Rect) -> f32 {
    frames.textured.iter().filter(|shape| rect.contains_rect(**shape)).map(|shape| shape.width().max(shape.height())).fold(0.0, f32::max)
}

fn assert_unfilled_dot(frames: &mut Frames, rect: egui::Rect, node: super::NodeType<'_>) {
    assert!(!frames.paints_node_tone(rect, node), "Dot still paints its node colour at {rect:?}");
    assert!(icon_side_in(frames, rect) > 0.0, "Dot needs a visible glyph at {rect:?}");
}

/// Opens the embedded graph of a new `definition` node with Ctrl+E.
fn open_embedded(definition: &str) -> Frames {
    let mut frames = Frames::new(new_session());
    let node = NodeId(frames.app.run("graph.node.add", json!({"def": definition})).unwrap()["id"].as_u64().unwrap());
    frames.app.run("graph.select", json!({"ids": [node.0]}));
    frames.run(Vec::new(), Modifiers::NONE);
    let control = Modifiers::COMMAND;
    for pressed in [true, false] {
        frames.run(vec![Event::Key { key: egui::Key::E, physical_key: Some(egui::Key::E), pressed, repeat: false, modifiers: control }], control);
    }
    for _ in 0..3 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
    frames
}

#[test]
fn fx_wire_drop_adds_and_connects_in_both_directions_as_one_edit() {
    use materialcraft_engine::core::{PatternGraph, PatternNodeKind};

    for port in ["output2", "input"] {
        let mut frames = Frames::new(new_session());
        let owner = frames.app.run("graph.node.add", json!({"def": "fx_map"})).unwrap()["id"].as_u64().unwrap();
        let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
        let root = pattern.root.unwrap();
        let child = pattern.add(PatternNodeKind::Iterate).unwrap();
        pattern.nodes[0].children[2] = Some(child);
        pattern.nodes[1].position = [0.0, 192.0];
        frames.app.run("graph.pattern.set", json!({"id": owner, "pattern": pattern})).unwrap();
        menus::invoke(&mut frames.app, &frames.ctx, "graph.node.edit");
        frames.run(Vec::new(), Modifiers::NONE);
        frames.run(Vec::new(), Modifiers::NONE);

        let original = frames.app.session.pkg.clone();
        let source = if port == "input" { child } else { root };
        let drop = frames.app.graph.view.left_top() + vec2(60.0, 60.0);
        let pull = |frames: &mut Frames| {
            let from = frames.app.graph.ports.iter().find(|hit| hit.node.0 == u64::from(source) && hit.port == port).unwrap().pos;
            drag(frames, from, drop);
        };
        frames.app.ui.prefs.wire_drop_opens_node_search = false;
        pull(&mut frames);
        assert!(!has_menu_row(&frames, "Switch"));
        frames.app.ui.prefs.wire_drop_opens_node_search = true;

        pull(&mut frames);
        for kind in PatternNodeKind::ALL {
            assert!(has_menu_row(&frames, kind.label()), "{port} should offer {kind:?}");
        }

        assert!(!has_menu_row(&frames, "Add Comment"));
        for pressed in [true, false] {
            frames.run(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
        }

        assert!(!has_menu_row(&frames, "Switch"));
        assert_eq!(frames.app.session.pkg, original);

        pull(&mut frames);
        let row = frames.rect_of(egui::accesskit::Role::MenuItem, "Switch");
        assert!(row.distance_to_pos(drop) < row.height() * 3.0, "menu row {row:?} should open by {drop:?}");
        // The menu must offer the row immediately and keep its hit target fixed throughout
        // the layer fade. Check the badge's exact ink once the layer is opaque.
        for _ in 0..4 {
            frames.run(Vec::new(), Modifiers::NONE);
            assert_eq!(frames.rect_of(egui::accesskit::Role::MenuItem, "Switch"), row);
        }
        frames.assert_node_badge(row, super::NodeType::Pattern(PatternNodeKind::Switch), "mc-op-switch");
        let dot = frames.rect_of(egui::accesskit::Role::MenuItem, PatternNodeKind::Dot.label());
        assert_unfilled_dot(&mut frames, dot, super::NodeType::Pattern(PatternNodeKind::Dot));
        let point = frames.app.pattern_editor.as_ref().unwrap().view.to_doc(drop);
        let expected =
            materialcraft_engine::graph_grid::snap_position([point.x as f32, point.y as f32], frames.app.session.snap_grid(frames.app.ui.prefs.snap_to_grid));
        frames.click(row.center(), Modifiers::NONE);
        frames.run(Vec::new(), Modifiers::NONE);

        let editor = frames.app.pattern_editor.as_ref().unwrap();
        let graph = editor.current(&frames.app).unwrap();
        let added = graph.nodes.iter().find(|node| node.kind == PatternNodeKind::Switch).expect("the chosen node was added");
        assert_eq!(added.position, expected);
        assert_eq!(editor.selection, [added.id]);
        let original_slot = graph.nodes.iter().find(|node| node.id == root).unwrap().children[2];
        if port == "input" {
            assert_eq!(added.children[0], Some(child));
            assert_eq!(original_slot, added.children[0], "dragging from a connected input preserves its existing parents");
        } else {
            assert_eq!(original_slot, Some(added.id));
        }
        frames.app.session.undo().unwrap();

        assert_eq!(frames.app.session.pkg, original);
    }
}

#[test]
fn cleanup_menu_only_offers_recursive_cleanup_in_material_graphs_and_targets_the_visible_editor() {
    use egui::accesskit::Role;
    use materialcraft_engine::core::{FunctionGraph, Value};

    let open = |frames: &mut Frames, material: bool| {
        let button = frames.rect_of(Role::Button, "Remove unused nodes");
        frames.click(button.center(), Modifiers::NONE);
        for _ in 0..3 {
            frames.run(Vec::new(), Modifiers::NONE);
        }
        assert_eq!(has_menu_row(frames, "Remove unused nodes for this graph and parameter functions"), material);
        frames.rect_of(Role::MenuItem, "Remove unused nodes for this graph only")
    };
    open(&mut Frames::new(new_session()), true);
    let mut session = new_session();
    materialcraft_engine::execute(&mut session, "file.new", &json!({"kind":"function"})).unwrap();
    for mut frames in [Frames::new(session), open_embedded("pixel_processor"), open_embedded("fx_map")] {
        if let Some(editor) = &frames.app.function_editor {
            let mut graph = FunctionGraph::default();
            graph.output = Some(graph.add_constant(Value::Float(1.0)));
            graph.add_constant(Value::Float(2.0));
            frames.app.run("graph.function.set", json!({"target": editor.command_target(), "function":graph})).unwrap();
        } else {
            let owner = frames.app.pattern_editor.as_ref().unwrap().node;
            frames.app.run("graph.pattern.edit", json!({"id": owner, "edit":{"action":"add","kind":"paramset","at":[0,200]}})).unwrap();
        }
        frames.run(Vec::new(), Modifiers::NONE);
        let size = |app: &MaterialCraftApp| {
            if let Some(editor) = &app.function_editor {
                editor.current(app).unwrap().nodes.len()
            } else {
                app.pattern_editor.as_ref().unwrap().current(app).unwrap().nodes.len()
            }
        };
        let before = size(&frames.app);
        let parent = frames.app.session.graph().unwrap().nodes.len();
        let row = open(&mut frames, false);
        frames.click(row.center(), Modifiers::NONE);
        frames.run(Vec::new(), Modifiers::NONE);
        assert_eq!(size(&frames.app), before - 1);
        assert_eq!(frames.app.session.graph().unwrap().nodes.len(), parent);
    }
}

#[test]
fn the_fx_map_toolbar_adds_its_nodes() {
    let mut frames = open_embedded("fx_map");
    let count = |frames: &Frames, kind| {
        frames
            .app
            .pattern_editor
            .as_ref()
            .and_then(|editor| editor.current(&frames.app))
            .map_or(0, |graph| graph.nodes.iter().filter(|node| node.kind == kind).count())
    };
    let before = count(&frames, materialcraft_engine::core::PatternNodeKind::Switch);
    let button = frames.rect_of(egui::accesskit::Role::Button, "Switch");
    frames.click(button.center(), Modifiers::NONE);
    frames.run(Vec::new(), Modifiers::NONE);
    assert_eq!(count(&frames, materialcraft_engine::core::PatternNodeKind::Switch), before + 1, "the Switch button adds a Switch");

    frames.size.x = 960.0;
    for _ in 0..4 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
    for label in ["Pin", "Comment", "Frame", "Dot"] {
        let button = frames.rect_of(egui::accesskit::Role::Button, label);
        assert!(icon_side_in(&frames, button) > 0.0, "{label} remains visible in a narrow FX toolbar");
        frames.click(button.center(), Modifiers::NONE);
        frames.run(Vec::new(), Modifiers::NONE);
    }
    let graph = frames.app.session.graph().unwrap();
    assert!(graph.pins.is_empty() && graph.comments.is_empty() && graph.frames.is_empty(), "the parent graph keeps its annotations");
    let pattern = frames.app.pattern_editor.as_ref().unwrap().current(&frames.app).unwrap();
    assert_eq!((pattern.annotations.pins.len(), pattern.annotations.comments.len(), pattern.annotations.frames.len()), (1, 1, 1));
    assert!(pattern.nodes.iter().any(|node| node.kind == materialcraft_engine::core::PatternNodeKind::Dot));
}

fn tiny_zoom_canvas() -> (Frames, NodeId) {
    let mut session = new_session();
    let mut next = materialcraft_engine::core::Graph::new("Widely spaced");
    next.add_node("uniform", [-1e11; 2]);
    next.add_node("uniform", [1e11; 2]);
    session.pkg.graphs.push(next);
    let mut frames = Frames::new(session);
    let id = NodeId(frames.app.run("graph.node.add", json!({"def":"uniform","at":[1e9,1e9]})).unwrap()["id"].as_u64().unwrap());
    for _ in 0..3 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
    frames.app.ui.graph_camera = crate::state::GraphCamera { pan: [0.0; 2], zoom: 2.0f32.powi(-24), ..Default::default() };
    frames.app.run("graph.select", json!({"ids":[]}));
    frames.run(Vec::new(), Modifiers::NONE);

    (frames, id)
}

#[test]
fn tiny_zoom_marquee_uses_the_release_position() {
    let (mut frames, id) = tiny_zoom_canvas();
    let target = frames.center(id);
    let start = target - vec2(16.0, 16.0);
    let modifiers = Modifiers::NONE;
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };

    frames.run(vec![Event::PointerMoved(start)], modifiers);
    frames.run(vec![button(start, true)], modifiers);
    frames.run(vec![Event::PointerMoved(start + vec2(8.0, 8.0))], modifiers);

    assert!(frames.app.session.selection.is_empty());

    frames.run(vec![Event::PointerMoved(target), button(target, false)], modifiers);

    assert_eq!(frames.app.session.selection, [id]);
}

#[test]
fn tiny_zoom_marquee_picks_nodes_where_they_are_drawn() {
    let (mut frames, id) = tiny_zoom_canvas();
    let target = frames.center(id);
    assert!(frames.app.graph.view.contains(target));
    let start = target - vec2(16.0, 16.0);
    frames.run(vec![Event::PointerMoved(start)], Modifiers::NONE);
    frames.run(vec![Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }], Modifiers::NONE);
    frames.run(vec![Event::PointerMoved(start + vec2(8.0, 8.0))], Modifiers::NONE);
    let before_escape = frames.app.session.selection.clone();
    frames.run(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
    let cancelled = frames.app.session.selection.clone();
    frames.run(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
    frames.run(vec![Event::PointerMoved(target + vec2(16.0, 16.0))], Modifiers::NONE);
    assert!(!cancelled.contains(&id), "the marquee has not reached the node at Escape: {before_escape:?} -> {cancelled:?}");
    assert_eq!(frames.app.session.selection, cancelled, "further movement of the cancelled press cannot change the selection");
    frames.run(vec![Event::PointerButton { pos: target, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
    drag(&mut frames, target - vec2(12.0, 12.0), target + vec2(12.0, 12.0));
    assert_eq!(frames.app.session.selection, [id]);

    frames.run(vec![Event::PointerMoved(start)], Modifiers::SHIFT);
    frames.run(vec![Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::SHIFT }], Modifiers::SHIFT);
    frames.run(vec![Event::PointerMoved(start + vec2(8.0, 8.0))], Modifiers::SHIFT);
    frames.app.run("graph.open", json!({"graph":1})).unwrap();
    frames.run(Vec::new(), Modifiers::SHIFT);
    assert!(frames.app.ui.graph_camera.zoom < f32::EPSILON);
    frames.run(vec![Event::PointerMoved(target)], Modifiers::SHIFT);
    assert!(frames.app.session.selection.is_empty(), "a held marquee cannot restore the previous graph's selection");
}

#[test]
fn a_command_drag_branches_a_link_and_option_click_disconnects_the_port_in_one_edit() {
    let mut frames = Frames::new(new_session());
    let mut ids = Vec::new();
    for (def, at) in [("uniform", [0, 0]), ("blur", [320, 0]), ("blur", [320, 224])] {
        ids.push(NodeId(frames.app.run("graph.node.add", json!({"def": def, "at": at})).unwrap()["id"].as_u64().unwrap()));
    }
    frames.app.run("graph.connect", json!({"from":ids[0],"to":ids[1]})).unwrap();
    frames.app.ui.frame_all = true;
    for _ in 0..3 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
    let port = |frames: &Frames, index: usize| frames.app.graph.ports.iter().find(|p| p.node == ids[index] && p.output == (index == 0)).unwrap().pos;
    let (from, to) = (port(&frames, 1), port(&frames, 2));
    drag_with(&mut frames, from, to, Modifiers::MAC_CMD | Modifiers::COMMAND);
    assert_eq!(frames.app.session.graph().unwrap().connections.len(), 2);
    frames.click(port(&frames, 0), Modifiers::ALT);
    assert!(frames.app.session.graph().unwrap().connections.is_empty());
    frames.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(frames.app.session.graph().unwrap().connections.len(), 2);
}

#[test]
fn shift_box_removes_nodes_and_option_click_splits_a_wire() {
    let mut frames = Frames::new(new_session());
    let a = NodeId(frames.app.run("graph.node.add", json!({"def":"uniform","at":[0,0]})).unwrap()["id"].as_u64().unwrap());
    let b = NodeId(frames.app.run("graph.node.add", json!({"def":"blur","at":[512,256]})).unwrap()["id"].as_u64().unwrap());
    frames.app.run("graph.connect", json!({"from":a,"to":b})).unwrap();
    frames.app.run("graph.select", json!({"ids":[a,b]})).unwrap();
    frames.app.ui.frame_all = true;
    for _ in 0..3 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
    let rect = frames.app.graph.rects.iter().find(|(id, _)| *id == a).unwrap().1;
    drag_with(&mut frames, rect.left_top() - vec2(24.0, 24.0), rect.center(), Modifiers::SHIFT);
    assert_eq!(frames.app.session.selection, [b]);
    let point = Frames::wire_midpoint(&frames.app.graph.wires[0].1);
    frames.click(point, Modifiers::ALT);
    assert_eq!(frames.app.session.graph().unwrap().connections.len(), 2);
}

#[test]
fn mac_trackpad_scroll_pans_the_graph_while_pinching_and_wheeling_zoom() {
    use egui::{MouseWheelSource, MouseWheelUnit, TouchPhase};

    // Processor and parameter graphs use the same navigation as standalone functions.
    for kind in ["material", "function", "fx_map"] {
        let mut session = new_session();
        if kind == "function" {
            materialcraft_engine::execute(&mut session, "file.new", &json!({"kind": "function"})).unwrap();
        }
        let mut frames = Frames::new(session);
        craft_ui::testing::windows::set_os(&frames.ctx, craft_host::target::Os::Mac);
        if kind == "fx_map" {
            frames.app.run("graph.node.add", json!({"def": "fx_map"})).unwrap();
            menus::invoke(&mut frames.app, &frames.ctx, "graph.node.edit");
        }
        for _ in 0..3 {
            frames.run(Vec::new(), Modifiers::NONE);
        }
        let view = |app: &MaterialCraftApp| match kind {
            "material" => app.ui.graph_camera.view(app.graph.view),
            "fx_map" => app.pattern_editor.as_ref().unwrap().view,
            _ => app.function_editor.as_ref().unwrap().view,
        };
        frames.run(vec![Event::PointerMoved(view(&frames.app).rect.center())], Modifiers::NONE);
        let scroll = |source, phase, delta| Event::MouseWheel { unit: MouseWheelUnit::Point, delta, phase, modifiers: Modifiers::NONE, source };
        for source in [MouseWheelSource::Trackpad, MouseWheelSource::Momentum] {
            let before = view(&frames.app);
            for (phase, delta) in [(TouchPhase::Start, vec2(0.0, 0.0)), (TouchPhase::Move, vec2(20.0, -45.0)), (TouchPhase::End, vec2(0.0, 0.0))] {
                frames.run(vec![scroll(source, phase, delta)], Modifiers::NONE);
            }
            frames.run(Vec::new(), Modifiers::NONE);
            let after = view(&frames.app);
            assert_eq!(after.zoom, before.zoom, "{kind}: {source:?} must not zoom the graph");
            assert!(after.center.x < before.center.x && after.center.y > before.center.y, "{kind}: the graph follows both axes of {source:?}");
        }

        for event in [Event::Zoom(1.2), scroll(MouseWheelSource::Wheel, TouchPhase::Move, vec2(0.0, 120.0))] {
            let before = view(&frames.app).zoom;
            frames.run(vec![event], Modifiers::NONE);
            frames.run(Vec::new(), Modifiers::NONE);
            assert!(view(&frames.app).zoom > before, "{kind}: pinch and a physical wheel still zoom");
        }
    }
}

#[test]
fn an_old_thumbs_preference_cannot_keep_an_empty_toolbar_above_the_canvas() {
    let mut frames = Frames::new(new_session());
    let with_tools = frames.app.graph.view.height();
    let prefs = &mut frames.app.ui.prefs;
    prefs.show_node_toolbar = false;
    prefs.show_parent_toolbar = false;
    prefs.show_align_tools = false;
    prefs.show_thumbs_toolbar = true;
    for _ in 0..3 {
        frames.run(Vec::new(), Modifiers::NONE);
    }

    assert!(frames.app.graph.view.height() > with_tools);
    let tree = frames.access.as_ref().unwrap();
    let shown = |name: &str| tree.keys().into_iter().any(|key| tree.name_of(key) == Some(name));
    assert!(shown("Graph tools") && shown("Node toolbar") && shown("Remove unused nodes"));
    for name in ["Quick nodes", "Thumbs toolbar", "Enable node image cache", "Highlight flow", "Rectangle links", "Explorer information"] {
        assert!(!shown(name), "{name} should not reserve an inactive toolbar control");
    }
}

#[test]
fn function_and_processor_quick_toolbars_contain_only_graph_helpers_and_add_a_dot() {
    use craft_ui::runtime::access::Role;
    use std::collections::BTreeSet;

    for kind in ["function", "pixel_processor"] {
        let mut frames = if kind == "function" {
            let mut session = new_session();
            materialcraft_engine::execute(&mut session, "file.new", &json!({"kind": "function"})).unwrap();
            Frames::new(session)
        } else {
            open_embedded(kind)
        };
        frames.app.ui.prefs.show_align_tools = false;
        frames.app.ui.prefs.show_thumbs_toolbar = false;
        for _ in 0..3 {
            frames.run(Vec::new(), Modifiers::NONE);
        }

        let tree = frames.access.as_ref().unwrap();
        let toolbar = tree.keys().into_iter().find(|&key| tree.role_of(key) == Some(Role::TOOLBAR) && tree.name_of(key) == Some("Quick nodes")).unwrap();
        let buttons: BTreeSet<_> = tree
            .keys()
            .into_iter()
            .filter(|&key| {
                tree.role_of(key) == Some(Role::BUTTON)
                    && std::iter::successors(tree.parent_of_key(key), |&parent| tree.parent_of_key(parent)).any(|parent| parent == toolbar)
            })
            .filter_map(|key| tree.name_of(key))
            .collect();
        // The draggable group exposes its placement menu through a keyboard-focusable grip.
        assert_eq!(buttons, BTreeSet::from(["Move quick nodes", "Pin", "Comment", "Frame", "Dot"]), "{kind}");

        let button = frames.rect_of(egui::accesskit::Role::Button, "Dot");
        assert_unfilled_dot(&mut frames, button, super::NodeType::Function("passthrough"));
        frames.click(button.center(), Modifiers::NONE);
        frames.run(Vec::new(), Modifiers::NONE);
        let editor = frames.app.function_editor.as_ref().unwrap();
        let added = editor.current(&frames.app).unwrap().node(*editor.selection.first().unwrap()).unwrap();
        assert_eq!(added.op, "passthrough", "{kind} creates a routing Dot");
    }
}

#[test]
fn a_wire_drag_starts_and_ends_on_the_outer_rims_of_the_visible_ports() {
    let mut frames = Frames::new(new_session());
    let mut add = |def, x| NodeId(frames.app.run("graph.node.add", json!({"def":def,"at":[x,0]})).unwrap()["id"].as_u64().unwrap());
    let source = add("uniform", 0);
    let target = add("blur", 240);
    frames.app.ui.frame_all = true;
    for _ in 0..4 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
    let output = frames.app.graph.ports.iter().find(|port| port.node == source && port.output).unwrap().pos;
    let input = frames.app.graph.ports.iter().find(|port| port.node == target && !port.output).unwrap().pos;
    let radius = frames
        .draw_frame(Vec::new(), Modifiers::NONE)
        .into_iter()
        .filter_map(|piece| match piece.shape {
            egui::Shape::Circle(c) if c.center.distance(output) < 0.5 => Some(c.radius),
            _ => None,
        })
        .max_by(f32::total_cmp)
        .unwrap();
    let rim = vec2(0.85 * radius, 0.0);
    assert!(!frames.app.graph.hits_port(output + vec2(1.1 * radius, 0.0)));
    drag(&mut frames, output + rim, input - rim);
    assert!(frames.app.session.graph().unwrap().connections.iter().any(|wire| wire.from == source && wire.to == target));
}

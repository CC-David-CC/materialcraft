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
fn clicking_a_node_shows_it_in_the_2d_view() {
    let (mut f, [noise, checker, split]) = three_nodes();
    // Shown explicitly first (a double-click, an output port or "View in 2D view")
    f.app.run("view.2d", json!({"node": noise.0}));
    assert_eq!(f.shown(), Some(noise));
    let at = f.center(checker);
    f.click(at, egui::Modifiers::NONE);
    assert_eq!(f.app.session.selection, vec![checker]);
    assert_eq!(f.app.session.view2d.node, Some(checker));
    assert_eq!(f.shown(), Some(checker));
    // And back
    let at = f.center(noise);
    f.click(at, egui::Modifiers::NONE);
    assert_eq!(f.app.session.view2d.node, Some(noise));
    assert_eq!(f.shown(), Some(noise));
    // The platform command modifier adds a node to the selection and shows it too
    let at = f.center(checker);
    f.click(at, egui::Modifiers::COMMAND);
    assert_eq!(f.app.session.selection, vec![noise, checker]);
    assert_eq!(f.shown(), Some(checker));
    f.app.session.selection = vec![noise, checker];
    f.app.run("view.2d", json!({"node": checker.0}));
    f.click(f.center(noise), egui::Modifiers::COMMAND);
    assert_eq!(f.app.session.selection, vec![checker]);
    assert_eq!(f.shown(), Some(checker));

    f.app.run("view.2d", json!({"node": noise.0}));
    let from = f.center(checker);
    let before = f.app.session.graph().unwrap().node(checker).unwrap().pos;
    let none = egui::Modifiers::NONE;
    // A new finger can land on this card with the last pointer position still on a different card.
    f.run(vec![egui::Event::PointerMoved(f.center(noise))], none);
    f.run(vec![egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: none }], none);
    for step in 1..=8 {
        f.run(vec![egui::Event::PointerMoved(from + vec2(5.0 * step as f32, 0.0))], egui::Modifiers::NONE);
    }
    f.run(
        vec![egui::Event::PointerButton {
            pos: from + vec2(40.0, 0.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
        egui::Modifiers::NONE,
    );
    let after = f.app.session.graph().unwrap().node(checker).unwrap().pos;
    assert_ne!(after, before);
    assert_eq!(f.shown(), Some(noise));

    f.app.run("view.2d", json!({"node": split.0, "port": 2}));
    f.click(f.center(split), egui::Modifiers::NONE);
    assert_eq!((f.app.session.view2d.node, f.app.session.view2d.port), (Some(split), 2));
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
                frames.canvas_runs.iter().any(|(_, run, _)| card.x_range().contains(run.center().x) && (run.top() - card.top()).abs() < card.height() * 0.25);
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

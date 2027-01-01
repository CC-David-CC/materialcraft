//! Reading values and node titles on the graph canvas.

use egui::{Modifiers, Rect};
use materialcraft_engine::{core::NodeId, new_session};
use serde_json::json;

use super::{NodeType, frames::Frames};

fn add(frames: &mut Frames, def: &str, at: [f32; 2]) -> NodeId {
    NodeId(frames.app.run("graph.node.add", json!({"def": def, "at": at})).unwrap()["id"].as_u64().unwrap())
}

fn settle(frames: &mut Frames) {
    for _ in 0..4 {
        frames.run(Vec::new(), Modifiers::NONE);
    }
}

/// The label and socket share a high-contrast foreground plate. A selected card crossing
/// the label must have been painted before it. The plate itself never becomes a hit target.
fn check_port_hover(frames: &mut Frames, id: NodeId, neighbor: Option<NodeId>) {
    let port = frames.app.graph.ports.iter().find(|p| p.node == id && p.output).unwrap().clone();
    let original = frames.app.session.selection.clone();
    frames.app.ui.prefs.display_connector_names = true;
    frames.run(vec![egui::Event::PointerMoved(frames.center(id))], Modifiers::NONE);
    let (card_label, card_ink) = frames
        .canvas_runs
        .iter()
        .filter(|(text, ..)| text == &port.label)
        .map(|(_, bounds, ink, ..)| (*bounds, *ink))
        .min_by(|a, b| a.0.distance_to_pos(port.pos).total_cmp(&b.0.distance_to_pos(port.pos)))
        .expect("hovering the card reveals its outside connector label");
    frames.app.ui.prefs.display_connector_names = false;
    let shapes = frames.draw_frame(vec![egui::Event::PointerMoved(port.pos)], Modifiers::NONE);
    let (index, plate) = shapes
        .iter()
        .enumerate()
        .find_map(|(i, shape)| match &shape.shape {
            // A ready preview is a white-tinted rounded texture and reaches the
            // port centre too. Only an untextured background is a label plate.
            egui::Shape::Rect(r)
                if shape.shape.texture_id() == egui::TextureId::default()
                    && r.fill == egui::Color32::WHITE
                    && r.rect.contains(port.pos)
                    && r.corner_radius.nw > 0 =>
            {
                Some((i, r))
            }
            _ => None,
        })
        .expect("a white rounded backing around the individual socket");
    let (_, label, ink, _) = frames
        .canvas_runs
        .iter()
        .find(|(text, bounds, ..)| text == &port.label && plate.rect.contains(bounds.center()))
        .expect("the foreground plate carries the port's own label");
    let env = craft_ui::runtime::env::Env::of_root(&frames.ctx);
    assert!(craft_theme::contrast_ratio(card_ink.into(), env.tokens.color.surface.canvas) >= 4.5);
    assert!(craft_theme::relative_luminance(card_ink.into()) > craft_theme::relative_luminance((*ink).into()));
    assert!(label.height() <= card_label.height() + 1.0);
    assert!(label.height() + 1.0 >= card_label.height(), "direct hover shrank {card_label:?} to {label:?}");
    assert!(craft_theme::contrast_ratio((*ink).into(), plate.fill.into()) >= 4.5);
    assert!(
        shapes[index + 1..].iter().any(|shape| matches!(&shape.shape, egui::Shape::Circle(c) if c.center.distance(port.pos) < 1.0 && c.fill != plate.fill))
    );
    if let Some(neighbor) = neighbor {
        let card = frames.app.graph.rects.iter().find(|(id, _)| *id == neighbor).unwrap().1;
        assert!(card.intersects(*label));
        let edge = shapes
            .iter()
            .rposition(|shape| {
                matches!(&shape.shape, egui::Shape::Rect(r)
            if r.rect.expand(2.0).contains_rect(card) && card.expand(2.0).contains_rect(r.rect))
            })
            .expect("selected card edge");
        assert!(index > edge);
    }
    assert_eq!(frames.app.session.selection, original);
    let off_socket = label.center();
    frames.run(vec![egui::Event::PointerMoved(off_socket)], Modifiers::NONE);
    assert!(!frames.canvas_runs.iter().any(|(text, bounds, ..)| text == &port.label && bounds.contains(off_socket)));
}

#[test]
fn hovering_a_socket_draws_in_front_of_the_selected_neighbor() {
    let mut frames = Frames::new(new_session());
    let source = add(&mut frames, "uniform", [0.0, 0.0]);
    let selected = add(&mut frames, "blur", [super::NODE_W + 12.0, 0.0]);
    frames.app.run("graph.select", json!({"ids":[selected]})).unwrap();
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    check_port_hover(&mut frames, source, Some(selected));
}

fn check_title_hover(frames: &mut Frames, id: NodeId, kind: NodeType<'_>) {
    let card = frames.app.graph.rects.iter().find(|(node, _)| *node == id).unwrap().1;
    let header = Rect::from_min_size(card.min, egui::vec2(card.width(), card.height() * super::node_kind::HEADER_HEIGHT / super::NODE_W));
    let (title, bounds, ink, font) = frames.canvas_runs.iter().find(|(_, run, ..)| header.contains(run.center())).expect("visible title");

    assert_eq!(font, &egui::FontFamily::Name(craft_ui::fonts::SEMIBOLD.into()), "{title} should use the emphasis face");
    let env = craft_ui::runtime::env::Env::of_root(&frames.ctx);
    let cx = craft_ui::style::StyleCx::of_env(&frames.ctx, &env);
    let palette = super::NodePalette::from_style(&cx);
    let band = palette.tone(kind);
    assert_eq!(*ink, craft_ui::style::rgba_color(palette.swatch_ink(band, &cx)), "{title} and its tool must use the same ink");
    assert!(craft_theme::contrast_ratio((*ink).into(), band) >= craft_theme::text_contrast_min(cx.contrast()));
    let title = title.clone();
    let left_gap = bounds.left() - card.left();

    assert!(left_gap > 0.0 && left_gap * 2.0 < card.right() - bounds.right(), "{title} should start inside the left edge of the header: {card:?}, {bounds:?}");

    let title_visible = |frames: &Frames| frames.canvas_runs.iter().any(|(text, run, ..)| *text == title && header.contains(run.center()));
    let visible_on_hover = matches!(kind, NodeType::Function(_) | NodeType::Pattern(_));

    assert!(frames.paints_node_tone(header, kind), "missing header band on {title}");
    for point in [header.center(), card.center()] {
        frames.run(vec![egui::Event::PointerMoved(point)], Modifiers::NONE);
        settle(frames);

        assert_eq!(frames.paints_node_tone(header, kind), visible_on_hover, "header band while hovering {title}");
        assert_eq!(title_visible(frames), visible_on_hover, "{title} while hovering {point:?}");
        let tree = frames.access.as_ref().unwrap();

        assert!(
            tree.keys()
                .into_iter()
                .any(|key| tree.name_of(key) == Some(title.as_str()) && tree.bounds_of(key).is_some_and(|rect| rect.contains(card.center()))),
            "the hovered card should retain its accessible name {title}"
        );
    }

    frames.run(vec![egui::Event::PointerGone], Modifiers::NONE);
    settle(frames);

    assert!(frames.paints_node_tone(header, kind), "the header band should return when the pointer leaves");
    assert!(title_visible(frames), "{title} should return when the pointer leaves");
}

fn card_outlines(frames: &mut Frames, card: Rect) -> Vec<egui::Stroke> {
    frames
        .draw_frame(Vec::new(), Modifiers::NONE)
        .into_iter()
        .filter_map(|part| match part.shape {
            egui::Shape::Rect(r) if !r.stroke.is_empty() && r.rect.expand(1.0).contains_rect(card) && card.expand(1.0).contains_rect(r.rect) => Some(r.stroke),
            _ => None,
        })
        .collect()
}

/// Every editor uses the same hover outline and a single, persistent selection edge.
fn check_card_outlines(frames: &mut Frames, card: Rect) {
    frames.run(vec![egui::Event::PointerMoved(card.center())], Modifiers::NONE);
    settle(frames);
    assert!(frames.paints_hover_outline(card));
    let hover = card_outlines(frames, card);

    assert_eq!(hover.len(), 1);

    frames.click(card.center(), Modifiers::NONE);
    frames.run(vec![egui::Event::PointerGone], Modifiers::NONE);
    settle(frames);
    let outlines = card_outlines(frames, card);
    let env = craft_ui::runtime::env::Env::of_root(&frames.ctx);

    assert_eq!(outlines.len(), 1);
    assert_eq!(outlines[0].color, craft_ui::style::rgba_color(env.tokens.color.text.normal));
    assert!(hover[0].width > outlines[0].width, "hover should have a heavier outline than selection");
}

#[test]
fn selecting_a_card_mid_hover_continues_one_edge_then_fades_it_out() {
    let mut frames = Frames::new(new_session());
    let id = add(&mut frames, "uniform", [0.0, 0.0]);
    frames.app.run("graph.select", json!({"ids":[]})).unwrap();
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    let card = frames.app.graph.rects.iter().find(|(node, _)| *node == id).unwrap().1;
    let alpha = |frames: &mut Frames| {
        let outlines = card_outlines(frames, card);

        assert!(outlines.len() <= 1, "hover and selection painted separate edges");
        outlines.first().map_or(0, |stroke| stroke.color.a())
    };
    assert_eq!(alpha(&mut frames), 0);
    frames.run(vec![egui::Event::PointerMoved(card.center())], Modifiers::NONE);
    let entering = (0..16).map(|_| alpha(&mut frames)).find(|&a| a > 0).expect("hover starts");

    frames.app.run("graph.select", json!({"ids":[id]})).unwrap();
    frames.run(vec![egui::Event::PointerGone], Modifiers::NONE);
    let mut selected = entering;
    for _ in 0..8 {
        let current = alpha(&mut frames);

        assert!(current >= selected, "selection should continue from the hover opacity");
        selected = current;
    }
    assert!(selected > entering, "the hover should have shown an intermediate opacity");

    frames.app.run("graph.select", json!({"ids":[]})).unwrap();
    let leaving: Vec<_> = (0..16).map(|_| alpha(&mut frames)).collect();

    assert!(leaving.iter().any(|&a| a > 0 && a < selected));
    assert!(leaving.windows(2).all(|pair| pair[1] <= pair[0]));
    assert_eq!(leaving.last(), Some(&0));
}

#[test]
fn hover_outlines_the_card_without_covering_the_selection() {
    let mut frames = Frames::new(new_session());
    let chosen = add(&mut frames, "uniform", [0.0, 0.0]);
    let other = add(&mut frames, "uniform", [200.0, 0.0]);
    frames.app.run("graph.select", json!({"ids":[chosen]})).unwrap();
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    let bounds = |id| frames.app.graph.rects.iter().find(|(node, _)| *node == id).unwrap().1;
    let (chosen, other) = (bounds(chosen), bounds(other));
    frames.run(vec![egui::Event::PointerMoved(other.center())], Modifiers::NONE);
    settle(&mut frames);
    assert!(frames.paints_hover_outline(other));
    let pin = frames.app.graph.ports.iter().find(|port| port.output && other.expand(1.0).contains(port.pos)).unwrap();
    let outside = pin.pos + egui::vec2(frames.app.graph.port_radius * 0.85, 0.0);
    assert!(!other.contains(outside));
    frames.run(vec![egui::Event::PointerMoved(outside)], Modifiers::NONE);
    assert!(frames.paints_hover_outline(other), "the outside of the pin still belongs to this card");
    frames.run(vec![egui::Event::PointerMoved(chosen.center())], Modifiers::NONE);
    settle(&mut frames);
    assert!(!frames.paints_hover_outline(other));
    assert!(!frames.paints_hover_outline(chosen));
    check_card_outlines(&mut frames, other);
}

#[test]
fn hovering_an_outer_pin_keeps_its_siblings_visible_without_duplicate_letters() {
    let mut frames = Frames::new(new_session());
    let blend = add(&mut frames, "blend", [0.0, 0.0]);
    frames.app.ui.prefs.display_connector_names = true;
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    let inputs: Vec<_> = frames.app.graph.ports.iter().filter(|port| port.node == blend && !port.output).cloned().collect();
    assert!(inputs.len() > 1);
    let card = frames.app.graph.rects.iter().find(|(id, _)| *id == blend).unwrap().1;
    let outer = inputs[0].pos - egui::vec2(frames.app.graph.port_radius * 0.8, 0.0);
    frames.run(vec![egui::Event::PointerMoved(outer)], Modifiers::NONE);
    settle(&mut frames);
    assert!(!frames.paints_node_tone(card, NodeType::Material("blend")));
    let shapes = frames.draw_frame(Vec::new(), Modifiers::NONE);
    for port in inputs {
        let count = frames.canvas_runs.iter().filter(|(name, bounds, ..)| name == &port.label && bounds.right() < card.left()).count();
        assert_eq!(count, 1, "expected one label for {}", port.label);
        assert!(
            !shapes.iter().any(|part| {
                matches!(&part.shape, egui::Shape::Vec(items) if items.iter().any(|item| {
                    matches!(item, egui::Shape::Text(text) if text.galley.text() == port.label && text.override_text_color.is_some())
                }))
            }),
            "an outline was painted around {}",
            port.label
        );
    }

    // Keep the card centred as the sockets get closer than the height of the lettering.
    let offset = frames.app.graph.view.size() * (0.5 / 0.125);
    frames.app.ui.graph_camera = crate::state::GraphCamera { pan: [-f64::from(offset.x), -f64::from(offset.y)], zoom: 0.125, ..Default::default() };
    settle(&mut frames);
    let inputs: Vec<_> = frames.app.graph.ports.iter().filter(|port| port.node == blend && !port.output).cloned().collect();
    frames.run(vec![egui::Event::PointerMoved(inputs[0].pos)], Modifiers::NONE);
    let label =
        |index: usize| frames.canvas_runs.iter().find(|(name, bounds, ..)| name == &inputs[index].label && bounds.right() < inputs[index].pos.x).unwrap().1;
    assert!(label(0).bottom() <= label(1).top(), "hovered {:?} overlaps {:?}", label(0), label(1));
}

#[test]
fn material_card_titles_clear_on_hover_with_or_without_a_thumbnail() {
    let mut frames = Frames::new(new_session());
    let image = add(&mut frames, "uniform", [0.0, 0.0]);
    let value = add(&mut frames, "input_value", [200.0, 0.0]);
    frames.app.run("graph.node.rename", json!({"id": image.0, "label": "Ink"})).unwrap();
    frames.app.run("graph.node.rename", json!({"id": value.0, "label": "Gain"})).unwrap();
    frames.app.ui.frame_all = true;
    settle(&mut frames);

    check_title_hover(&mut frames, image, NodeType::Material("uniform"));
    check_title_hover(&mut frames, value, NodeType::Material("input_value"));
}

#[test]
fn fractional_zoom_rasterises_titles_at_whole_pixel_sizes_inside_the_band() {
    let mut frames = Frames::new(new_session());
    let id = add(&mut frames, "uniform", [0.0, 0.0]);
    frames.app.run("graph.node.rename", json!({"id": id.0, "label": "Tint"})).unwrap();
    let mut previous = 0.0;
    for zoom in [0.83, 1.25, 1.47] {
        frames.app.ui.graph_camera.zoom = zoom;
        settle(&mut frames);
        let shapes = frames.draw_frame(Vec::new(), Modifiers::NONE);
        let card = frames.app.graph.rects.iter().find(|(node, _)| *node == id).unwrap().1;
        let band = Rect::from_min_size(card.min, egui::vec2(card.width(), super::node_kind::HEADER_HEIGHT * zoom));
        let title = shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(run) if run.galley.text() == "Tint" && band.contains(run.pos) && run.galley.job.sections[0].format.color.a() > 0 => Some(run),
                _ => None,
            })
            .expect("visible node title");

        let pixels = title.galley.job.sections[0].format.font_id.size * frames.ctx.pixels_per_point();
        assert!((pixels - pixels.round()).abs() < 0.001, "fractional title size at {zoom}: {pixels}");
        assert!(pixels > previous);
        assert!(band.contains_rect(title.galley.mesh_bounds.translate(title.pos.to_vec2())));
        previous = pixels;
    }
}

#[test]
fn moving_a_selection_keeps_every_header_visible_even_under_the_pointer() {
    use egui::{Event, PointerButton, vec2};
    let mut frames = Frames::new(new_session());
    let a = add(&mut frames, "uniform", [0.0, 0.0]);
    let b = add(&mut frames, "uniform", [200.0, 0.0]);
    frames.app.run("graph.select", json!({"ids":[a,b]})).unwrap();
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    let from = frames.center(a);
    let other = frames.center(b);
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    frames.run(vec![Event::PointerMoved(from)], Modifiers::NONE);
    frames.run(vec![button(from, true)], Modifiers::NONE);
    let to = from + vec2(40.0, 32.0);
    for step in 1..=6 {
        frames.run(vec![Event::PointerMoved(from.lerp(to, step as f32 / 6.0))], Modifiers::NONE);
    }
    settle(&mut frames);
    assert!(frames.center(b).distance(other) > 1.0, "the second node moves with the selection");
    for id in [a, b] {
        let card = frames.app.graph.rects.iter().find(|(node, _)| *node == id).unwrap().1;
        assert!(frames.paints_node_tone(card, NodeType::Material("uniform")));
        assert!(frames.canvas_runs.iter().any(|(_, run, ..)| card.contains(run.center()) && run.center().y < card.center().y));
    }
    frames.run(vec![button(to, false)], Modifiers::NONE);
    frames.run(vec![Event::PointerGone], Modifiers::NONE);
    settle(&mut frames);
    for id in [a, b] {
        let card = frames.app.graph.rects.iter().find(|(node, _)| *node == id).unwrap().1;
        assert!(frames.paints_node_tone(card, NodeType::Material("uniform")));
    }
}

#[test]
fn a_wire_drag_keeps_the_target_header_over_its_preview() {
    use egui::{Event, PointerButton};
    let mut frames = Frames::new(new_session());
    let source = add(&mut frames, "uniform", [0.0, 0.0]);
    let target = add(&mut frames, "blur", [216.0, 0.0]);
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    let output = frames.app.graph.ports.iter().find(|port| port.node == source && port.output).unwrap().pos;
    let input = frames.app.graph.ports.iter().find(|port| port.node == target && !port.output).unwrap().pos;
    let card = frames.app.graph.rects.iter().find(|(id, _)| *id == target).unwrap().1;
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    frames.run(vec![Event::PointerMoved(output)], Modifiers::NONE);
    frames.run(vec![button(output, true)], Modifiers::NONE);
    for step in 1..=6 {
        frames.run(vec![Event::PointerMoved(output.lerp(input, step as f32 / 6.0))], Modifiers::NONE);
    }
    settle(&mut frames);
    assert!(frames.paints_node_tone(card, NodeType::Material("blur")));
    frames.run(vec![button(input, false)], Modifiers::NONE);
    settle(&mut frames);
    assert!(frames.app.session.graph().unwrap().connections.iter().any(|wire| wire.from == source && wire.to == target));
    assert!(!frames.paints_node_tone(card, NodeType::Material("blur")), "ordinary hover resumes after release");
}

/// Sample the moving end between the cards, where a permanent socket or its hover plate cannot satisfy the check.
fn check_wire_endpoint(frames: &mut Frames, from: egui::Pos2, to: egui::Pos2) {
    use egui::{Event, PointerButton, Shape};

    let accent = crate::theme::Tokens::get(&frames.ctx).accent_strong;
    let endpoint = |shapes: &[egui::epaint::ClippedShape], at: egui::Pos2| {
        shapes.iter().any(|s| matches!(&s.shape, Shape::Circle(c) if s.clip_rect.contains(at) && c.center.distance(at) < 1.0 && c.fill == accent))
    };
    // Direct hover and a snapped wire must use the same joined label and socket,
    // without an extra ring or a drop outline above it
    let plate = |shapes: &[egui::epaint::ClippedShape]| {
        let (at, rect) = shapes
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, s)| match &s.shape {
                Shape::Rect(r)
                    if s.shape.texture_id() == egui::TextureId::default()
                        && r.rect.contains(to)
                        && r.corner_radius.nw > 0
                        && r.rect.height().min(r.rect.width()) < from.distance(to) * 0.5 =>
                {
                    Some((i, r))
                }
                _ => None,
            })
            .expect("the pin and label share a rounded plate");
        assert!(
            !shapes[at + 1..].iter().any(|s| match &s.shape {
                Shape::Circle(c) => c.center.distance(to) < 1.0 && !c.stroke.is_empty(),
                Shape::Rect(r) => r.rect.intersects(rect.rect) && r.fill.a() > 0 && s.clip_rect.contains(to),
                _ => false,
            }),
            "a drop decoration covered the pin"
        );
        (rect.rect, rect.fill, rect.corner_radius)
    };
    let center_ink = |shapes: &[egui::epaint::ClippedShape]| {
        shapes.iter().rev().find_map(|s| match &s.shape {
            Shape::Circle(c) if s.clip_rect.contains(to) && c.center.distance(to) < 1.0 && c.fill.a() > 0 => Some(c.fill),
            _ => None,
        })
    };
    let resting = center_ink(&frames.draw_frame(Vec::new(), Modifiers::NONE)).expect("resting socket");
    let regular = plate(&frames.draw_frame(vec![Event::PointerMoved(to)], Modifiers::NONE));
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    frames.run(vec![Event::PointerMoved(from)], Modifiers::NONE);
    frames.run(vec![button(from, true)], Modifiers::NONE);
    frames.run(vec![Event::PointerMoved(from.lerp(to, 0.2))], Modifiers::NONE);

    for fraction in [0.4, 0.6] {
        let at = from.lerp(to, fraction);
        frames.run(vec![Event::PointerMoved(at)], Modifiers::NONE);
        let shapes = frames.draw_frame(Vec::new(), Modifiers::NONE);
        assert!(endpoint(&shapes, at), "the loose end needs an accent circle at {at:?}");
    }

    frames.run(vec![Event::PointerMoved(to)], Modifiers::NONE);
    let target = frames.draw_frame(Vec::new(), Modifiers::NONE);
    assert_eq!(plate(&target), regular, "the receiving socket should match direct hover");
    assert_eq!(center_ink(&target), Some(resting), "the hover plate leaves the pin colour visible");

    frames.run(vec![button(to, false)], Modifiers::NONE);
    settle(frames);
    assert_eq!(plate(&frames.draw_frame(Vec::new(), Modifiers::NONE)), regular, "the pin should stay hovered after the drop");
    let at = from.lerp(to, 0.6);
    let shapes = frames.draw_frame(vec![Event::PointerMoved(at)], Modifiers::NONE);
    assert!(!endpoint(&shapes, at), "the marker clears after the drop");
}

fn check_fx_wire_endpoint(reverse: bool) {
    use materialcraft_engine::core::{PatternGraph, PatternNodeKind};

    let mut frames = Frames::new(new_session());
    let owner = add(&mut frames, "fx_map", [0.0; 2]);
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let root = pattern.root.unwrap();
    let child = pattern.add(PatternNodeKind::Switch).unwrap();
    pattern.nodes[1].position = [0.0, 256.0];
    frames.app.run("graph.pattern.set", json!({"id": owner.0, "pattern": pattern})).unwrap();
    frames.app.pattern_editor = Some(crate::pattern::PatternEditor::new(frames.app.session.graph, owner));
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    let ports = &frames.app.graph.ports;
    let output = ports.iter().find(|p| p.node.0 == u64::from(root) && p.port == "output0").unwrap().pos;
    let input = ports.iter().find(|p| p.node.0 == u64::from(child) && !p.output).unwrap().pos;
    let (from, to) = if reverse { (input, output) } else { (output, input) };

    check_wire_endpoint(&mut frames, from, to);

    let graph = frames.app.pattern_editor.as_ref().unwrap().current(&frames.app).unwrap();
    assert_eq!(graph.nodes[0].children[0], Some(child));
}

#[test]
fn fx_map_wire_endpoint_follows_a_drag_from_an_output() {
    check_fx_wire_endpoint(false);
}

#[test]
fn fx_map_wire_endpoint_follows_a_drag_from_an_input() {
    check_fx_wire_endpoint(true);
}

#[test]
fn material_wire_endpoint_follows_a_drag_between_cards() {
    let mut frames = Frames::new(new_session());
    let source = add(&mut frames, "uniform", [0.0, 0.0]);
    let target = add(&mut frames, "blur", [256.0, 0.0]);
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    let output = frames.app.graph.ports.iter().find(|p| p.node == source && p.output).unwrap().pos;
    let input = frames.app.graph.ports.iter().find(|p| p.node == target && !p.output).unwrap().pos;

    check_wire_endpoint(&mut frames, output, input);

    assert!(frames.app.session.graph().unwrap().connections.iter().any(|wire| wire.from == source && wire.to == target));
}

#[test]
fn function_wire_endpoint_uses_the_selected_accent_and_keeps_the_pin_type_colour() {
    use materialcraft_engine::core::{FunctionGraph, Value};

    let mut frames = Frames::new(new_session());
    let original = crate::theme::Tokens::get(&frames.ctx).accent_strong;
    frames.app.ui.prefs.accent = crate::theme::Accent::Copper;
    frames.app.run("file.new", json!({"kind": "function"})).unwrap();
    let mut graph = FunctionGraph::default();
    let constant = graph.add_constant(Value::Float(2.0));
    let multiply = graph.add("mul", &[], None);
    graph.nodes[1].pos = [256.0, 0.0];
    graph.output = Some(multiply);
    frames.app.run("graph.function.set", json!({"function": graph})).unwrap();
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    assert_ne!(crate::theme::Tokens::get(&frames.ctx).accent_strong, original);
    let ports = &frames.app.graph.ports;
    let output = ports.iter().find(|p| p.node.0 == u64::from(constant) && p.output).unwrap().pos;
    let input = ports.iter().find(|p| p.node.0 == u64::from(multiply) && p.port == "0").unwrap().pos;

    check_wire_endpoint(&mut frames, input, output);

    let function = frames.app.session.graph().unwrap().function.as_ref().unwrap();
    assert_eq!(function.node(multiply).unwrap().inputs[0], Some(constant));
}

#[test]
fn an_empty_fx_map_function_reports_the_failure_in_the_graph_corner_until_fixed() {
    use materialcraft_engine::core::{PatternGraph, PatternNodeKind};

    let mut frames = Frames::new(new_session());
    let owner = add(&mut frames, "fx_map", [0.0; 2]);
    let pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    frames.app.run("graph.pattern.set", json!({"id":owner,"pattern":pattern})).unwrap();
    frames.app.run("graph.node.function", json!({"id":owner,"param":"randomseed","base":true,"mode":"empty"})).unwrap();
    frames.app.session.cook();
    let error = frames.app.session.cooked.nodes[&owner].error.clone().unwrap();
    let warning = |frames: &Frames| {
        let view = frames.app.graph.view;
        frames.canvas_runs.iter().any(|(text, rect, ..)| text.contains(&error) && rect.left() < view.center().x && rect.top() > view.center().y)
    };
    settle(&mut frames);
    assert!(warning(&frames), "{:?}", frames.canvas_text);

    frames.app.pattern_editor = Some(crate::pattern::PatternEditor::new(frames.app.session.graph, owner));
    settle(&mut frames);
    assert!(warning(&frames), "{:?}", frames.canvas_text);

    frames.app.run("graph.node.reset", json!({"id":owner,"param":"randomseed","base":true})).unwrap();
    frames.app.session.cook();
    settle(&mut frames);
    assert!(!warning(&frames));
}

#[test]
fn fx_map_card_title_stays_visible_on_hover() {
    use materialcraft_engine::core::{PatternGraph, PatternNodeKind};

    let mut frames = Frames::new(new_session());
    let owner = add(&mut frames, "fx_map", [0.0; 2]);
    let pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let node = NodeId(u64::from(pattern.nodes[0].id));
    frames.app.run("graph.pattern.set", json!({"id": owner.0, "pattern": pattern})).unwrap();
    frames.app.pattern_editor = Some(crate::pattern::PatternEditor::new(frames.app.session.graph, owner));
    frames.app.ui.frame_all = true;
    settle(&mut frames);

    check_title_hover(&mut frames, node, NodeType::Pattern(PatternNodeKind::Quadrant));
    check_port_hover(&mut frames, node, None);
    let card = frames.app.graph.rects.iter().find(|(id, _)| *id == node).unwrap().1;
    check_card_outlines(&mut frames, card);
}

#[test]
fn dark_node_headers_and_tools_use_white_until_the_pale_families() {
    let frames = Frames::new(new_session());
    let env = craft_ui::runtime::env::Env::of_root(&frames.ctx);
    let cx = craft_ui::style::StyleCx::of_env(&frames.ctx, &env);
    let palette = super::NodePalette::from_style(&cx);
    let minimum = craft_theme::text_contrast_min(cx.contrast());
    let colored = ["blur", "uniform", "hsl", "gradient_map", "text"].map(NodeType::Material);

    for kind in colored.into_iter().chain([NodeType::Function("min")]) {
        let band = palette.tone(kind);
        let ink = palette.swatch_ink(band, &cx);
        assert_eq!(ink, craft_theme::Rgba::WHITE, "{band:?}");
        assert!(craft_theme::contrast_ratio(ink, band) >= minimum);
    }

    for def in ["directional_blur", "levels", "blend"] {
        let band = palette.tone(NodeType::Material(def));
        let ink = palette.swatch_ink(band, &cx);
        assert!(craft_theme::relative_luminance(ink) < craft_theme::relative_luminance(band), "{def}");
        assert!(craft_theme::contrast_ratio(ink, band) >= minimum);
    }
}

#[test]
fn switching_brightness_keeps_operation_colours_and_readable_graph_markings() {
    use super::node_colors::NodeColors;
    use craft_theme::contrast_ratio;
    use craft_ui::{contract::ShowContainer as _, layout_components::Stack, runtime::env::Env, style::StyleCx};
    use materialcraft_engine::{core::PatternNodeKind, nodes::PortKind};

    // Reuse one context so the canvas scope cache sees consecutive changes of brightness.
    let ctx = egui::Context::default();
    crate::MaterialCraftApp::install_headless_runtime(&ctx, None).unwrap();
    let mut app = crate::MaterialCraftApp::headless(new_session(), crate::UiState::default());
    let mut original = None;
    let kinds = [NodeType::Material("blur"), NodeType::Material("blend"), NodeType::Function("min"), NodeType::Pattern(PatternNodeKind::Quadrant)];
    for (theme, mode) in crate::appearance::brightness_choices() {
        app.ui.prefs.appearance.theme = Some(theme);
        app.ui.prefs.appearance.mode = Some(mode);
        eframe::App::raw_input_hook(&mut app, &ctx, &mut egui::RawInput::default());
        let mut swatches = None;
        ctx.run_ui(egui::RawInput::default(), |ui| {
            let root = Env::of(ui);
            let theme = crate::appearance::graph_theme(ui, &app.ui.prefs);
            Stack::new().theme(theme).show(ui, |ui, _| {
                let env = Env::of(ui);
                let cx = StyleCx::of_env(ui.ctx(), &env);
                let colors = NodeColors::for_ports(&cx);
                let palette = super::NodePalette::from_style(&cx);
                let bands = kinds.map(|kind| {
                    let band = palette.tone(kind);
                    (band, palette.header_ink(band, &cx))
                });
                swatches = Some((bands, colors.port(PortKind::Color)));
                assert_eq!(colors.ground(), root.tokens.color.surface.canvas);
                assert!(contrast_ratio(colors.selected_caption, colors.card_fill) >= 4.5);
                assert!(contrast_ratio(colors.wire, colors.ground()) >= 3.0);
                assert!(contrast_ratio(colors.wire_selected, colors.ground()) >= 3.0);
                assert!(contrast_ratio(colors.hover_outline(), colors.ground()) >= 3.0);
                assert!(contrast_ratio(colors.port_rim, colors.port(PortKind::Gray)) >= 3.0);
            });
        })
        .textures_delta
        .clear();
        let swatches = swatches.expect("drawn canvas");
        assert_eq!(swatches, *original.get_or_insert(swatches));
    }
}

#[test]
fn material_node_titles_contrast_with_their_bands() {
    let mut frames = Frames::new(new_session());
    for (index, def) in ["uniform", "input_value", "blend", "output", "pixel_processor"].into_iter().enumerate() {
        add(&mut frames, def, [index as f32 * 300.0, 0.0]);
    }
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    let env = craft_ui::runtime::env::Env::of_root(&frames.ctx);
    let cx = craft_ui::style::StyleCx::of_env(&frames.ctx, &env);
    let palette = super::NodePalette::from_style(&cx);
    let minimum = craft_theme::text_contrast_min(cx.contrast());
    let graph = frames.app.session.graph().unwrap();

    assert_eq!(frames.app.graph.rects.len(), graph.nodes.len());
    for &(id, card) in &frames.app.graph.rects {
        let node = graph.node(id).unwrap();
        let tone = palette.tone(super::NodeType::Material(&node.def));
        let band = Rect::from_min_size(card.min, egui::vec2(card.width(), 0.18 * card.height()));
        let mut titles = frames.canvas_runs.iter().filter(|(_, run, ..)| band.expand(1.0).contains(run.center())).peekable();

        assert!(titles.peek().is_some(), "{} has no visible title", node.def);
        for (_, _, ink, _) in titles {
            let painted = craft_theme::Rgba::from(*ink);

            assert!(craft_theme::contrast_ratio(painted, tone) >= minimum, "{}: title {painted:?} over {tone:?}", node.def);
        }
    }
}

/// A function node shows its value as text and no field to edit it: values are edited in the Properties panel.
#[test]
fn function_cards_keep_their_titles_on_hover_and_show_values_without_fields() {
    let mut session = new_session();
    materialcraft_engine::execute(&mut session, "file.new", &json!({"kind": "function"})).unwrap();
    let mut function = materialcraft_engine::core::FunctionGraph::default();
    let constant = function.add_constant(materialcraft_engine::core::Value::Float(2.5));
    function.add_constant(materialcraft_engine::core::Value::Float4([1.0, 2.0, 3.0, 4.0]));
    function.nodes[1].pos = [256.0, 64.0];
    function.output = Some(constant);
    materialcraft_engine::execute(&mut session, "graph.function.set", &json!({"function": function})).unwrap();
    let mut frames = Frames::new(session);
    settle(&mut frames);
    let view = frames.app.graph.view;

    assert_eq!(frames.app.graph.rects.iter().filter(|(_, rect)| view.contains_rect(*rect)).count(), 2, "both scalar and vector cards are visible");
    let tree = frames.access.as_ref().expect("canvas accessibility tree");
    for key in tree.keys() {
        if matches!(tree.role_of(key), Some(craft_ui::runtime::access::Role::Node(egui::accesskit::Role::SpinButton | egui::accesskit::Role::TextInput))) {
            assert!(!tree.bounds_of(key).is_some_and(|bounds| view.contains_rect(bounds)), "no value field on the canvas");
        }
    }
    assert!(frames.canvas_text.iter().any(|text| text.contains("2.5")), "the value shows as text: {:?}", frames.canvas_text);
    check_title_hover(&mut frames, NodeId(u64::from(constant)), NodeType::Function("const_float1"));
    check_port_hover(&mut frames, NodeId(u64::from(constant)), None);
    let card = frames.app.graph.rects.iter().find(|(id, _)| id.0 == u64::from(constant)).unwrap().1;
    check_card_outlines(&mut frames, card);
}

#[test]
fn information_menu_highlights_and_runs_the_row_under_the_pointer() {
    use egui::accesskit::Role;

    let mut frames = Frames::new(new_session());
    // Only the graph's Information button should be visible
    frames.app.ui.dock.close(crate::docking::Panel::Explorer);
    settle(&mut frames);
    frames.click(frames.rect_of(Role::Button, "Information").center(), Modifiers::NONE);
    settle(&mut frames);

    let row = frames.rect_of(Role::MenuItemCheckBox, "Display node format");
    let pointer = row.center();
    frames.run(vec![egui::Event::PointerMoved(pointer)], Modifiers::NONE);
    let shapes = frames.draw_frame(Vec::new(), Modifiers::NONE);
    assert!(
        shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Rect(fill)
            if fill.fill.a() > 0 && row.expand(1.0).contains_rect(fill.rect) && fill.rect.expand(1.0).contains_rect(row))
        }),
        "hover should highlight the entire row"
    );

    let previous = frames.app.ui.prefs.display_node_format;
    frames.click(pointer, Modifiers::NONE);
    assert_ne!(frames.app.ui.prefs.display_node_format, previous);
}

#[test]
fn function_information_menu_only_offers_supported_options() {
    use egui::accesskit::Role;

    let mut session = new_session();
    materialcraft_engine::execute(&mut session, "file.new", &json!({"kind": "function"})).unwrap();
    let mut frames = Frames::new(session);
    frames.app.ui.dock.close(crate::docking::Panel::Explorer);
    settle(&mut frames);
    frames.click(frames.rect_of(Role::Button, "Information").center(), Modifiers::NONE);
    settle(&mut frames);

    let tree = frames.access.as_ref().unwrap();
    for key in tree.keys() {
        assert!(!matches!(tree.name_of(key), Some("Display node format" | "Display timings" | "Display node badges")));
    }
    assert!(frames.rect_of(Role::MenuItemCheckBox, "Display connector name").is_positive());
}

#[test]
fn node_format_only_captions_images_and_leaves_live_values_in_the_card() {
    let mut session = materialcraft_engine::sample_session();
    let graph = session.graph().unwrap();
    let input = graph.nodes.iter().find(|n| n.def == "input_value").unwrap().id;
    let image = graph.nodes.iter().find(|n| n.def == "pixel_processor").unwrap().id;
    let output = graph.nodes.iter().find(|n| n.def == "output" && materialcraft_engine::eval::identifier(n) == "brightness_value").unwrap().id;
    session.cook();
    let mut frames = Frames::new(session);
    frames.app.ui.frame_all = true;
    settle(&mut frames);

    let card = |frames: &Frames, node| frames.app.graph.rects.iter().find(|(id, _)| *id == node).unwrap().1;
    let caption = |frames: &Frames, node| {
        let rect = card(frames, node);
        frames
            .canvas_runs
            .iter()
            .find(|(_, bounds, ..)| rect.contains(bounds.center()) && bounds.center().y > rect.center().y + rect.height() * 0.25)
            .map(|(text, ..)| text.clone())
    };
    let check_value = |frames: &Frames, node, value: &str| {
        let rect = card(frames, node);
        let (_, bounds, ..) = frames
            .canvas_runs
            .iter()
            .find(|(text, bounds, ..)| text == value && rect.contains(bounds.center()))
            .unwrap_or_else(|| panic!("missing live value {value}"));
        let mut body = rect;
        body.min.y += super::node_kind::HEADER_HEIGHT * rect.width() / super::NODE_W;
        assert!(body.center().distance(bounds.center()) <= 1.0, "center {value} in the body below the title");
        assert_eq!(caption(frames, node), None, "a scalar has no image format");
    };
    check_value(&frames, input, "0.35");
    check_value(&frames, output, "0.7");
    assert!(caption(&frames, image).unwrap().contains(" - L"));

    frames.app.run("graph.node.param", json!({"id": input, "param": "default", "value": 0.25})).unwrap();
    frames.app.session.cook();
    settle(&mut frames);
    check_value(&frames, output, "0.5");

    frames.app.ui.prefs.display_node_format = false;
    settle(&mut frames);
    check_value(&frames, output, "0.5");
    assert!(caption(&frames, image).is_none());
}

#[test]
fn pin_stacks_and_wire_endpoints_are_centred_on_the_full_card() {
    let mut frames = Frames::new(new_session());
    let source = add(&mut frames, "uniform", [0.0, 0.0]);
    let blend = add(&mut frames, "blend", [200.0, 0.0]);
    frames.app.run("graph.connect", json!({"from": source, "to": blend, "toPort": "background"})).unwrap();
    frames.app.ui.frame_all = true;
    settle(&mut frames);

    let center = frames.center(blend).y;
    let inputs: Vec<_> = frames.app.graph.ports.iter().filter(|p| p.node == blend && !p.output).map(|p| p.pos.y).collect();
    let [top, middle, bottom] = inputs[..] else { panic!("expected the three Blend inputs") };
    assert!(top < middle && middle < bottom);
    assert!((middle - center).abs() < 0.5);
    assert!(((center - top) - (bottom - center)).abs() < 0.5);

    let [from, _, _, to] = frames.app.graph.wires[0].1;
    assert!((from.y - frames.center(source).y).abs() < 0.5);
    assert!((to.y - middle).abs() < 0.5);
}

#[test]
fn card_ports_are_complete_and_the_reroute_has_three_separate_circles() {
    let mut frames = Frames::new(new_session());
    let blend = add(&mut frames, "blend", [0.0, 0.0]);
    let dot = add(&mut frames, "dot", [200.0, 50.0]);
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    let shapes = frames.draw_frame(vec![egui::Event::PointerGone], Modifiers::NONE);
    let center = frames.app.graph.rects.iter().find(|(id, _)| *id == dot).unwrap().1;
    let rims = shapes
        .iter()
        .filter(
            |part| matches!(&part.shape, egui::Shape::Circle(c) if c.center.distance(center.center()) < 0.5 && (c.radius * 2.0 - center.width()).abs() < 0.5),
        )
        .count();
    assert_eq!(rims, 1, "a second full disk leaves a fringe at the edge of the Dot");
    for node in [blend, dot] {
        let ports: Vec<_> = frames.app.graph.ports.iter().filter(|port| port.node == node).collect();
        assert!(ports.iter().any(|port| port.output) && ports.iter().any(|port| !port.output));
        for port in ports {
            let (clip, circle) = shapes
                .iter()
                .filter_map(|piece| match &piece.shape {
                    egui::Shape::Circle(circle) if circle.center.distance(port.pos) < 0.5 => Some((piece.clip_rect, circle)),
                    _ => None,
                })
                .max_by(|a, b| a.1.radius.total_cmp(&b.1.radius))
                .expect("socket at its wire anchor");
            let radius = circle.radius + circle.stroke.width * 0.5;
            let bounds = Rect::from_center_size(circle.center, egui::Vec2::splat(radius * 2.0));
            assert!((bounds.width() - center.width()).abs() < 0.5, "Dot centre and both kinds of socket should match");
            let env = craft_ui::runtime::env::Env::of_root(&frames.ctx);
            let ground = craft_ui::style::rgba_color(env.tokens.color.surface.canvas);
            let rims: Vec<_> = shapes
                .iter()
                .filter_map(|piece| match &piece.shape {
                    egui::Shape::Circle(c) if c.center.distance(port.pos) < 0.5 && c.radius + c.stroke.width * 0.5 >= radius - 0.1 => {
                        Some(if c.stroke.is_empty() { c.fill } else { c.stroke.color })
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(rims, [ground], "one graph-coloured rim at {port:?}");
            assert!(clip.contains_rect(bounds), "clipped {node:?} socket {bounds:?} to {clip:?}");
            if node == dot {
                assert!(!center.intersects(bounds), "the connector overlaps the move handle");
            }
        }
    }
}

fn pin_inks(shapes: &[egui::epaint::ClippedShape], at: egui::Pos2) -> Vec<egui::Color32> {
    use egui::Shape;
    shapes
        .iter()
        .filter_map(|part| match &part.shape {
            Shape::Circle(c) if c.center.distance(at) < 0.5 => Some(c.fill),
            Shape::Path(path) if path.fill.a() > 0 && path.points.first()?.lerp(*path.points.last()?, 0.5).distance(at) < 0.5 => Some(path.fill),
            _ => None,
        })
        .collect::<Vec<_>>()
}

#[test]
fn reversed_reroute_chains_match_their_endpoint_sockets() {
    let mut frames = Frames::new(new_session());
    let source = add(&mut frames, "uniform", [0.0, 0.0]);
    let dots = [220.0, 310.0, 400.0].map(|x| add(&mut frames, "dot", [x, 64.0]));
    let target = add(&mut frames, "blur", [500.0, 0.0]);
    let chain = [source, dots[0], dots[1], dots[2], target];
    for pair in chain.windows(2).rev() {
        frames.app.run("graph.connect", json!({"from":pair[0],"to":pair[1]})).unwrap();
    }

    frames.app.session.cook();
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    let shapes = frames.draw_frame(vec![egui::Event::PointerGone], Modifiers::NONE);

    let wire = |id| frames.app.graph.wires.iter().find(|(wire, _)| wire.0 == id).unwrap().1;
    let input = pin_inks(&shapes, wire(dots[0])[0]);
    let output = pin_inks(&shapes, wire(target)[3]);

    assert_ne!(input, output);
    for pair in chain[1..].windows(2) {
        assert_eq!(pin_inks(&shapes, wire(pair[0])[3]), input);
        assert_eq!(pin_inks(&shapes, wire(pair[1])[0]), output);
    }
}

#[test]
fn a_reroute_mirrors_each_connected_socket_and_only_its_center_brightens_on_selection() {
    let mut frames = Frames::new(new_session());
    let source = add(&mut frames, "uniform", [0.0, 0.0]);
    let dot = add(&mut frames, "dot", [220.0, 64.0]);
    let target = add(&mut frames, "blur", [360.0, 0.0]);
    for (from, to) in [(source, dot), (dot, target)] {
        frames.app.run("graph.connect", json!({"from":from.0, "to":to.0})).unwrap();
    }
    frames.app.run("graph.select", json!({"ids":[]})).unwrap();
    frames.app.session.cook();
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    let before = frames.draw_frame(vec![egui::Event::PointerGone], Modifiers::NONE);
    let center = frames.app.graph.rects.iter().find(|(id, _)| *id == dot).unwrap().1.center();
    let wire = |id| frames.app.graph.wires.iter().find(|(wire, _)| wire.0 == id).unwrap().1;
    let [source_pin, _, _, left] = wire(dot);
    let [right, _, _, target_pin] = wire(target);
    let pins = |shapes: &[egui::epaint::ClippedShape]| [left, right].map(|pos| pin_inks(shapes, pos));
    let expected = [source_pin, target_pin].map(|pos| pin_inks(&before, pos));

    assert_ne!(expected[0], expected[1]);
    assert_eq!(pins(&before), expected);
    frames.run(vec![egui::Event::PointerMoved(center)], Modifiers::NONE);
    settle(&mut frames);
    let hovered = frames.draw_frame(Vec::new(), Modifiers::NONE);
    let env = craft_ui::runtime::env::Env::of_root(&frames.ctx);
    let highlight = craft_ui::style::rgba_color(crate::appearance::graphite::highlight_ink(&env.tokens));

    assert_eq!(pin_inks(&hovered, center).last(), Some(&highlight));
    assert_eq!(pins(&hovered), expected);
    frames.run(vec![egui::Event::PointerGone], Modifiers::NONE);
    frames.app.run("graph.select", json!({"ids":[dot.0]})).unwrap();
    settle(&mut frames);
    let after = frames.draw_frame(Vec::new(), Modifiers::NONE);

    assert_eq!(pins(&after), expected);
    assert_eq!(pin_inks(&after, center).last(), Some(&highlight));
    let brightness = |shapes: &[egui::epaint::ClippedShape]| pin_inks(shapes, center).last().unwrap().intensity();

    assert!(brightness(&after) > brightness(&before));
}

/// Highlight only the selected branch. Both ends retain their type colours and input marks.
#[test]
fn selecting_a_node_lights_its_wire_without_recolouring_the_sockets() {
    use egui::{Color32, Pos2, Shape, epaint::ColorMode};

    fn wire_ink(shape: &Shape, to: Pos2) -> Option<Color32> {
        match shape {
            Shape::Vec(items) => items.iter().rev().find_map(|part| wire_ink(part, to)),
            Shape::Path(path) if path.points.last()?.distance(to) < 0.5 && !path.closed => {
                if let ColorMode::Solid(ink) = path.stroke.color {
                    Some(ink)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    let mut frames = Frames::new(new_session());
    let source = add(&mut frames, "uniform", [0.0, 80.0]);
    let first = add(&mut frames, "blur", [240.0, 0.0]);
    let second = add(&mut frames, "blur", [240.0, 160.0]);
    for target in [first, second] {
        frames.app.run("graph.connect", json!({"from":source.0,"to":target.0})).unwrap();
    }

    frames.app.run("graph.select", json!({"ids":[]})).unwrap();

    // A generic output picks up its image type on the first cook, independently of selection
    frames.app.session.cook();
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    let wires = frames.app.graph.wires.clone();
    let end = |target| wires.iter().find(|(wire, _)| wire.0 == target).unwrap().1;
    let [from, _, _, to] = end(first);
    let other = end(second)[3];
    let socket_inks = |shapes: &[egui::epaint::ClippedShape]| [from, to, other].map(|at| pin_inks(shapes, at));
    let before = frames.draw_frame(Vec::new(), Modifiers::NONE);
    let idle = before.iter().find_map(|part| wire_ink(&part.shape, to)).expect("idle wire");
    let sockets = socket_inks(&before);

    assert!(sockets[1].len() > sockets[0].len(), "the image input adds a split fill and a centre mark");

    frames.app.run("graph.select", json!({"ids":[first.0]})).unwrap();
    settle(&mut frames);
    let shapes = frames.draw_frame(Vec::new(), Modifiers::NONE);
    let ink_at = |at| shapes.iter().find_map(|part| wire_ink(&part.shape, at)).expect("visible wire");
    let selected = ink_at(to);

    assert_ne!(selected, idle);
    assert_eq!(ink_at(other), idle);
    assert_eq!(frames.app.graph.wires, wires);
    assert_eq!(socket_inks(&shapes), sockets);

    let card = frames.app.graph.rects.iter().find(|(id, _)| *id == first).unwrap().1;

    assert!(frames.paints_node_tone(card, NodeType::Material("blur")));
}

fn badges(frames: &mut Frames, id: NodeId) -> Vec<Rect> {
    let shapes = frames.draw_frame(Vec::new(), Modifiers::NONE);
    let card = frames.app.graph.rects.iter().find(|(node, _)| *node == id).unwrap().1;
    shapes
        .iter()
        .filter_map(|part| {
            let egui::Shape::Circle(circle) = &part.shape else { return None };
            let bounds = part.shape.visual_bounding_rect();
            (part.clip_rect.contains_rect(bounds)
                && !circle.stroke.is_empty()
                && card.x_range().contains(circle.center.x)
                && bounds.bottom() < card.top()
                && bounds.bottom() > card.top() - bounds.height())
            .then_some(bounds)
        })
        .collect()
}

#[test]
fn view_badges_follow_the_pinned_image_and_material_assignments() {
    let mut frames = Frames::new(new_session());
    let first = add(&mut frames, "uniform", [0.0, 0.0]);
    let second = add(&mut frames, "uniform", [240.0, 0.0]);
    frames.app.run("graph.select", json!({"ids": [first]})).unwrap();
    frames.app.run("view.2d", json!({"node": first})).unwrap();
    frames.app.run("view.3d.assign", json!({"node": first, "channel": "baseColor"})).unwrap();
    frames.app.ui.frame_all = true;
    settle(&mut frames);

    let all = badges(&mut frames, first);

    assert_eq!(all.len(), 3);
    assert!(all.windows(2).all(|pair| !pair[0].intersects(pair[1])));
    assert!(badges(&mut frames, second).is_empty());
    let tree = frames.access.as_ref().unwrap();

    assert!(
        tree.keys()
            .into_iter()
            .filter_map(|key| tree.description_of(key))
            .any(|text| { text.contains("Shown in the 2D and 3D views") && text.contains("Displayed in Properties") })
    );
    for (badge, hint) in all.iter().zip(["Displayed in 2D", "Displayed in 3D", "Displayed in Properties"]) {
        frames.run(vec![egui::Event::PointerMoved(badge.center())], Modifiers::NONE);
        frames.time += 1.0;
        settle(&mut frames);
        assert!(frames.canvas_text.iter().any(|text| text == hint), "missing {hint}: {:?}", frames.canvas_text);
    }

    // Returning after the shared grace period starts a fresh hover
    let image = all[0].center();
    frames.app.ui.prefs.display_node_badges = false;
    frames.run(vec![egui::Event::PointerMoved(image)], Modifiers::NONE);
    frames.time += craft_ui::contract::tooltip::GRACE;
    frames.app.ui.prefs.display_node_badges = true;
    frames.run(Vec::new(), Modifiers::NONE);
    assert!(!frames.canvas_text.iter().any(|text| text == "Displayed in 2D"));
    frames.time += craft_ui::contract::tooltip::DELAY;
    settle(&mut frames);
    assert!(frames.canvas_text.iter().any(|text| text == "Displayed in 2D"));

    // A press and drag must hide the text even during the exit fade
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    frames.run(vec![button(image, true)], Modifiers::NONE);
    assert!(!frames.canvas_text.iter().any(|text| text == "Displayed in 2D"));
    let material = all[1].center();
    frames.run(vec![egui::Event::PointerMoved(material)], Modifiers::NONE);
    assert!(!frames.canvas_text.iter().any(|text| text == "Displayed in 3D"));
    frames.run(vec![button(material, false)], Modifiers::NONE);

    // The badge and the space between it and the card shrink with the graph
    let card = |frames: &Frames| frames.app.graph.rects.iter().find(|(node, _)| *node == first).unwrap().1;
    let large = card(&frames);
    frames.app.ui.graph_camera.zoom *= 0.5;
    settle(&mut frames);
    let smaller = badges(&mut frames, first);
    let small = card(&frames);

    assert!(small.width() < large.width());
    assert_eq!(smaller.len(), all.len());
    let scale = small.width() / large.width();
    for (before, after) in all.iter().zip(smaller) {
        assert!((before.width() * scale - after.width()).abs() < 0.1);
        assert!(((before.center() - large.left_top()) * scale - (after.center() - small.left_top())).length() < 0.1);
    }

    assert!(crate::view2d::toggle_pin(&mut frames.app));
    assert!(crate::properties::toggle_pin(&mut frames.app));
    frames.app.run("graph.select", json!({"ids": [second]})).unwrap();
    frames.app.run("view.3d.assign", json!({"node": second, "channel": "roughness"})).unwrap();
    settle(&mut frames);
    assert_eq!(badges(&mut frames, first).len(), 3);
    assert_eq!(badges(&mut frames, second).len(), 1, "both material sources show a 3D badge");

    assert!(!crate::properties::toggle_pin(&mut frames.app));
    settle(&mut frames);
    assert_eq!(badges(&mut frames, first).len(), 2);
    assert_eq!(badges(&mut frames, second).len(), 2, "Properties follows the selection again");

    frames.app.run("view.3d.assign", json!({"node": second, "channel": "baseColor"})).unwrap();
    settle(&mut frames);

    assert_eq!(badges(&mut frames, first).len(), 1);
    assert_eq!(badges(&mut frames, second).len(), 2, "two material channels on one node share its 3D badge");

    frames.app.ui.prefs.display_node_badges = false;
    assert!(badges(&mut frames, first).is_empty());
    assert!(badges(&mut frames, second).is_empty());

    frames.app.ui.prefs.display_node_badges = true;
    assert!(!crate::view2d::toggle_pin(&mut frames.app));
    let dot = add(&mut frames, "dot", [215.0, 64.0]);
    frames.app.run("graph.connect", json!({"from":first,"to":dot})).unwrap();
    frames.app.run("graph.select", json!({"ids":[dot]})).unwrap();
    frames.app.run("view.2d", json!({"node":dot})).unwrap();
    frames.app.run("view.3d.assign", json!({"node":dot,"channel":"baseColor"})).unwrap();
    settle(&mut frames);
    assert_eq!(crate::view2d::active_target(&frames.app).unwrap().0, dot);
    assert!(badges(&mut frames, dot).is_empty());
}

#[test]
fn cleanup_drops_removed_fx_map_inspection_before_the_next_frame() {
    use materialcraft_engine::core::{PatternGraph, PatternNodeKind};

    let mut frames = Frames::new(new_session());
    let owner = add(&mut frames, "fx_map", [0.0; 2]);
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let unused = pattern.add(PatternNodeKind::Quadrant).unwrap();
    frames.app.run("graph.pattern.set", json!({"id":owner,"pattern":pattern})).unwrap();
    frames.app.run("graph.select", json!({"ids":[owner]})).unwrap();
    frames.app.pattern_editor = Some(crate::pattern::PatternEditor::new(frames.app.session.graph, owner));
    frames.app.run("graph.select", json!({"pattern":owner,"ids":[unused]})).unwrap();
    settle(&mut frames);
    assert_eq!(frames.app.pattern_editor.as_ref().unwrap().inspected_node, Some(unused));

    frames.app.run("graph.removeUnused", json!({"pattern":owner})).unwrap();

    let editor = frames.app.pattern_editor.as_ref().unwrap();

    assert!(editor.selection.is_empty());
    assert_eq!(editor.inspected_node, None);
    assert_eq!(frames.app.session.selection, [owner]);
}

#[test]
fn view_badges_in_fx_maps_and_functions_follow_only_the_inspected_card() {
    use materialcraft_engine::core::{FunctionGraph, PatternGraph, PatternNodeKind, Value};

    let mut frames = Frames::new(new_session());
    let owner = add(&mut frames, "fx_map", [0.0; 2]);
    let pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let quadrant = pattern.nodes[0].id;
    frames.app.run("graph.pattern.set", json!({"id":owner,"pattern":pattern})).unwrap();
    frames.app.run("graph.select", json!({"ids":[owner]})).unwrap();
    frames.app.run("view.2d", json!({"node":owner})).unwrap();
    assert!(crate::properties::toggle_pin(&mut frames.app));
    frames.app.pattern_editor = Some(crate::pattern::PatternEditor::new(frames.app.session.graph, owner));
    frames.app.run("graph.select", json!({"pattern":owner,"ids":[quadrant]})).unwrap();
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    let quadrant = NodeId(u64::from(quadrant));

    assert!(badges(&mut frames, quadrant).is_empty(), "the parent node is pinned");
    assert!(!crate::properties::toggle_pin(&mut frames.app));
    settle(&mut frames);
    assert_eq!(badges(&mut frames, quadrant).len(), 1);
    crate::view3d::inspect(&mut frames.app, crate::view3d::Subject::Camera);
    assert!(badges(&mut frames, quadrant).is_empty());

    frames.app.run("file.new", json!({"kind":"function"})).unwrap();
    let mut graph = FunctionGraph::default();
    let constant = graph.add("const_float1", &[], Some(Value::Float(0.25)));
    frames.app.run("graph.function.set", json!({"function": graph})).unwrap();
    frames.app.run("graph.select", json!({"ids":[constant]})).unwrap();
    frames.app.ui.frame_all = true;
    settle(&mut frames);
    let constant = NodeId(u64::from(constant));

    assert_eq!(badges(&mut frames, constant).len(), 1);
    frames.app.ui.dock.close(crate::docking::Panel::Properties);
    settle(&mut frames);
    assert!(badges(&mut frames, constant).is_empty());
}

#[test]
fn frame_stays_behind_the_view_badge_and_connectors_after_the_graph_surface_is_raised() {
    use egui::Shape;

    let mut frames = Frames::new(new_session());
    let source = add(&mut frames, "uniform", [0.0, 0.0]);
    let target = add(&mut frames, "blur", [240.0, 0.0]);
    frames.app.run("graph.connect", json!({"from":source,"to":target})).unwrap();
    frames.app.run("graph.frame.add", json!({"rect":[-64,-80,512,272], "color":[1,0,0,1]})).unwrap();
    frames.app.run("view.2d", json!({"node":source})).unwrap();
    frames.app.ui.frame_all = true;
    settle(&mut frames);

    // A recreated canvas can end up above previously registered siblings, including the passive badge layer
    let layers = frames.ctx.memory(|memory| memory.layer_ids().collect::<Vec<_>>());
    for layer in layers {
        if frames.ctx.layer_transform_to_global(layer).is_some() {
            frames.ctx.move_to_top(layer);
        }
    }
    settle(&mut frames);
    let shapes = frames.draw_frame(Vec::new(), Modifiers::NONE);
    let frame = frames.app.graph.frames[0].1;
    let card = frames.app.graph.rects[0].1;
    let backdrop = shapes
        .iter()
        .position(|part| matches!(&part.shape, Shape::Rect(r) if r.fill == egui::Color32::RED && r.rect.contains_rect(card)))
        .expect("opaque frame");
    let badge = shapes.iter().position(|part| {
        matches!(&part.shape, Shape::Circle(c) if !c.stroke.is_empty() && card.x_range().contains(c.center.x) && c.center.y < card.top() && frame.contains(c.center))
    }).expect("2D view badge above the card");
    assert!(badge > backdrop, "badge {badge} was painted before the opaque frame {backdrop}");
    for port in &frames.app.graph.ports {
        assert!(frame.contains(port.pos));
        let socket = shapes.iter().position(|part| matches!(&part.shape, Shape::Circle(c) if c.center.distance(port.pos) < 0.5)).unwrap();

        assert!(socket > backdrop);
    }
}

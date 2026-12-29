//! The graph toolbar's command items: its align and quick-node buttons, which a toolbar outside the canvas shows only
//! while their commands are app commands.

use craft_ui::runtime::commands::{CommandRef, resolve};
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, Queryable};
use materialcraft_ui_egui::{MaterialCraftApp, UiState, menus};
use serde_json::json;

fn harness(width: f32) -> Harness<'static, MaterialCraftApp> {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default());
    app.ui.windows.home = false;
    let mut harness = Harness::builder().with_size(vec2(width, 960.0)).with_pixels_per_point(1.0).build_eframe(move |cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    harness.run_steps(6);
    harness
}

/// Clicks the button named by `command`'s label inside the toolbar named `bar`.
fn click(harness: &mut Harness<'static, MaterialCraftApp>, bar: &str, command: CommandRef) {
    let label = resolve(&harness.ctx, command).label.clone();
    harness.get(By::new().role(Role::Toolbar).label(bar)).get(By::new().role(Role::Button).label(&label)).click();
    harness.run_steps(3);
}

#[test]
fn the_graph_toolbar_aligns_the_selection_and_adds_quick_nodes() {
    // Wide enough for the alignment tools to show whole
    let mut harness = harness(2400.0);
    let context = harness.ctx.clone();
    menus::invoke(harness.state_mut(), &context, "edit.selectAll");
    harness.run_steps(3);

    assert!(harness.state().session.selection.len() > 1, "the sample graph has nodes to align");

    click(&mut harness, "Quick nodes", CommandRef::with_params("graph.align", json!({"mode": "left"})));
    let graph = harness.state().session.graph().expect("graph");
    let lefts: Vec<f32> = harness.state().session.selection.iter().filter_map(|id| graph.node(*id).ok()).map(|node| node.pos[0]).collect();
    assert!(lefts.windows(2).all(|pair| pair[0] == pair[1]), "Align left lines the selection up: {lefts:?}");

    let before = harness.state().session.graph().expect("graph").nodes.len();
    click(&mut harness, "Quick nodes", CommandRef::with_params("ui.graph.quickAdd", json!({"def": "blur"})));
    assert!(harness.state().session.graph().expect("graph").nodes.len() > before, "the quick Blur button adds a node");
}

/// The Frame inspector used to request another layout on every other idle frame.
#[test]
fn frame_properties_settle_after_inserting_a_frame() {
    let mut harness = harness(1920.0);
    harness.get_by_role_and_label(Role::Button, "Frame").click();
    harness.run_steps(6);
    assert!(harness.get_by_role_and_label(Role::ColorWell, "Frame Color").rect().is_positive());
    for _ in 0..4 {
        harness.step();
        assert!(harness.output().platform_output.num_completed_passes <= 1, "the unchanged frame inspector should fit in one pass");
    }
}

/// Guards the nodes a narrow toolbar has no room for: they stay within reach, in the menu of its More nodes button.
#[test]
fn a_narrow_graph_toolbar_lists_the_hidden_nodes_in_its_more_menu() {
    let mut harness = harness(1280.0);
    let output = resolve(&harness.ctx, CommandRef::with_params("ui.graph.quickAdd", json!({"def": "output"}))).label.clone();
    let button = |harness: &Harness<'static, MaterialCraftApp>| {
        harness.get(By::new().role(Role::Toolbar).label("Quick nodes")).query(By::new().role(Role::Button).label(&output)).is_some()
    };

    assert!(!button(&harness), "the last node has no room");

    let before = harness.state().session.graph().expect("graph").nodes.len();
    harness.get(By::new().role(Role::Button).label("More nodes")).click();
    harness.run_steps(3);
    harness.get(By::new().role(Role::MenuItem).label(&output)).click();
    harness.run_steps(3);

    assert!(harness.state().session.graph().expect("graph").nodes.len() > before, "the menu adds the node");
}

/// Measuring the strip during resize must not lose the width of the folded groups.
#[test]
fn shrinking_the_toolbar_leaves_the_overflow_buttons_reachable() {
    let mut h = harness(2400.0);
    h.set_size(vec2(1280.0, 800.0));
    h.run_steps(6);
    let bar = h.get_by_role_and_label(Role::Toolbar, "Quick nodes");
    let mut previous = bar.rect().left();
    for label in ["More nodes", "Show the parent size", "More alignment tools"] {
        let bounds = bar.get_by_role_and_label(Role::Button, label).rect();
        assert!(bounds.is_positive() && bar.rect().contains_rect(bounds), "{label} stays inside the toolbar");
        assert!(bounds.left() >= previous, "{label} does not overlap another overflow button");
        previous = bounds.right();
    }
}

#[test]
fn toolbar_actions_use_the_same_pointer_as_stack() {
    let mut h = harness(1280.0);
    let mut hover = |role, label: &str| {
        let bar = h.get_by_role_and_label(Role::Toolbar, "Quick nodes");
        let at = bar.get_by_role_and_label(role, label).rect().center();
        h.hover_at(at);
        h.run_steps(3);
        h.output().platform_output.cursor_icon
    };
    let hand = hover(Role::CheckBox, "Stack");
    assert_ne!(hand, egui::CursorIcon::Default);
    for button in ["Uniform color", "More nodes", "More alignment tools"] {
        assert_eq!(hover(Role::Button, button), hand, "{button}");
    }
}

#[test]
fn stack_has_the_alignment_button_size_and_toggles_from_the_keyboard() {
    let mut harness = harness(1280.0);
    let before = harness.state().ui.prefs.align_stack;
    let bar = harness.get_by_role_and_label(Role::Toolbar, "Quick nodes");
    let stack = bar.get_by_role_and_label(Role::CheckBox, "Stack");
    let button = bar.get_by_role_and_label(Role::Button, "More alignment tools");
    assert_eq!(stack.rect().size(), button.rect().size());
    assert!((stack.rect().center().y - button.rect().center().y).abs() <= 1.0);
    let tools = button.rect();
    let caption = bar.get_by_role_and_label(Role::Label, "Stack").rect();
    assert!((caption.center().y - tools.center().y).abs() <= 1.0, "center the label with the toolbar tools");
    stack.focus();
    harness.run_steps(2);
    harness.key_press(egui::Key::Space);
    harness.run_steps(2);
    assert_ne!(harness.state().ui.prefs.align_stack, before);
    assert_eq!(harness.get_by_role_and_label(Role::Button, "More alignment tools").rect(), tools, "toggling Stack should not move the next tool");
    assert_eq!(harness.get_by_role_and_label(Role::Label, "Stack").rect(), caption, "toggling Stack should preserve the label's click target");

    harness.get_by_role_and_label(Role::Label, "Stack").click();
    harness.run_steps(2);
    assert_eq!(harness.state().ui.prefs.align_stack, before, "the label is also part of the target");
}

/// Guards Stack in the folded alignment panel: ticked, as it starts, aligning leaves the cards clear of each other;
/// unticked, they lie on top of each other. The panel stays open between the two.
#[test]
fn the_folded_alignment_panel_stacks_while_stack_is_ticked() {
    let mut harness = harness(1280.0);
    let mut ids = Vec::new();
    for at in [[2000, 0], [2200, 30]] {
        ids.push(harness.state_mut().run("graph.node.add", json!({"def": "uniform", "at": at})).unwrap()["id"].as_u64().unwrap());
    }
    harness.state_mut().run("graph.select", json!({"ids": ids})).unwrap();
    harness.run_steps(3);
    let apart = |harness: &Harness<'static, MaterialCraftApp>| {
        let graph = harness.state().session.graph().expect("graph");
        let tops: Vec<f32> = graph.nodes.iter().filter(|node| ids.contains(&node.id.0)).map(|node| node.pos[1]).collect();
        tops[1] - tops[0]
    };

    harness.get(By::new().role(Role::Button).label("More alignment tools")).click();
    harness.run_steps(3);
    harness.get(By::new().role(Role::Button).label("Align left")).click();
    harness.run_steps(3);

    assert!(apart(&harness) >= materialcraft_engine::NODE_CARD_SIDE);

    harness.state_mut().session.undo().unwrap();
    harness.get_all(By::new().role(Role::CheckBox).label("Stack")).last().expect("the panel's Stack").click();
    harness.run_steps(3);
    harness.get(By::new().role(Role::Button).label("Align left")).click();
    harness.run_steps(3);

    assert!(apart(&harness) < materialcraft_engine::NODE_CARD_SIDE);
}

#[test]
fn graph_toolbar_groups_float_and_redock_in_the_chosen_order() {
    let mut harness = harness(2800.0);
    let grip = |h: &Harness<'_, MaterialCraftApp>, name| h.get_by_role_and_label(Role::Button, name).rect().center();
    let nodes = "Move quick nodes";
    let parent = "Move Parent Size toolbar";
    let stack = "Move Stack and alignment toolbar";
    let start = grip(&harness, nodes);
    for group in [parent, stack, nodes] {
        let from = grip(&harness, group);
        let graph = harness.get_by_role_and_label(Role::Canvas, "Graph").rect();
        super::view3d::drag(&mut harness, egui::PointerButton::Primary, egui::Modifiers::NONE, from, graph.center());
        let floated = grip(&harness, group);
        assert!(graph.contains(floated), "{group} should float over the graph: {from:?} -> {floated:?}, graph {graph:?}");
        let target = start - vec2(2.0, 0.0);
        super::view3d::drag(&mut harness, egui::PointerButton::Primary, egui::Modifiers::NONE, floated, target);
        let first = grip(&harness, group);
        assert!(
            first.y < graph.top() && [parent, stack, nodes].into_iter().all(|other| first.x <= grip(&harness, other).x),
            "{group} should land at the beginning of the row"
        );
    }
}

#[test]
fn function_toolbar_groups_start_together_and_move_independently_of_material_graphs() {
    let mut harness = harness(2200.0);
    harness.state_mut().run("file.new", json!({"kind":"function"})).unwrap();
    harness.run_steps(6);
    let grip = |h: &Harness<'_, MaterialCraftApp>, name| h.get_by_role_and_label(Role::Button, name).rect().center();
    let nodes = "Move quick nodes";
    let stack = "Move Stack and alignment toolbar";
    let start = grip(&harness, nodes);
    let graph = harness.get_by_role_and_label(Role::Canvas, "Function Graph").rect();
    let row = harness.get_by_role_and_label(Role::Toolbar, "Quick nodes");
    let dot = row.get_by_role_and_label(Role::Button, "Dot").rect();
    let checkbox = row.get_by_role_and_label(Role::CheckBox, "Stack").rect();
    assert!(start.x < dot.left() && dot.right() <= grip(&harness, stack).x);
    assert!(dot.y_range().contains(checkbox.center().y) && checkbox.left() - dot.right() < dot.width(), "Stack should immediately follow Dot");
    assert!(row.query(By::new().role(Role::Button).label("Move Parent Size toolbar")).is_none());

    for (group, other) in [(nodes, stack), (stack, nodes)] {
        let from = grip(&harness, group);
        super::view3d::drag(&mut harness, egui::PointerButton::Primary, egui::Modifiers::NONE, from, graph.center());
        let floated = grip(&harness, group);
        assert!(graph.contains(floated) && grip(&harness, other).y < graph.top(), "only {group} should float");
        super::view3d::drag(&mut harness, egui::PointerButton::Primary, egui::Modifiers::NONE, floated, start - vec2(2.0, 0.0));
        let first = grip(&harness, group);
        assert!(first.y < graph.top() && first.x < grip(&harness, other).x, "{group} should dock first");
    }

    harness.state_mut().run("file.new", json!({"template":"empty"})).unwrap();
    harness.run_steps(6);
    let parent = grip(&harness, "Move Parent Size toolbar");
    assert!(grip(&harness, nodes).x < parent.x && parent.x < grip(&harness, stack).x, "material toolbar order must be independent");
}

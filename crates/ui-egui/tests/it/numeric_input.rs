//! Exact numeric edits must survive intervening frames and reach engine parameters
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::{
    Harness,
    kittest::{By, Queryable},
};
use materialcraft_engine::core::{NodeId, Value};
use materialcraft_ui_egui::MaterialCraftApp;
use serde_json::json;

fn harness(render: bool) -> (Harness<'static, MaterialCraftApp>, NodeId) {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), super::input_test_ui());
    app.run("file.new", json!({"template":"empty"})).unwrap();
    let id = NodeId(app.run("graph.node.add", json!({"def":"transformation"})).unwrap()["id"].as_u64().unwrap());
    app.session.reset_history();
    let builder = Harness::builder().with_size(vec2(1600.0, 960.0)).with_step_dt(1.0 / 60.0);
    let builder = if render { builder.wgpu() } else { builder };
    let mut h = builder.build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    h.run_steps(8);
    (h, id)
}

/// The `index`th field named X among the node's own parameters: Pixel size in Base parameters has an X field too.
fn focus_x(h: &mut Harness<'static, MaterialCraftApp>, index: usize) {
    let specific = || By::new().role(egui::accesskit::Role::Group).label("Specific parameters");
    let x = || By::new().role(egui::accesskit::Role::SpinButton).label("X");
    h.get(specific()).get_all(x()).nth(index).unwrap().scroll_to_me();
    h.run_steps(2);
    h.get(specific()).get_all(x()).nth(index).unwrap().click();
    h.step();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.step();
}

fn type_text(h: &mut Harness<'static, MaterialCraftApp>, text: &str) {
    h.event(Event::Text(text.into()));
    h.step();
    h.run_steps(4);
}

/// The decimal separator used by the headless app's system number format.
fn decimal_separator() -> char {
    craft_i18n::Format::new(&craft_i18n::Region::system(), craft_i18n::Digits::Locale).separators().0
}

fn pair(h: &Harness<'static, MaterialCraftApp>, id: NodeId, param: &str) -> [f32; 2] {
    match h.state().session.graph().unwrap().node(id).unwrap().params.get(param) {
        Some(Value::Float2(v)) => *v,
        None => match materialcraft_engine::nodes::find("transformation").unwrap().params.iter().find(|p| p.id == param).unwrap().default {
            Value::Float2(v) => v,
            _ => panic!("not a pair"),
        },
        other => panic!("unexpected value {other:?}"),
    }
}

#[test]
fn graph_name_typed_across_frames_commits_on_focus_loss() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), super::input_test_ui());
    app.run("file.new", json!({"template":"empty"})).unwrap();
    app.session.reset_history();
    let builder = Harness::builder().with_size(vec2(1600.0, 960.0)).with_step_dt(1.0 / 60.0);
    let mut h = builder.build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    h.run_steps(8);
    h.state_mut().run("graph.select", json!({"ids": []})).unwrap();
    h.run_steps(3);
    h.get(By::new().role(egui::Role::TextInput).label("Identifier")).click();
    h.step();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.step();
    type_text(&mut h, "My_graph");
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().session.graph().unwrap().name, "My_graph", "graph name typed across frames was reset before focus was lost");
}

#[test]
fn offset_x_commits_on_enter_and_focus_loss_with_undo() {
    let separator = decimal_separator();

    for commit_with_enter in [true, false] {
        let (mut harness, node_id) = harness(false);

        focus_x(&mut harness, 0);
        type_text(&mut harness, &format!("0{separator}4"));
        if commit_with_enter {
            harness.key_press(Key::Enter);
            harness.step();
        } else {
            harness
                .get_by_role_and_label(egui::Role::Group, "Specific parameters")
                .get_all(By::new().role(egui::Role::SpinButton).label("Y"))
                .next()
                .unwrap()
                .click();
            harness.step();
        }
        harness.run_steps(5);

        assert_eq!(pair(&harness, node_id, "offset"), [0.4, 0.0], "Offset X did not persist (Enter={commit_with_enter})");

        harness.state_mut().run("edit.undo", json!({})).unwrap();
        harness.run_steps(3);

        assert_eq!(pair(&harness, node_id, "offset"), [0.0, 0.0]);

        harness.state_mut().run("edit.redo", json!({})).unwrap();
        harness.run_steps(3);

        assert_eq!(pair(&harness, node_id, "offset"), [0.4, 0.0]);
    }
}

#[test]
fn clicking_the_canvas_and_switching_nodes_keep_the_right_values() {
    let separator = decimal_separator();
    let (mut harness, node_id) = harness(false);

    focus_x(&mut harness, 0);
    type_text(&mut harness, &format!("0{separator}4"));

    let canvas_position = harness.state().graph.view.left_top() + vec2(20.0, 20.0);
    harness.event(Event::PointerMoved(canvas_position));
    harness.step();
    for pressed in [true, false] {
        harness.event(Event::PointerButton { pos: canvas_position, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        harness.step();
    }
    harness.run_steps(4);

    assert!(harness.state().session.selection.is_empty());
    assert_eq!(pair(&harness, node_id, "offset"), [0.4, 0.0]);

    harness.state_mut().run("graph.select", json!({"ids": [node_id.0]})).unwrap();
    harness.run_steps(4);
    focus_x(&mut harness, 0);
    type_text(&mut harness, &format!("0{separator}5"));

    let other_node_id = NodeId(harness.state_mut().run("graph.node.add", json!({"def":"transformation","at":[300,0]})).unwrap()["id"].as_u64().unwrap());
    harness.run_steps(4);
    harness.key_press(Key::Enter);
    harness.step();

    assert_eq!(pair(&harness, node_id, "offset"), [0.5, 0.0]);
    assert_eq!(pair(&harness, other_node_id, "offset"), [0.0, 0.0], "an edit leaked into the newly selected node");
}

#[test]
fn offset_accepts_values_past_the_track_and_rejects_invalid_text() {
    let (mut h, id) = harness(false);
    focus_x(&mut h, 0);
    type_text(&mut h, "NaN");
    h.key_press(Key::Enter);
    h.step();
    h.run_steps(4);

    assert_eq!(pair(&h, id, "offset"), [0.0, 0.0]);
    focus_x(&mut h, 0);
    let separator = decimal_separator();
    type_text(&mut h, &format!("123{separator}45678"));
    h.key_press(Key::Enter);
    h.step();
    h.run_steps(4);

    assert_eq!(pair(&h, id, "offset"), [123.45678, 0.0]);
    focus_x(&mut h, 0);
    type_text(&mut h, "-");
    h.key_press(Key::Escape);
    h.step();
    h.run_steps(4);

    assert_eq!(pair(&h, id, "offset"), [123.45678, 0.0]);
}

#[test]
fn integer_input_and_slider_track_both_update_the_node() {
    use egui_kittest::kittest::NodeT as _;
    let (mut h, id) = harness(false);
    let input = By::new().role(egui::accesskit::Role::SpinButton).label("Random seed");
    h.get(input).click();
    h.step();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.step();
    type_text(&mut h, "42");
    h.key_press(Key::Enter);
    h.step();
    h.run_steps(4);
    assert_eq!(h.state().session.graph().unwrap().node(id).unwrap().base.seed, 42);
    // The seed track spans the nonnegative 15-bit range, while typed values can go beyond it.
    let track = h.get(By::new().role(egui::accesskit::Role::Slider).label("Random seed"));
    let low = track.accesskit_node().min_numeric_value().unwrap();
    let high = track.accesskit_node().max_numeric_value().unwrap();
    assert_eq!((low, high), (0.0, f64::from(i16::MAX)));
    let pos = track.rect().center();
    h.event(Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(4);
    assert_eq!(h.state().session.graph().unwrap().node(id).unwrap().base.seed, low.midpoint(high).round() as i32);
}

#[test]
fn wheel_over_2d_zooms_after_enter_in_properties() {
    let (mut harness, id) = harness(false);
    let zoom = harness.state().ui.image_camera.zoom;

    wheel_over_preview(&mut harness, id, "2D view");

    assert!(harness.state().ui.image_camera.zoom > zoom);
}

#[test]
fn wheel_over_3d_zooms_after_enter_in_properties() {
    let (mut harness, id) = harness(false);
    let distance = harness.state().session.view3d.distance;

    wheel_over_preview(&mut harness, id, "3D view");

    assert!(harness.state().session.view3d.distance < distance);
}

#[test]
fn wheel_over_the_focused_number_still_edits_it() {
    let (mut harness, id) = harness(false);
    let before = seed(harness.state(), id);

    enter_seed(&mut harness);
    wheel_up(&mut harness);

    assert!(seed(harness.state(), id) > before);
}

fn seed(app: &MaterialCraftApp, id: NodeId) -> i32 {
    app.session.graph().unwrap().node(id).unwrap().base.seed
}

fn enter_seed(harness: &mut Harness<'static, MaterialCraftApp>) {
    for _ in 0..2 {
        harness.get_by_role_and_label(egui::Role::SpinButton, "Random seed").click();
        harness.step();
    }

    harness.key_press(Key::Enter);
    harness.run_steps(2);
}

fn wheel_up(harness: &mut Harness<'static, MaterialCraftApp>) {
    assert!(harness.get_by_role_and_label(egui::Role::SpinButton, "Random seed").is_focused());

    harness.event(Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, 3.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    harness.run_steps(3);
}

fn wheel_over_preview(harness: &mut Harness<'static, MaterialCraftApp>, id: NodeId, view: &str) {
    enter_seed(harness);
    let before = seed(harness.state(), id);
    let revision = harness.state().session.revision();

    harness.get_by_role_and_label(egui::Role::Canvas, view).hover();
    harness.run_steps(2);
    wheel_up(harness);

    assert_eq!(seed(harness.state(), id), before);
    assert_eq!(harness.state().session.revision(), revision);
}

#[test]
fn a_negative_decimal_can_be_typed_across_frames() {
    let separator = decimal_separator().to_string();
    let (mut harness, node_id) = harness(false);

    focus_x(&mut harness, 0);
    for part in ["-", separator.as_str(), "5"] {
        type_text(&mut harness, part);
    }
    harness.key_press(Key::Enter);
    harness.step();
    harness.run_steps(4);

    assert_eq!(pair(&harness, node_id, "offset"), [-0.5, 0.0]);
}

#[test]
#[ignore = "requires an offscreen GPU"]
fn exact_offset_screenshot() {
    let separator = decimal_separator();
    let (mut harness, node_id) = harness(true);

    focus_x(&mut harness, 0);
    type_text(&mut harness, &format!("0{separator}4"));
    harness.key_press(Key::Enter);
    harness.step();
    harness.run_steps(8);

    assert_eq!(pair(&harness, node_id, "offset"), [0.4, 0.0]);

    let dir = std::path::PathBuf::from(std::env::var_os("MC_SNAPSHOT_DIR").expect("set MC_SNAPSHOT_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    harness.render().unwrap().save(dir.join("offset-x-4.png")).unwrap();
}

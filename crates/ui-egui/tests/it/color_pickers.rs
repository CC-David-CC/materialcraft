//! A drag in a colour picker edits the colour live and the release sets it.
use egui::{Event, Modifiers, PointerButton, Pos2, accesskit::Role, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use materialcraft_engine::core::{NodeId, Value};
use materialcraft_ui_egui::{MaterialCraftApp, UiState};
use serde_json::json;

fn uniform(color: [f32; 4]) -> (MaterialCraftApp, NodeId) {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let id = NodeId(app.run("graph.node.add", json!({"def": "uniform"})).unwrap()["id"].as_u64().unwrap());
    app.run("graph.node.param", json!({"id": id.0, "param": "color", "value": color})).unwrap();
    app.session.reset_history();
    (app, id)
}

fn harness(color: [f32; 4]) -> (Harness<'static, MaterialCraftApp>, NodeId) {
    let (app, id) = uniform(color);
    let mut h = Harness::builder()
        .with_size(vec2(1600.0, 1000.0))
        .with_step_dt(1.0 / 60.0)
        .with_context_setup(|ctx: &egui::Context| {
            MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
        })
        .build_ui_state(
            |ui, app: &mut MaterialCraftApp| {
                app.step(&ui.ctx().clone());
                app.draw(ui);
            },
            app,
        );
    h.run_steps(8);
    (h, id)
}

fn color(h: &Harness<'static, MaterialCraftApp>, id: NodeId) -> [f32; 4] {
    match h.state().session.graph().unwrap().node(id).unwrap().params.get("color") {
        Some(Value::Color(color)) => *color,
        other => panic!("the node's colour: {other:?}"),
    }
}

/// Opens the Color parameter's well: the node shows a caption named Color over it.
fn open_well(h: &mut Harness<'static, MaterialCraftApp>) {
    h.get_by_role_and_label(Role::ColorWell, "Color").scroll_to_me();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ColorWell, "Color").click();
    h.run_steps(6);
}

fn press(h: &mut Harness<'static, MaterialCraftApp>, at: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.step();
}

fn arrow(h: &Harness<'_, MaterialCraftApp>, rect: egui::Rect) -> (Pos2, egui::Color32) {
    fn find(shape: &egui::epaint::ClippedShape, rect: egui::Rect) -> Option<(Pos2, egui::Color32)> {
        let transform = shape.transform_after_tessellation;
        let rect = transform.inverse() * rect;
        match &shape.shape {
            egui::Shape::PaintChunk(shapes) => shapes.iter().rev().find_map(|part| find(part, rect)),
            egui::Shape::Mesh(mesh) if matches!(mesh.vertices.len(), 3 | 6) && rect.contains(mesh.calc_bounds().center()) => {
                Some((mesh.calc_bounds().center(), mesh.vertices[0].color))
            }
            egui::Shape::Path(path) if path.points.len() == 3 && rect.contains(path.points[0]) && path.fill.a() == u8::MAX => {
                Some((egui::Rect::from_points(&path.points).center(), path.fill))
            }
            _ => None,
        }
        .map(|(at, ink)| (transform * at, ink))
    }
    h.output().shapes.iter().rev().find_map(|part| find(part, rect)).unwrap_or_else(|| panic!("missing arrow in {rect:?}"))
}

#[test]
fn color_arrows_light_on_hover_and_stay_pressed_when_dragged_off_the_bar() {
    // The app's input hook supplies the active theme and tracks how long the pointer is held.
    let mut h = Harness::builder().with_size(vec2(1600.0, 1000.0)).with_step_dt(0.1).build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
        uniform([0.12, 0.35, 0.65, 1.0]).0
    });
    h.run_steps(5);
    for name in ["Saturation", "Grayscale", "Grayscale ramp", "Hue strip"] {
        if name == "Grayscale" {
            choose_mode(&mut h, "Grayscale");
        } else if name == "Hue strip" {
            choose_mode(&mut h, "Color");
            open_well(&mut h);
        }
        let bar = if name == "Grayscale ramp" { h.get_all_by_label(name).last().unwrap() } else { h.get_by_role_and_label(Role::Slider, name) };
        let rect = bar.rect();
        let outside = rect.right_bottom() + vec2(10.0, 10.0);
        h.hover_at(outside);
        h.run_steps(4);
        let (at, rest) = arrow(&h, rect);
        h.hover_at(at);
        h.run_steps(5);
        let (_, hovered) = arrow(&h, rect);
        assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::PointingHand, "{name}");
        assert_ne!(rest, hovered, "{name} hover");
        press(&mut h, at, true);
        h.run_steps(6);
        let (_, active) = arrow(&h, rect);
        assert_ne!(active, hovered, "{name} press");
        assert_ne!(active, rest, "{name} press");
        h.hover_at(outside);
        h.run_steps(4);
        assert_eq!(arrow(&h, rect).1, active, "{name} drag");
        press(&mut h, outside, false);
        h.run_steps(5);
        assert_eq!(arrow(&h, rect).1, rest, "{name} release");
    }
}

#[test]
fn frame_spectrum_clicks_keep_the_preview_color_on_release() {
    let (mut h, _) = harness([0.5; 4]);
    h.state_mut().run("graph.frame.add", json!({"rect": [0, 0, 240, 160]})).unwrap();
    h.run_steps(6);
    h.state_mut().session.reset_history();
    let color = |h: &Harness<'_, MaterialCraftApp>| h.state().session.graph().unwrap().frames.last().unwrap().color;
    let ramp = h.get_all_by_label("Color spectrum").last().unwrap().rect();
    for fraction in [vec2(0.45, 0.44), vec2(0.22, 0.67), vec2(0.81, 0.26)] {
        let before = color(&h);
        let point = ramp.min + ramp.size() * fraction;
        h.hover_at(point);
        h.step();
        press(&mut h, point, true);
        let picked = color(&h);
        assert_ne!(picked, before);
        assert_eq!(picked[3], before[3]);
        // Let the control read the pick back from linear storage while still pressed.
        h.run_steps(2);
        press(&mut h, point, false);
        h.run_steps(3);
        assert_eq!(color(&h), picked);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.run_steps(3);
        assert_eq!(color(&h), before);
        assert!(!h.state().session.can_undo());
    }
}

/// Opens the Color well of the Uniform color node's Properties and drags in its area: the colour follows the pointer
/// while the button is held and keeps where it was released, from black, a grey and a colour. A loss of hue or
/// precision on the return trip used to make the area cancel the drag.
#[test]
fn a_drag_in_the_parameter_colour_picker_edits_live_and_sets_the_colour() {
    for start in [[0.0, 0.0, 0.0, 1.0], [0.5, 0.5, 0.5, 1.0], [0.2, 0.4, 0.6, 1.0]] {
        let (mut h, id) = harness(start);
        open_well(&mut h);
        let area = h.get_by_label("Saturation and brightness").rect();
        let from = area.center();
        let path = [vec2(-0.3, -0.3), vec2(0.0, -0.4), vec2(0.35, 0.2)].map(|share| from + vec2(area.width(), area.height()) * share);
        h.event(Event::PointerMoved(from));
        h.step();
        press(&mut h, from, true);
        let mut seen = vec![color(&h, id)];
        for to in path {
            h.event(Event::PointerMoved(to));
            h.step();
            h.step();
            seen.push(color(&h, id));
        }
        assert!(seen.windows(2).all(|pair| pair[0] != pair[1]), "start {start:?}: each move edits the colour live: {seen:?}");
        let live = color(&h, id);
        press(&mut h, path[2], false);
        h.run_steps(4);
        assert_eq!(color(&h, id), live, "start {start:?}: the release keeps the colour the drag showed");
        assert_ne!(live, start, "start {start:?}: the drag set a new colour");
    }
}

fn choose_mode(h: &mut Harness<'static, MaterialCraftApp>, choice: &str) {
    h.get_by_role_and_label(Role::RadioButton, choice).scroll_to_me();
    h.run_steps(3);
    h.get_by_role_and_label(Role::RadioButton, choice).click();
    h.run_steps(4);
}

fn type_channel(h: &mut Harness<'static, MaterialCraftApp>, label: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).scroll_to_me();
    h.run_steps(3);
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(Event::Text(text.to_owned()));
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
}

#[test]
fn alpha_edits_preserve_stored_hdr_rgb_and_survive_sbs_and_undo() {
    let start = [-0.14, 0.2137, 2.25, 0.0];
    let (mut h, id) = harness(start);
    type_channel(&mut h, "Alpha", "0.25");
    let rgba = color(&h, id);

    assert_eq!(&rgba[..3], &start[..3]);
    assert_eq!(rgba[3], 0.25);
    let bytes = materialcraft_engine::formats::sbs::write_sbs(&h.state().session.pkg).unwrap();
    let pkg = materialcraft_engine::formats::sbs::read_sbs(&bytes, "edited.sbs", &|_| None).unwrap().pkg;
    let saved = pkg.graphs[0].nodes.iter().find(|n| n.def == "uniform").unwrap();

    assert_eq!(saved.params["color"], Value::Color(rgba));
    h.state_mut().run("edit.undo", json!({})).unwrap();

    assert_eq!(color(&h, id), start);
    assert!(!h.state().session.can_undo());
}

#[test]
fn grayscale_mode_preserves_rgba_until_its_luminance_is_edited() {
    let start = [0.125, 0.5, 0.875, 0.25];
    let (mut h, id) = harness(start);

    assert_eq!(h.get_by_role_and_label(Role::Slider, "Value").accesskit_node().numeric_value(), Some(f64::from(start[2])));
    choose_mode(&mut h, "Grayscale");

    assert_eq!(color(&h, id), start);
    for name in ["sRGB", "Float"] {
        let caption = h.get_by_role_and_label(Role::Label, name).rect();
        let checkbox = h.get_by_role_and_label(Role::CheckBox, name).rect();

        assert!(caption.width() > 0.0 && caption.height() <= checkbox.height(), "{name} caption must fit on one line");
    }
    let luminance = |h: &Harness<'static, MaterialCraftApp>| h.get_by_role_and_label(Role::Slider, "Grayscale").accesskit_node().numeric_value();

    assert_eq!(luminance(&h), Some(0.5));
    h.get_by_role_and_label(Role::CheckBox, "sRGB").click();
    h.run_steps(3);

    assert_eq!(luminance(&h), Some(0.5));
    assert!(h.query_by_role_and_label(Role::Slider, "Alpha").is_none());
    choose_mode(&mut h, "Color");

    assert_eq!(color(&h, id), start);
    choose_mode(&mut h, "Grayscale");
    type_channel(&mut h, "Grayscale", "0.25");
    let [r, g, b, a] = color(&h, id);

    assert_eq!(r, 0.25);
    assert_eq!([g, b, a], [r, r, 1.0]);
    let bytes = materialcraft_engine::formats::sbs::write_sbs(&h.state().session.pkg).unwrap();
    let pkg = materialcraft_engine::formats::sbs::read_sbs(&bytes, "gray.sbs", &|_| None).unwrap().pkg;
    let saved = pkg.graphs[0].nodes.iter().find(|n| n.def == "uniform").unwrap();

    assert_eq!(saved.params["color"], Value::Color([r, r, r, 1.0]));
    assert_eq!(saved.params["color_mode"], Value::Bool(false));
    h.state_mut().run("edit.undo", json!({})).unwrap();

    assert_eq!(color(&h, id), start);
}

#[test]
fn floating_image_inputs_accept_hdr_levels_and_hold_brightness_during_hue_edits() {
    let (mut h, _) = harness([0.0; 4]);
    let color = h.state_mut().run("graph.node.add", json!({"def":"input_color","params":{"default":[2.0,0.0,0.0,0.75]}})).unwrap()["id"].clone();
    h.state_mut().run("graph.node.base", json!({"id":color,"format":"f32"})).unwrap();
    h.run_steps(6);
    let stored = |h: &Harness<'static, MaterialCraftApp>| {
        let session = &h.state().session;
        session.graph().unwrap().node(session.selection[0]).unwrap().params["default"].as_vec4().unwrap()
    };

    type_channel(&mut h, "Value", "3.5");
    assert_eq!(stored(&h), [3.5, 0.0, 0.0, 0.75]);
    type_channel(&mut h, "Hue", "0.33333334");
    let [r, g, b, a] = stored(&h);
    assert!(g > r && g > b);
    assert_eq!(g, 3.5);
    assert_eq!(a, 0.75);

    let gray = h.state_mut().run("graph.node.add", json!({"def":"input_grayscale"})).unwrap()["id"].clone();
    h.state_mut().run("graph.node.base", json!({"id":gray,"format":"f16"})).unwrap();
    h.run_steps(6);
    type_channel(&mut h, "Grayscale", "1.75");
    assert_eq!(stored(&h), [1.75, 1.75, 1.75, 1.0]);
}

#[test]
fn graph_image_input_pickers_edit_the_selected_default() {
    let (mut h, _) = harness([0.0; 4]);
    let rgb = NodeId(h.state_mut().run("graph.node.add", json!({"def":"input_color"})).unwrap()["id"].as_u64().unwrap());
    let original = [0.2, 0.4, 0.85, 0.0];
    h.state_mut().run("graph.node.param", json!({"id":rgb,"param":"default","value":original})).unwrap();
    h.run_steps(6);
    type_channel(&mut h, "Alpha", "0.375");
    let stored = |h: &Harness<'static, MaterialCraftApp>, node| h.state().session.graph().unwrap().node(node).unwrap().params["default"].as_vec4().unwrap();

    assert_eq!(stored(&h, rgb), [original[0], original[1], original[2], 0.375]);
    let gray = NodeId(h.state_mut().run("graph.node.add", json!({"def":"input_grayscale"})).unwrap()["id"].as_u64().unwrap());
    h.run_steps(6);

    assert!(h.query_by_role_and_label(Role::Slider, "Alpha").is_none());
    assert!(h.query_by_role_and_label(Role::ComboBox, "Path").is_some());
    type_channel(&mut h, "Grayscale", "0.375");

    assert_eq!(stored(&h, gray), [0.375, 0.375, 0.375, 1.0]);
    assert_eq!(stored(&h, rgb), [original[0], original[1], original[2], 0.375]);
}

#[test]
fn the_graph_editor_hex_field_sets_the_color_seen_in_the_default_preview() {
    let (mut h, id) = harness([0.0; 4]);
    open_well(&mut h);
    let editor = h.get_by_role_and_label(Role::Dialog, "Color Editor");
    let plane = editor.get_by_label("Saturation and brightness").rect();
    let hue = editor.get_by_label("Hue strip").rect();
    let preview = editor.get_by_label("Color preview").rect();
    assert!(plane.is_positive() && hue.is_positive() && preview.is_positive());
    assert!(!plane.intersects(hue) && !plane.intersects(preview));
    editor.get_by_label("Hex color").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(Event::Text("#8040c0".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let image = h.state_mut().session.cook().image(id, 0).unwrap();
    assert_eq!(&materialcraft_engine::graph_pixels::rgba8(image, true)[..4], &[0x80, 0x40, 0xc0, 0xff]);
}

#[test]
fn grayscale_dialog_displays_alpha_without_changing_the_stored_color() {
    let original = [0.125, 0.5, 0.875, 0.375];
    let (mut h, id) = harness(original);
    choose_mode(&mut h, "Grayscale");
    open_well(&mut h);

    assert!(h.query_by_role_and_label(Role::Dialog, "Color Editor").is_some());
    type_channel(&mut h, "Alpha", "0.25");

    assert_eq!(color(&h, id), original);
}

#[test]
fn instance_color_editor_keeps_float4_alpha_separate_from_rgb_vectors() {
    use materialcraft_engine::core::Graph;
    let (mut h, _) = harness([0.0; 4]);
    let mut source = Graph::new("Paint");
    let fill = source.add_node("uniform", [0.0; 2]);
    let output = source.add_node("output", [200.0, 0.0]);
    source.connect(fill, "output", output, "input").unwrap();
    let start = [0.125, 0.25, 0.75, 0.0];
    for (id, default) in [("Tint", Value::Float4(start)), ("RGB", Value::Float3([0.2, 0.3, 0.4]))] {
        source.exposed.push(serde_json::from_value(json!({"id":id,"label":id,"default":default,"editor":"color","min":0,"max":1,"options":[]})).unwrap());
    }
    let app = h.state_mut();
    app.session.pkg.graphs.push(source);
    let node = NodeId(app.run("graph.instance.add", json!({"document":app.session.document_id,"graph":"Paint"})).unwrap()["id"].as_u64().unwrap());
    h.run_steps(6);

    assert_eq!(h.query_all_by_role_and_label(Role::Slider, "Alpha").count(), 1);
    type_channel(&mut h, "Alpha", "0.325");
    let node = h.state().session.graph().unwrap().node(node).unwrap();

    assert_eq!(node.params.get("Tint"), Some(&Value::Float4([start[0], start[1], start[2], 0.325])));
    assert!(!node.params.contains_key("RGB"));
}

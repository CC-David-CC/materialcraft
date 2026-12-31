//! Pointer drags on a Properties slider land on exact round values at every pixel scale.
use egui::{Event, Modifiers, PointerButton, Rect, pos2, vec2};
use egui_kittest::{
    Harness,
    kittest::{By, Queryable},
};
use materialcraft_engine::core::{NodeId, Value};
use materialcraft_ui_egui::MaterialCraftApp;
use serde_json::json;

/// The step the Properties slider gives an angle, in degrees (one decimal).
const ANGLE_STEP: f32 = 0.1;
/// The step the Properties slider gives a parameter on a short range (three decimals).
const FINE_STEP: f32 = 0.001;
/// How far off the exact value the drag aims, as a share of the step: positive, so the unsnapped value differs from
/// the round one, and small enough that, with the calibration's error, it stays inside the step the drag snaps to.
const AIM_OFFSET_STEPS: f32 = 0.1;
/// Frames the UI runs after the Enter that commits a typed value, before the slider is checked. The flake that
/// motivated it ran `Harness::run`, which allows 4 frames and reported that the UI would settle after 7, so 8 is the
/// smallest bound that holds that behaviour. A UI still repainting past it fails the postconditions below.
const TYPED_COMMIT_STEPS: usize = 8;

fn harness(ppp: f32, definition: &str) -> (Harness<'static, MaterialCraftApp>, NodeId) {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), super::input_test_ui());
    let id = NodeId(app.run("graph.node.add", json!({"def":definition})).unwrap()["id"].as_u64().unwrap());
    app.session.reset_history();
    let mut h = Harness::builder()
        .with_size(vec2(1600.0, 960.0))
        .with_pixels_per_point(ppp)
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

/// The `index`th slider named `label` among the node's own parameters: Pixel size in Base parameters has X and Y too.
fn slider(h: &Harness<'static, MaterialCraftApp>, label: &str, index: usize) -> Rect {
    let specific = h.get(By::new().role(egui::accesskit::Role::Group).label("Specific parameters"));
    specific.get_all(By::new().role(egui::accesskit::Role::Slider).label(label)).nth(index).unwrap().rect()
}

/// Scrolls the Properties panel until the slider shows: the node's own parameters start below the Base parameters.
fn reveal(h: &mut Harness<'static, MaterialCraftApp>, label: &str) {
    let specific = h.get(By::new().role(egui::accesskit::Role::Group).label("Specific parameters"));
    specific.get_all(By::new().role(egui::accesskit::Role::Slider).label(label)).next().unwrap().scroll_to_me();
    h.run_steps(4);
}

/// Presses on the slider's track at `from` (a share of its width), drags to `x` and releases there.
fn drag(h: &mut Harness<'static, MaterialCraftApp>, label: &str, index: usize, from: f32, x: f32) {
    let rect = slider(h, label, index);
    let start = pos2(rect.left() + rect.width() * from, rect.center().y);
    let target = pos2(x, rect.center().y);
    h.event(Event::PointerMoved(start));
    h.step();
    h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.step();
    h.event(Event::PointerMoved(start + vec2(10.0, 0.0)));
    h.step();
    h.event(Event::PointerMoved(target));
    h.step();
    h.event(Event::PointerButton { pos: target, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.step();
    // Advance past the double-click interval in a single frame.
    h.input_mut().time = Some(h.ctx.input(|input| input.time) + 0.5);
    h.step();
    h.input_mut().time = None;
}

/// Drags the first slider named `label`, over `-half_span..=half_span`, to `value` by the slider's own geometry: the
/// track is linear and centred on the slider (the thumb insets both ends alike), and its scale is read from a first
/// drag released a quarter width right of the centre, which lands on `probe()`. The aim is `AIM_OFFSET_STEPS` of
/// `step` off the value, or past the end for an end of the range. Returns the probe's value.
fn drag_to(
    h: &mut Harness<'static, MaterialCraftApp>,
    label: &str,
    value: f32,
    half_span: f32,
    step: f32,
    probe: impl Fn(&Harness<'static, MaterialCraftApp>) -> f32,
) -> f32 {
    reveal(h, label);

    // A probe drag accounts for the half-thumb inset at both ends
    let rect = slider(h, label, 0);
    drag(h, label, 0, 0.2, rect.center().x + rect.width() / 4.0);
    let probed = probe(h);
    drag(h, label, 0, 0.2, rect.center().x);
    let center = probe(h);
    let points_per_unit = rect.width() / 4.0 / (probed - center);

    // Dragging past an endpoint clamps the displayed value
    let past_end = if value.abs() >= half_span { 4.0 * value.signum() } else { 0.0 };
    let x = rect.center().x + (value - center + AIM_OFFSET_STEPS * step) * points_per_unit + past_end;
    drag(h, label, 0, 0.1, x);
    center
}

/// The angle in degrees.
fn angle(h: &Harness<'static, MaterialCraftApp>, id: NodeId) -> f32 {
    match h.state().session.graph().unwrap().node(id).unwrap().params.get("angle") {
        Some(Value::Float(v)) => *v * 360.0,
        None => 0.0,
        other => panic!("unexpected angle {other:?}"),
    }
}

fn offset(h: &Harness<'static, MaterialCraftApp>, id: NodeId) -> [f32; 2] {
    match h.state().session.graph().unwrap().node(id).unwrap().params.get("offset") {
        Some(Value::Float2(v)) => *v,
        None => [0.0, 0.0],
        other => panic!("unexpected offset {other:?}"),
    }
}

#[test]
fn dragging_can_reach_exact_round_angles_at_multiple_pixel_scales() {
    for ppp in [1.0, 2.0] {
        let (mut h, id) = harness(ppp, "directional_blur");
        for degrees in [90.0, -90.0, 0.0, 360.0, -360.0] {
            if degrees < 0.0 {
                // Typing a negative turn extends the track below its initial zero
                h.state_mut().run("graph.node.param", json!({"id": id.0, "param": "angle", "value": -1.0})).unwrap();
                h.run_steps(3);
            }
            let probed = drag_to(&mut h, "Angle", degrees, if degrees < 0.0 { 1080.0 } else { 360.0 }, ANGLE_STEP, |h| angle(h, id));
            let params = &h.state().session.graph().unwrap().node(id).unwrap().params;

            assert_eq!(params.get("angle"), Some(&Value::Float(degrees / 360.0)), "angle={degrees}, pixels_per_point={ppp}");
            if degrees == 90.0 {
                // One undo restores the probe value and redo restores the rounded value
                h.state_mut().run("edit.undo", json!({})).unwrap();

                assert_eq!(angle(&h, id), probed);
                h.state_mut().run("edit.redo", json!({})).unwrap();

                assert_eq!(angle(&h, id), 90.0);
            }
        }
    }
}

#[test]
fn fractional_parameter_values_remain_reachable() {
    let (mut h, id) = harness(1.0, "transformation");
    drag_to(&mut h, "Y", 0.25, 0.5, FINE_STEP, |h| offset(h, id)[1]);
    drag_to(&mut h, "X", -0.5, 0.5, FINE_STEP, |h| offset(h, id)[0]);

    assert_eq!(offset(&h, id), [-0.5, 0.25]);
}

#[test]
fn region_sliders_edit_individual_edges_in_document_order() {
    for (def, groups) in [("blend", &["crop"][..]), ("fx_map", &["render_region", "tiling_region"][..])] {
        let (mut h, id) = harness(1.0, def);
        for (index, group) in groups.iter().enumerate() {
            let edges = || By::new().role(egui::accesskit::Role::Slider).label("Bottom");
            h.get_all(edges()).nth(index).unwrap().scroll_to_me();
            h.run_steps(3);
            let tracks = ["Left", "Right", "Top", "Bottom"].map(|label| slider(&h, label, index));

            assert!(tracks.iter().all(|rect| rect.is_positive()), "{def} {group}: all four tracks are visible");
            assert!(tracks.windows(2).all(|pair| (pair[0].left() - pair[1].left()).abs() < 1.0), "{def} {group}: edge tracks share a label column: {tracks:?}");
            assert!(tracks.windows(2).all(|pair| pair[0].bottom() <= pair[1].top()));
            let rect = slider(&h, "Bottom", index);
            drag(&mut h, "Bottom", index, 0.8, rect.center().x);
            let def = materialcraft_engine::nodes::find(def).unwrap();
            let initial = def.param(group).unwrap().default.as_vec4().unwrap();
            let region = |h: &Harness<'_, MaterialCraftApp>| {
                let node = h.state().session.graph().unwrap().node(id).unwrap();
                node.params.get(*group).and_then(Value::as_vec4).unwrap_or(initial)
            };
            assert_eq!(region(&h)[..3], initial[..3]);
            assert!(region(&h)[3] > 0.0 && region(&h)[3] < 1.0);
            h.state_mut().run("edit.undo", json!({})).unwrap();

            assert_eq!(region(&h), initial);
            assert!(!h.state().session.can_undo());
        }
    }
}

#[test]
fn the_dial_reports_and_sets_absolute_document_degrees() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT as _;

    let (mut h, id) = harness(1.0, "directional_blur");
    let current = |h: &mut Harness<'static, MaterialCraftApp>| {
        reveal(h, "Angle");
        h.get(By::new().role(Role::Slider).label("Angle direction")).accesskit_node().numeric_value()
    };
    let before = current(&mut h);

    assert_eq!(before, Some(f64::from(angle(&h, id))));

    h.get(By::new().role(Role::Slider).label("Angle direction")).set_value_accesskit(450.0);
    h.run_steps(3);

    assert_eq!(angle(&h, id), 450.0);
    assert_eq!(current(&mut h), Some(450.0));
    h.state_mut().run("edit.undo", json!({})).unwrap();

    assert_eq!(Some(f64::from(angle(&h, id))), before);
}

/// The first postcondition a typed value's slider misses, or `None` when all of them hold. The expected track is centred
/// on the typed value: its range runs from `expected_min` to twice `expected` less `expected_min`.
fn recentring_mismatch(
    stored: Option<f32>,
    slider_value: Option<f64>,
    slider_range: (Option<f64>, Option<f64>),
    expected: f32,
    expected_min: f32,
) -> Option<String> {
    let expected_max = f64::from(expected) * 2.0 - f64::from(expected_min);
    if stored != Some(expected) {
        return Some(format!("stored value is {stored:?}, expected {expected}"));
    }
    if slider_value != Some(f64::from(expected)) {
        return Some(format!("slider value is {slider_value:?}, expected {expected}"));
    }
    if slider_range != (Some(f64::from(expected_min)), Some(expected_max)) {
        return Some(format!("slider range is {slider_range:?}, expected {expected_min}..={expected_max}"));
    }
    None
}

#[test]
fn typing_past_a_material_slider_track_recenters_it_on_the_precise_stored_value() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT as _;
    let intensity = materialcraft_engine::nodes::find("directional_warp").unwrap().param("intensity").unwrap();
    let typed = intensity.max + 20.12567;
    let (mut harness, id) = harness(1.0, "directional_warp");
    reveal(&mut harness, "Intensity");
    let field = harness.get_by_role_and_label(Role::SpinButton, "Intensity");
    field.click();
    harness.step();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.step();
    harness.event(egui::Event::Text(typed.to_string()));
    harness.step();
    harness.key_press(egui::Key::Enter);

    // The bound is fixed, so an open-ended settle cannot hide a UI that keeps repainting.
    harness.run_steps(TYPED_COMMIT_STEPS);
    let node = harness.state().session.graph().unwrap().node(id).unwrap();
    let stored = node.params.get("intensity").and_then(materialcraft_engine::core::Value::as_f32);
    let track = harness.get_by_role_and_label(Role::Slider, "Intensity");
    let accessibility = track.accesskit_node();
    let mismatch = recentring_mismatch(
        stored,
        accessibility.numeric_value(),
        (accessibility.min_numeric_value(), accessibility.max_numeric_value()),
        typed,
        intensity.min,
    );

    assert_eq!(mismatch, None, "typed {typed} did not commit and recentre the track within {TYPED_COMMIT_STEPS} frames");
}

#[test]
fn recentring_check_rejects_a_lost_commit_and_wrong_bounds() {
    let intensity = materialcraft_engine::nodes::find("directional_warp").unwrap().param("intensity").unwrap();
    let typed = intensity.max + 20.12567;
    let range = (Some(f64::from(intensity.min)), Some(f64::from(typed) * 2.0 - f64::from(intensity.min)));

    assert_eq!(recentring_mismatch(Some(typed), Some(f64::from(typed)), range, typed, intensity.min), None);
    // A lost commit leaves the previous value stored.
    assert!(recentring_mismatch(Some(intensity.max), Some(f64::from(typed)), range, typed, intensity.min).is_some());
    // A track whose far end is one unit too wide.
    let wide = (range.0, range.1.map(|max| max + 1.0));
    assert!(recentring_mismatch(Some(typed), Some(f64::from(typed)), wide, typed, intensity.min).is_some());
    // An expected value one unit off the typed one.
    assert!(recentring_mismatch(Some(typed), Some(f64::from(typed)), range, typed + 1.0, intensity.min).is_some());
}

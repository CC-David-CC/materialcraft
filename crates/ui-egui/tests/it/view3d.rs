//! The 3D view's saved default, Properties hand-off, keys and pointer input change the view.
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use materialcraft_engine::View3d;
use materialcraft_ui_egui::view3d::Tool;
use materialcraft_ui_egui::{MaterialCraftApp, UiState, properties, view3d};
use serde_json::json;

/// The 3D view above the Properties panel, as one small window
fn harness() -> Harness<'static, MaterialCraftApp> {
    let app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default());
    let mut harness = Harness::builder()
        .with_context_setup(|ctx| {
            MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
        })
        .with_size(vec2(900.0, 900.0))
        .build_ui_state(
            |ui, app: &mut MaterialCraftApp| {
                let whole = ui.available_rect_before_wrap();
                let (view, panel) = whole.split_top_bottom_at_y(whole.top() + 420.0);
                view3d::show(app, &mut ui.new_child(egui::UiBuilder::new().max_rect(view)));
                properties::show(app, &mut ui.new_child(egui::UiBuilder::new().max_rect(panel)));
            },
            app,
        );
    harness.run_steps(6);
    harness
}

/// The whole window, whose default dock shows the 3D view, the 2D view and Properties together
fn app_harness(size: Vec2) -> Harness<'static, MaterialCraftApp> {
    app_with_layout(size, UiState::default())
}

/// Restore a previously saved left rail even when a new workspace starts with a horizontal strip.
fn left_rail(size: Vec2) -> Harness<'static, MaterialCraftApp> {
    let saved = serde_json::from_value(json!({"viewToolbars": {"tools": "Left"}})).expect("saved toolbar placement");
    app_with_layout(size, saved)
}

fn app_with_layout(size: Vec2, state: UiState) -> Harness<'static, MaterialCraftApp> {
    let app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), state);
    let mut harness = Harness::builder().with_size(size).build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    harness.run_steps(6);
    harness
}

/// A window tall and narrow enough that the dock gives the 3D picture a portrait rect
const PORTRAIT_WINDOW: Vec2 = vec2(480.0, 1200.0);

#[test]
fn frame_key_fits_a_portrait_viewport() {
    let mut harness = app_harness(PORTRAIT_WINDOW);
    harness.state_mut().run("view.3d", json!({"rendererResolution": {"viewport": true}})).unwrap();
    harness.run_steps(3);
    let area = picture(&harness);
    assert!(area.width() < area.height());

    // A press on the picture gives it the keys
    harness.get_by_role_and_label(Role::Canvas, "3D view").click();
    harness.run_steps(2);
    harness.key_press(Key::F);
    harness.run_steps(2);

    assert!(view(&harness).distance > view(&harness).framing_distance());
}

#[test]
fn selection_and_camera_remain_independent_by_keyboard_and_toolbar() {
    use egui::accesskit::Toggled;
    use egui_kittest::kittest::NodeT as _;

    let mut harness = app_harness(vec2(1400.0, 900.0));
    harness.get_by_role_and_label(Role::Canvas, "3D view").click();
    harness.run_steps(2);

    harness.key_press(Key::V);
    harness.run_steps(2);

    let camera = "Camera: drag to orbit, pan and zoom";
    let select = "Select: click the mesh (Shift+click with any tool)";
    for label in [select, camera] {
        assert_eq!(harness.get_by_label(label).accesskit_node().data().toggled(), Some(Toggled::True), "{label}");
    }
    let center = picture(&harness).center();
    harness.hover_at(center);
    harness.run_steps(2);
    press(&mut harness, PointerButton::Primary, center, true);
    press(&mut harness, PointerButton::Primary, center, false);
    assert!(harness.state().view3d.selected);
    let yaw = view(&harness).yaw;
    drag(&mut harness, PointerButton::Primary, Modifiers::NONE, center, center + vec2(40.0, 20.0));
    assert_ne!(view(&harness).yaw, yaw);

    harness.get_by_label(select).click();
    harness.run_steps(2);
    assert!(!harness.state().view3d.selection_tool);
    assert_eq!(harness.get_by_label(camera).accesskit_node().data().toggled(), Some(Toggled::True));
}

#[test]
fn the_renderer_menu_reports_the_automatic_cpu_backend_without_offering_unavailable_modes() {
    let mut harness = harness();
    if harness.state().view3d.shown.is_none() {
        harness.state_mut().view3d.shown = Some((1, 1, std::sync::Arc::new(vec![0, 0, 0, 255])));
    }

    choose(&mut harness, &["Renderer"]);

    assert!(harness.query_by_role_and_label(Role::Heading, "CPU ray tracer (automatic)").is_some());
    for label in ["CPU ray tracer", "GPU ray tracer", "GPU path tracer"] {
        assert!(harness.query_by_role_and_label(Role::MenuItemCheckBox, label).is_none(), "{label}");
    }
    assert_eq!(painted_font_size(&harness, "CPU ray tracer (automatic)"), painted_font_size(&harness, "Edit settings"));
}

#[test]
fn renderer_dimensions_survive_viewport_mode_and_camera_overrides() {
    use egui_kittest::kittest::NodeT as _;

    let mut h = harness();
    choose(&mut h, &["Renderer", "Edit settings"]);
    let initial = view(&h).renderer_resolution;

    assert!(initial.viewport);
    let viewport = h.get_by_role_and_label(Role::CheckBox, "Use viewport resolution");

    assert_eq!(viewport.accesskit_node().data().toggled(), Some(egui::accesskit::Toggled::True));
    viewport.click();
    h.run_steps(4);

    assert!(!view(&h).renderer_resolution.viewport);
    h.get_by_role_and_label(Role::SpinButton, "Render width").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.event(Event::Text("3000".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(2);

    assert_eq!(view(&h).renderer_resolution.size, [3000, initial.size[1]]);
    assert!(!view(&h).override_resolution);

    click(&mut h, Role::CheckBox, "Use viewport resolution");
    assert!(view(&h).effective_resolution().viewport);
    for label in ["Render width", "Render height"] {
        assert!(h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().is_disabled());
    }
    assert!(!h.get_by_role_and_label(Role::ComboBox, "Render resolution scale").accesskit_node().is_disabled());

    h.state_mut().run("view.3d", json!({"overrideResolution": true, "viewportResolution": false, "renderResolution": [400, 300]})).unwrap();
    h.run_steps(2);
    click(&mut h, Role::CheckBox, "Use viewport resolution");
    assert_eq!(view(&h).effective_resolution().size, [400, 300]);
    assert!(!view(&h).renderer_resolution.viewport);
    h.state_mut().run("view.3d.resetCamera", json!({"properties": true})).unwrap();

    assert_eq!(view(&h).effective_resolution().size, [3000, initial.size[1]]);
}

#[test]
fn renderer_properties_expose_shared_settings_on_cpu_and_only_offer_gpu_path_settings_on_gpu() {
    use egui_kittest::kittest::NodeT as _;

    let mut h = app_harness(vec2(1600.0, 1400.0));
    h.state_mut().run("view.3d", json!({"pathTracer": true})).unwrap();
    choose(&mut h, &["Renderer", "Edit settings"]);
    let mode = h.get_by_role_and_label(Role::Group, "Render mode");

    assert!(mode.get_by_role_and_label(Role::CheckBox, "Path tracing").accesskit_node().is_disabled());
    assert!(mode.query_by_label_contains("CPU rendering is active").is_some());
    mode.get_by_role(Role::Button).click();
    h.run_steps(4);

    assert!(h.query_by_role_and_label(Role::CheckBox, "Path tracing").is_none());
    assert!(h.query_by_label_contains("CPU rendering is active").is_none());
    assert!(h.query_by_role_and_label(Role::CheckBox, "Use viewport resolution").is_some());
    assert!(view(&h).path_tracer, "collapsing the section retains the saved path tracing preference");

    h.get_by_role_and_label(Role::Group, "Renderer").get_by_role(Role::Button).click();
    h.run_steps(4);

    assert!(h.query_by_role_and_label(Role::Slider, "Samples per pixel").is_some());
    assert!(h.query_by_role_and_label(Role::Slider, "Ambient occlusion rays").is_some());

    let culling = view(&h).backface_culling;
    click(&mut h, Role::CheckBox, "Enable backface culling");
    assert_ne!(view(&h).backface_culling, culling);

    h.get_by_role_and_label(Role::Group, "Ground plane").get_by_role(Role::Button).click();
    h.run_steps(4);
    let ground = view(&h).ground_plane;
    click(&mut h, Role::CheckBox, "Enabled");
    assert_ne!(view(&h).ground_plane, ground);
    assert!(h.query_by_role_and_label(Role::Slider, "Target samples per pixel").is_none());
    assert!(h.query_by_role_and_label(Role::CheckBox, "Enable reflections").is_none());
}

fn painted_font_size(harness: &Harness<'_, MaterialCraftApp>, label: &str) -> f32 {
    use egui::Shape;

    fn font_size(shape: &Shape, text: &str) -> Option<f32> {
        match shape {
            Shape::Text(run) if run.galley.text() == text => run.galley.job.sections.first().map(|section| section.format.font_id.size),
            Shape::Vec(shapes) => shapes.iter().find_map(|part| font_size(part, text)),
            _ => None,
        }
    }

    harness.output().shapes.iter().find_map(|shape| font_size(&shape.shape, label)).unwrap_or_else(|| panic!("missing lettering: {label}"))
}

#[test]
fn scene_stats_use_the_menu_title_size_and_share_the_toolbar_switch() {
    use egui_kittest::kittest::NodeT as _;

    let mut harness = app_harness(vec2(1800.0, 1500.0));
    choose(&mut harness, &["Display"]);
    click(&mut harness, Role::MenuItemCheckBox, "Scene stats");
    harness.key_press(Key::Escape);
    harness.run_steps(4);

    assert_eq!(painted_font_size(&harness, "Current setup:"), painted_font_size(&harness, "Materials"));
    let rendered = harness.get_by_label("Rendered frame");
    assert!(rendered.accesskit_node().description().unwrap_or_default().contains("Point Light 1"));

    harness.get_by_label("Scene stats").click();
    harness.run_steps(4);
    assert!(!view(&harness).scene_stats);
    choose(&mut harness, &["Display"]);
    let row = harness.get_by_role_and_label(Role::MenuItemCheckBox, "Scene stats");
    assert_eq!(row.accesskit_node().data().toggled(), Some(egui::accesskit::Toggled::False));
}

#[test]
fn display_menu_buttons_use_the_same_selected_fill_as_the_camera_tool() {
    let mut h = app_harness(vec2(1500.0, 1000.0));
    // Replayed controls are nested in paint chunks. Compare the actual button
    // plates in screen coordinates whether the strip was redrawn or replayed.
    fn plate_fill(shape: &egui::epaint::ClippedShape, rect: Rect) -> Option<egui::Color32> {
        if !shape.clip_rect.contains(rect.center()) {
            return None;
        }
        let rect = shape.transform_after_tessellation.inverse() * rect;
        match &shape.shape {
            egui::Shape::PaintChunk(shapes) => shapes.iter().rev().find_map(|part| plate_fill(part, rect)),
            egui::Shape::Rect(plate)
                if rect.contains(plate.rect.center()) && plate.rect.contains(rect.center()) && plate.fill != egui::Color32::TRANSPARENT =>
            {
                Some(plate.fill)
            }
            _ => None,
        }
    }
    let fill = |h: &Harness<'_, MaterialCraftApp>, label| {
        let rect = h.get_by_role_and_label(Role::Button, label).rect();
        h.output().shapes.iter().rev().find_map(|shape| plate_fill(shape, rect))
    };
    let selected = fill(&h, "Camera: drag to orbit, pan and zoom").expect("selected camera button");

    for (button, choice) in [("Diagnostic mode", "Uvs"), ("Channels shown", "Red")] {
        assert_ne!(fill(&h, button), Some(selected));
        click(&mut h, Role::Button, button);
        click(&mut h, Role::MenuItemCheckBox, choice);
        h.hover_at(Pos2::ZERO);
        h.run_steps(4);
        assert_eq!(fill(&h, button), Some(selected), "{button}");
    }
}

#[test]
fn the_grips_float_and_redock_each_3d_toolbar_independently() {
    let mut harness = left_rail(vec2(1800.0, 1500.0));
    let grip = |harness: &Harness<'_, MaterialCraftApp>, label: &str| harness.get_by_role_and_label(Role::Button, label).rect().center();
    let tools = "Move 3D view tools";
    let display = "Move 3D view display bar";
    let initial = picture(&harness);
    let first_display = grip(&harness, display);
    let from = grip(&harness, tools);
    let rail = harness.get_by_role_and_label(Role::Toolbar, "3D view tools").rect();
    assert!((from.x - rail.center().x).abs() <= 0.5, "the grip should be centered across the vertical toolbar");
    let expected = harness.get_by_role_and_label(Role::Button, tools).rect().size();
    for label in [display, "Move 2D view display bar", "Move Parent Size toolbar", "Move Stack and alignment toolbar", "Move quick nodes"] {
        assert_eq!(harness.get_by_role_and_label(Role::Button, label).rect().size(), expected, "{label} should use the same grip size");
    }
    drag(&mut harness, PointerButton::Primary, Modifiers::NONE, from, initial.center());
    assert!(
        picture(&harness).left() < initial.left(),
        "floating the tools frees their column: grip {:?}, canvas {:?}",
        grip(&harness, tools),
        picture(&harness)
    );
    let floated = grip(&harness, tools);
    assert!(picture(&harness).contains(floated));
    assert_eq!(grip(&harness, display), first_display);

    let top = picture(&harness).center_top() + vec2(0.0, 2.0);
    drag(&mut harness, PointerButton::Primary, Modifiers::NONE, floated, top);
    let above = grip(&harness, tools);
    assert!(above.y < picture(&harness).top(), "the tools dock above the picture");
    let browser = harness.get_by_label("Scene browser").rect();
    assert!(browser.left() > above.x && browser.y_range().contains(above.y), "the tools now run horizontally");

    let scene = picture(&harness);
    let from = grip(&harness, display);
    drag(&mut harness, PointerButton::Primary, Modifiers::NONE, from, scene.center());
    assert!(
        picture(&harness).bottom() > scene.bottom(),
        "floating the display bar frees its row: {scene:?} -> {:?}, grip {from:?} -> {:?}",
        picture(&harness),
        grip(&harness, display)
    );
    let floated = grip(&harness, display);
    assert!(picture(&harness).contains(floated));
    assert_eq!(grip(&harness, tools), above);
    let bottom = picture(&harness).center_bottom() - vec2(0.0, 2.0);
    drag(&mut harness, PointerButton::Primary, Modifiers::NONE, floated, bottom);
    assert!(grip(&harness, display).y > picture(&harness).bottom());
}

#[test]
fn the_display_helpers_stay_on_the_tool_strip_at_both_heights() {
    let mut tall = left_rail(vec2(1440.0, 1500.0));
    assert!(tall.query_by_label("Wireframe").is_some() && tall.query_by_label("Display settings").is_none());
    let strip = tall.get_by_label("Wireframe").rect();
    assert!(strip.right() <= picture(&tall).left(), "the tools stand beside the picture");
    tall.get_by_label("Wireframe").click();
    tall.run_steps(4);
    assert!(view(&tall).wireframe);

    let mut short = left_rail(vec2(1440.0, 900.0));
    assert!(short.query_by_label("Display settings").is_none());
    let strip = short.get_by_label("Scene browser").rect();
    short.hover_at(strip.center());
    short.run_steps(2);
    short.event(Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -500.0),
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Unknown,
        phase: egui::TouchPhase::Move,
    });
    short.run_steps(24);
    for label in ["Wireframe", "Bounding box"] {
        let button = short.get_by_label(label);
        assert!(button.rect().right() <= picture(&short).left());
        button.click();
        short.run_steps(4);
    }
    assert!(view(&short).wireframe && view(&short).bounding_box);
}

#[test]
fn vertical_toolbar_controls_update_the_scene_and_open_their_panels() {
    use egui::accesskit::Toggled;
    use egui_kittest::kittest::NodeT as _;

    let mut h = left_rail(vec2(1440.0, 1500.0));
    let tap = |h: &mut Harness<'static, MaterialCraftApp>, label| {
        h.get_by_label(label).click();
        h.run_steps(2);
    };
    tap(&mut h, "Scene browser");

    assert!(h.state().view3d.scene_browser);

    for label in ["Root", "Camera", "Environment", "Materials"] {
        assert!(h.query_by_role_and_label(Role::TreeItem, label).is_some(), "{label}");
    }
    tap(&mut h, "Scene browser");

    let camera = "Camera: drag to orbit, pan and zoom";
    let light = "Light: drag to move Point Light 1 once created";
    tap(&mut h, light);

    assert_eq!(h.state().view3d.tool, Tool::Light);
    tap(&mut h, camera);
    assert_eq!(h.state().view3d.tool, Tool::Camera);

    let background = view(&h).background;
    tap(&mut h, "Show environment as background");

    assert_eq!(view(&h).background, materialcraft_engine::geom::view::Background::Environment);
    tap(&mut h, "Show environment as background");
    assert_eq!(view(&h).background, background);
    tap(&mut h, "Edit the Renderer properties");
    assert!(h.query_by_role_and_label(Role::CheckBox, "Use viewport resolution").is_some());
    tap(&mut h, "Displacement");
    for label in ["Height scale", "Height level", "Tessellation factor"] {
        assert!(h.query_by_role_and_label(Role::Slider, label).is_some(), "{label}");
    }

    // Each arrow press reaches the next factor instead of a value the view snaps back
    h.get_by_role_and_label(Role::Slider, "Tessellation factor").focus();
    h.run_steps(2);
    let mut factors = vec![view(&h).tessellation];
    for _ in 1..View3d::TESSELLATIONS.len() {
        h.key_press(Key::ArrowRight);
        h.run_steps(2);
        factors.push(view(&h).tessellation);
    }
    let next = |pair: &[f32]| View3d::TESSELLATIONS.windows(2).any(|step| pair == [step[0] as f32, step[1] as f32]);

    assert!(factors.windows(2).all(next), "{factors:?}");
    assert_eq!(factors, View3d::TESSELLATIONS.map(|factor| factor as f32), "each key press advances exactly one stop");
    h.key_press(Key::Escape);
    h.run_steps(2);

    assert!(h.get_by_label("Enable path tracer").accesskit_node().data().is_disabled());
    type Switch = (&'static str, fn(&View3d) -> bool);
    let switches: &[Switch] = &[
        ("Enable shadows", |v| v.shadows),
        ("Enable ground plane", |v| v.ground_plane),
        ("Wireframe", |v| v.wireframe),
        ("Bounding box", |v| v.bounding_box),
        ("Backface culling", |v| v.backface_culling),
        ("Grid", |v| v.show_grid),
        ("Axis", |v| v.show_axis),
        ("Scene stats", |v| v.scene_stats),
    ];
    for &(label, state) in switches {
        let before = state(view(&h));
        tap(&mut h, label);
        let after = state(view(&h));

        assert_ne!(before, after, "{label}");
        assert_eq!(h.get_by_label(label).accesskit_node().data().toggled(), Some(if after { Toggled::True } else { Toggled::False }));
    }
    choose(&mut h, &["Display"]);
    for &(label, state) in &switches[2..] {
        let item = h.get_by_role_and_label(Role::MenuItemCheckBox, label);
        assert_eq!(item.accesskit_node().data().toggled(), Some(if state(view(&h)) { Toggled::True } else { Toggled::False }), "{label}");
    }
}

fn view_title_action(harness: &Harness<'static, MaterialCraftApp>, action: &str) -> Option<String> {
    use egui_kittest::kittest::NodeT as _;
    let prefix = format!("{action} ");
    harness
        .query_all_by_role(Role::Button)
        .filter_map(|node| node.accesskit_node().label())
        .find(|label| label.starts_with(&prefix) && label.ends_with("3D View"))
}

fn click_view_title(harness: &mut Harness<'static, MaterialCraftApp>, action: &str) {
    let label = view_title_action(harness, action).unwrap_or_else(|| panic!("missing {action} button for the 3D view"));
    click(harness, Role::Button, &label);
}

#[test]
fn the_title_buttons_maximize_float_and_close_the_view() {
    use materialcraft_ui_egui::docking::Panel;

    let mut harness = app_harness(vec2(1440.0, 900.0));
    let docked = picture(&harness).width();
    click_view_title(&mut harness, "Maximize");
    assert!(picture(&harness).width() > docked);
    click_view_title(&mut harness, "Restore");
    assert_eq!(picture(&harness).width(), docked);

    click_view_title(&mut harness, "Undock");
    let floating = &harness.state().ui.dock.workspace().layout().floating;
    assert!(floating.iter().any(|window| window.column.panels().any(|panel| *panel == Panel::View3d)));

    let mut harness = app_harness(vec2(1440.0, 900.0));
    click_view_title(&mut harness, "Close");
    assert!(!harness.state().ui.dock.is_open(Panel::View3d));
}

#[test]
fn a_maximized_floating_view_can_be_restored_from_its_title() {
    use materialcraft_ui_egui::docking::Panel;

    let mut harness = app_harness(vec2(1440.0, 900.0));
    click_view_title(&mut harness, "Undock");
    let floating = harness.state().ui.dock.workspace().layout().floating.iter().any(|window| window.column.panels().any(|panel| *panel == Panel::View3d));
    assert!(floating);
    assert!(view_title_action(&harness, "Undock").is_none());

    let floated_picture = picture(&harness);
    harness.hover_at(floated_picture.center());
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::SHIFT, Key::Space);
    harness.run_steps(4);
    let maximized_width = picture(&harness).width();
    assert!(maximized_width > floated_picture.width());
    click_view_title(&mut harness, "Restore");

    let floating = harness.state().ui.dock.workspace().layout().floating.iter().any(|window| window.column.panels().any(|panel| *panel == Panel::View3d));
    assert!(floating);
    assert!(picture(&harness).width() < maximized_width);
    assert!(view_title_action(&harness, "Restore").is_none());
}

fn view<'harness>(harness: &'harness Harness<'static, MaterialCraftApp>) -> &'harness View3d {
    &harness.state().session.view3d
}

fn click(harness: &mut Harness<'static, MaterialCraftApp>, role: Role, label: &str) {
    harness.get_by_role_and_label(role, label).click();
    harness.run_steps(4);
}

/// Open a menu of the view's menu bar and click through to an item: the bar's titles are menu items too
fn choose(harness: &mut Harness<'static, MaterialCraftApp>, path: &[&str]) {
    for label in path {
        click(harness, Role::MenuItem, label);
    }
}

fn picture(harness: &Harness<'static, MaterialCraftApp>) -> Rect {
    harness.get_by_role_and_label(Role::Canvas, "3D view").rect()
}

fn press(harness: &mut Harness<'static, MaterialCraftApp>, button: PointerButton, position: Pos2, pressed: bool) {
    harness.event(Event::PointerButton { pos: position, button, pressed, modifiers: Modifiers::NONE });
    harness.run_steps(2);
}

/// Press `button` at `from`, move to `to` in steps and release there, with `modifiers` held
pub(super) fn drag(harness: &mut Harness<'static, MaterialCraftApp>, button: PointerButton, modifiers: Modifiers, from: Pos2, to: Pos2) {
    harness.event(Event::ModifiersChanged(modifiers));
    harness.hover_at(from);
    harness.run_steps(2);
    press(harness, button, from, true);
    for step in 1..=4 {
        harness.hover_at(from + (to - from) * (step as f32 / 4.0));
        harness.run_steps(2);
    }
    press(harness, button, to, false);
    harness.event(Event::ModifiersChanged(Modifiers::NONE));
    harness.run_steps(2);
}

#[test]
fn the_menus_run_their_commands() {
    let mut harness = harness();

    // The default is what a reset goes back to, and what the preferences keep for the next start
    harness.state_mut().run("view.3d", json!({"scene": "torus", "grid": true})).unwrap();
    choose(&mut harness, &["Scene", "Save Current State As Default"]);
    harness.state_mut().run("view.3d", json!({"scene": "cube", "grid": false})).unwrap();
    choose(&mut harness, &["Scene", "Reset Scene"]);
    assert_eq!((view(&harness).scene.as_str(), view(&harness).show_grid), ("torus", true));
    assert_eq!(harness.state().ui.prefs.default_view3d.as_ref().map(|saved| saved.scene.as_str()), Some("torus"));
}

#[test]
fn the_properties_panel_edits_the_part_the_view_asks_for() {
    let mut harness = harness();
    assert_eq!(harness.query_all_by_label("Focal Length (mm)").count(), 0, "the panel starts on the graph");

    choose(&mut harness, &["Camera", "Edit properties"]);
    assert!(harness.query_all_by_label("Focal Length (mm)").count() > 0);

    assert!(harness.query_by_label("3D view part").is_none());
    harness.get_by_role_and_label(Role::Canvas, "3D view").click_secondary();
    harness.run_steps(4);
    harness.get_by_role_and_label(Role::Menu, "3D view menu").get_by_role_and_label(Role::MenuItem, "Lights").click();
    harness.run_steps(4);
    click(&mut harness, Role::MenuItem, "Edit properties");
    assert_eq!(harness.query_all_by_role_and_label(Role::CheckBox, "Created").count(), 3, "the ambient light and the two point lights");
    assert_eq!(harness.query_all_by_label("Focal Length (mm)").count(), 0);

    // Selecting a node gives the panel back to it
    let node = harness.state().session.graph().unwrap().nodes[0].id;
    harness.state_mut().session.selection = vec![node];
    harness.run_steps(4);
    assert_eq!(harness.query_all_by_role_and_label(Role::CheckBox, "Created").count(), 0);
}

#[test]
fn light_colors_are_inline_and_point_lights_only_add_intensity() {
    use egui_kittest::kittest::NodeT as _;
    let mut h = app_harness(vec2(1800.0, 1700.0));
    choose(&mut h, &["Environment", "Edit properties"]);
    let enabled = h.get_by_role_and_label(Role::CheckBox, "Enabled").rect();
    let exposure = h.get_by_role_and_label(Role::Label, "Exposure").rect();
    choose(&mut h, &["Lights", "Edit properties"]);

    for group in ["Ambient Light", "Point Light 1", "Point Light 2"] {
        let light = h.get_by_role_and_label(Role::Group, group);
        let created = light.get_by_role_and_label(Role::CheckBox, "Created").rect();
        let color = light.get_by_role_and_label(Role::Label, "Color").rect();

        assert_eq!(created.left(), enabled.left());
        assert_eq!(color.top() - created.bottom(), exposure.top() - enabled.bottom());
        let widths = ["sRGB", "Float", "HSV"].map(|name| light.get_by_role_and_label(Role::CheckBox, name).rect().width());

        assert_eq!(widths, [widths[0]; 3]);
    }

    for name in ["Angle around the scene", "Angle above the horizon", "Distance"] {
        assert!(h.query_by_role_and_label(Role::Slider, name).is_none(), "{name}");
    }

    let values = |h: &Harness<'static, MaterialCraftApp>, name| {
        h.query_all_by_role_and_label(Role::Slider, name).map(|n| n.accesskit_node().numeric_value().unwrap()).collect::<Vec<_>>()
    };

    assert_eq!(values(&h, "Red"), vec![0.0, 255.0, 51.0]);
    assert_eq!(values(&h, "Intensity"), vec![1.0, 1.0]);

    h.query_all_by_role_and_label(Role::CheckBox, "Created").nth(1).unwrap().click();
    h.run_steps(3);

    assert!(view(&h).lights[0].enabled);

    let set_red = |h: &mut Harness<'static, MaterialCraftApp>, value: &str| {
        let input = h.query_all_by_role_and_label(Role::SpinButton, "Red").nth(1).unwrap();
        input.click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.run_steps(2);
        h.event(Event::Text(value.into()));
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(3);
    };
    set_red(&mut h, "128");

    assert_eq!(values(&h, "Red"), vec![0.0, 128.0, 51.0]);
    assert!((view(&h).lights[0].color[0] - materialcraft_engine::image::srgb_to_linear(128.0 / 255.0)).abs() < 0.0001);

    let unchanged = view(&h).clone();
    h.query_all_by_role_and_label(Role::CheckBox, "Float").nth(1).unwrap().click();
    h.run_steps(3);

    assert!((values(&h, "Red")[1] - 128.0 / 255.0).abs() < 0.001);
    h.query_all_by_role_and_label(Role::CheckBox, "sRGB").nth(1).unwrap().click();
    h.run_steps(3);

    assert!((values(&h, "Red")[1] - f64::from(unchanged.lights[0].color[0])).abs() < 0.001);
    assert_eq!(*view(&h), unchanged);

    set_red(&mut h, "0.5");

    assert!((view(&h).lights[0].color[0] - 0.5).abs() < 0.001);
    let unchanged = view(&h).clone();

    h.query_all_by_role_and_label(Role::CheckBox, "HSV").nth(1).unwrap().click();
    h.run_steps(3);

    assert_eq!(values(&h, "Hue").len(), 1);
    h.query_all_by_role_and_label(Role::CheckBox, "sRGB").nth(1).unwrap().click();
    h.run_steps(3);

    assert_eq!(*view(&h), unchanged);

    h.query_all_by_role_and_label(Role::CheckBox, "Created").nth(1).unwrap().click();
    h.run_steps(3);

    assert!(h.get_by_role_and_label(Role::Slider, "Hue").accesskit_node().is_disabled());
    assert!(!view(&h).lights[0].enabled);
}

#[test]
fn the_camera_background_picker_writes_the_camera_color_independently_of_the_lights() {
    use egui_kittest::kittest::NodeT as _;

    let mut h = app_harness(vec2(1600.0, 1400.0));
    choose(&mut h, &["Camera", "Edit properties"]);
    let initial = view(&h).clone();
    let component = h.get_by_role_and_label(Role::Group, "Camera Component");

    assert!(component.query_by_role_and_label(Role::ComboBox, "Background Type").is_some());
    assert!(h.query_by_role_and_label(Role::Heading, "Camera").is_none());
    assert!(h.get_by_role_and_label(Role::ColorWell, "Background Color").accesskit_node().is_disabled());
    click(&mut h, Role::ComboBox, "Background Type");
    click(&mut h, Role::ListBoxOption, "Uniform Color");
    for name in ["sRGB", "Float", "HSV"] {
        assert!(!h.get_by_role_and_label(Role::CheckBox, name).accesskit_node().is_disabled());
        let caption = h.get_by_role_and_label(Role::Label, name).rect();

        assert!(
            caption.width() > 0.0 && caption.left() >= h.get_by_role_and_label(Role::CheckBox, name).rect().right() - 1.0,
            "{name} caption beside checkbox"
        );
    }
    click(&mut h, Role::ColorWell, "Background Color");

    assert!(h.query_by_role_and_label(Role::Dialog, "Color Editor").is_some());
    h.get_by_label("Hex color").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.event(Event::Text("#0080ff40".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
    let background = view(&h).background_color;

    assert_eq!([background[0], background[2]], [0.0, 1.0]);
    assert!((view(&h).background_alpha - 64.0 / 255.0).abs() < 0.0001);
    assert!((background[1] - materialcraft_engine::image::srgb_to_linear(128.0 / 255.0)).abs() < 0.0001);
    assert_eq!((view(&h).ambient, view(&h).lights), (initial.ambient, initial.lights));
}

#[test]
fn the_light_swatch_opens_a_live_rgba_editor_for_its_own_light() {
    let mut h = app_harness(vec2(1600.0, 1300.0));
    choose(&mut h, &["Lights", "Edit properties"]);
    let points = view(&h).lights;
    h.query_all_by_role_and_label(Role::ColorWell, "Color").next().unwrap().click();
    h.run_steps(4);
    let editor = h.get_by_role_and_label(Role::Dialog, "Color Editor");

    assert_eq!(editor.get_by_role_and_label(Role::CheckBox, "sRGB").rect().width(), editor.get_by_role_and_label(Role::CheckBox, "Float").rect().width());
    h.get_by_label("Hex color").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.event(Event::Text("#ff800040".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
    let ambient = view(&h).ambient;

    assert_eq!(ambient.color[0], 1.0);
    assert_eq!(ambient.color[2], 0.0);
    assert!((ambient.color[1] - materialcraft_engine::image::srgb_to_linear(128.0 / 255.0)).abs() < 0.0001);
    assert!((ambient.alpha - 64.0 / 255.0).abs() < 0.0001);
    assert_eq!(view(&h).lights, points);
}

#[test]
fn each_view_menu_is_reachable_from_its_title_and_the_viewport() {
    let mut h = harness();
    for (title, role, action) in [
        ("Scene", Role::MenuItem, "Reset Scene"),
        ("Materials", Role::MenuItem, "Add"),
        ("Lights", Role::MenuItem, "Reset Lights"),
        ("Camera", Role::MenuItem, "Front"),
        ("Environment", Role::MenuItem, "Reset Environment"),
        ("Display", Role::MenuItemCheckBox, "Wireframe"),
        ("Renderer", Role::MenuItem, "Edit settings"),
    ] {
        choose(&mut h, &[title]);
        assert!(h.query_by_role_and_label(role, action).is_some(), "missing {action} under {title}");
        if title == "Camera" {
            assert_eq!(painted_font_size(&h, "Viewpoint"), painted_font_size(&h, action));
        }
        h.key_press(Key::Escape);
        h.run_steps(3);
        h.get_by_role_and_label(Role::Canvas, "3D view").click_secondary();
        h.run_steps(3);
        h.get_by_role_and_label(Role::Menu, "3D view menu").get_by_role_and_label(Role::MenuItem, title).click();
        h.run_steps(3);
        assert!(h.query_by_role_and_label(role, action).is_some(), "missing {action} in the {title} context menu");
        if title == "Camera" {
            assert_eq!(painted_font_size(&h, "Viewpoint"), painted_font_size(&h, action));
        }
        h.key_press(Key::Escape);
        h.run_steps(2);
        h.key_press(Key::Escape);
        h.run_steps(2);
    }
}

/// Guards the 3D properties against a render storm (review item 4): a part shown with no input sends no `view.3d`
/// edit, so its colours and numbers do not drift through their sRGB and float round trips and re-render every pass.
#[test]
fn the_properties_panel_leaves_the_view_as_it_is_until_a_control_is_edited() {
    let mut harness = harness();
    let before = view(&harness).clone();
    for path in [
        &["Materials", "Default", "Edit properties"][..],
        &["Lights", "Edit properties"],
        &["Camera", "Edit properties"],
        &["Environment", "Edit properties"],
        &["Renderer", "Edit settings"],
    ] {
        choose(&mut harness, path);
        harness.run_steps(4);
        assert_eq!(*view(&harness), before, "showing {path:?} changed the view");
    }
}

#[test]
fn typed_uv_repeats_can_exceed_the_slider_track_limit() {
    let mut harness = harness();
    choose(&mut harness, &["Materials", "Default", "Edit properties"]);

    let input = harness.get_by_role_and_label(Role::SpinButton, "Tiling");
    input.click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(2);
    harness.event(Event::Text("32".into()));
    harness.run_steps(4);

    assert_eq!(view(&harness).tiling, 32.0);
}

#[test]
fn environment_rotation_sliders_share_both_endpoints() {
    use egui_kittest::kittest::NodeT as _;
    let mut h = app_harness(vec2(1500.0, 1200.0));
    choose(&mut h, &["Environment", "Edit properties"]);
    for (edit, input, turns, degrees) in [("Degrees", "360", 1.0, 360.0), ("Turns", "0.25", 0.25, 90.0), ("Degrees", "0", 0.0, 0.0), ("Turns", "1", 1.0, 360.0)]
    {
        h.get_by_role_and_label(Role::SpinButton, edit).click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.run_steps(2);
        h.event(Event::Text(input.into()));
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert_eq!(f64::from(view(&h).env_rotation), degrees);
        for (label, expected) in [("Degrees", degrees), ("Turns", turns)] {
            assert_eq!(
                h.get_by_role_and_label(Role::Slider, label).accesskit_node().numeric_value(),
                Some(expected),
                "{label} after setting {edit} to {input}"
            );
        }
    }
    let track = h.get_by_role_and_label(Role::Slider, "Degrees").rect();
    drag(&mut h, PointerButton::Primary, Modifiers::NONE, track.center(), track.right_center() - vec2(1.0, 0.0));
    assert_eq!(view(&h).env_rotation, 360.0);
    assert_eq!(h.get_by_role_and_label(Role::Slider, "Turns").accesskit_node().numeric_value(), Some(1.0));
}

#[test]
fn dragging_moves_the_camera_or_the_active_light() {
    let mut harness = harness();
    let area = picture(&harness);
    let (from, to) = (area.center(), area.center() + vec2(60.0, 30.0));
    let start = view(&harness).clone();

    drag(&mut harness, PointerButton::Primary, Modifiers::NONE, from, to);
    let orbited = view(&harness).clone();
    assert!(orbited.yaw != start.yaw && orbited.pitch != start.pitch, "the primary button orbits");
    assert_eq!((orbited.target, orbited.distance), (start.target, start.distance));

    drag(&mut harness, PointerButton::Middle, Modifiers::NONE, from, to);
    let panned = view(&harness).clone();
    assert!(panned.target != orbited.target, "the middle button pans");
    assert_eq!((panned.yaw, panned.distance), (orbited.yaw, orbited.distance));

    drag(&mut harness, PointerButton::Secondary, Modifiers::ALT, from, to);
    let zoomed = view(&harness).clone();
    assert!(zoomed.distance > panned.distance, "dragging the secondary button down moves away");
    assert_eq!(zoomed.target, panned.target);

    harness.state_mut().view3d.tool = Tool::Light;
    drag(&mut harness, PointerButton::Primary, Modifiers::NONE, from, to);
    drag(&mut harness, PointerButton::Secondary, Modifiers::NONE, from, to);
    assert_eq!(view(&harness).lights, start.lights, "dragging leaves an uncreated light alone");
    harness.state_mut().run("view.3d", json!({"light1":{"enabled":true}})).unwrap();
    drag(&mut harness, PointerButton::Primary, Modifiers::NONE, from, to);
    let lit = view(&harness).lights[0];
    assert!(lit.enabled && lit.yaw != start.lights[0].yaw && lit.pitch != start.lights[0].pitch);
    assert_eq!(view(&harness).yaw, orbited.yaw, "the camera stays");

    drag(&mut harness, PointerButton::Secondary, Modifiers::NONE, from, to);
    assert!(view(&harness).lights[0].distance > lit.distance);
}

#[test]
fn a_second_button_does_not_steal_a_running_orbit() {
    let mut h = app_harness(vec2(1400.0, 900.0));
    let pos = picture(&h).center();
    h.hover_at(pos);
    press(&mut h, PointerButton::Primary, pos, true);
    let middle = pos + vec2(30.0, 0.0);
    h.hover_at(middle);
    h.run_steps(2);
    let before = view(&h).yaw;
    press(&mut h, PointerButton::Secondary, middle, true);
    press(&mut h, PointerButton::Secondary, middle, false);
    let end = middle + vec2(30.0, 0.0);
    h.hover_at(end);
    h.run_steps(2);
    press(&mut h, PointerButton::Primary, end, false);
    assert_ne!(view(&h).yaw, before);
}

#[test]
fn clicks_select_the_mesh_and_keys_act_on_the_focused_picture() {
    let mut harness = app_harness(vec2(1400.0, 900.0));
    let area = picture(&harness);
    harness.state_mut().view3d.selection_tool = true;

    harness.hover_at(area.center());
    harness.run_steps(2);
    press(&mut harness, PointerButton::Primary, area.center(), true);
    press(&mut harness, PointerButton::Primary, area.center(), false);
    assert!(harness.state().view3d.selected, "a click on the mesh selects it");

    harness.key_press(Key::Escape);
    harness.run_steps(2);
    assert!(!harness.state().view3d.selected, "Escape clears the selection");

    let corner = area.left_top() + vec2(6.0, 6.0);
    harness.state_mut().view3d.selected = true;
    harness.hover_at(corner);
    harness.run_steps(2);
    press(&mut harness, PointerButton::Primary, corner, true);
    press(&mut harness, PointerButton::Primary, corner, false);
    assert!(!harness.state().view3d.selected, "a click beside the mesh selects nothing");

    harness.state_mut().session.view3d.yaw = 120.0;
    harness.state_mut().session.view3d.target = [0.4, 0.0, 0.0];
    harness.key_press(Key::F);
    harness.run_steps(2);
    assert_eq!((view(&harness).yaw, view(&harness).target), (120.0, [0.0; 3]), "F frames the mesh from where the camera is");
    harness.key_press(Key::R);
    harness.run_steps(2);
    assert_eq!(view(&harness).yaw, 35.0, "R puts the camera back");

    // Shift+R also puts the camera's properties back
    harness.state_mut().run("view.3d", json!({"focalLength": 80.0, "yaw": 200.0})).unwrap();
    harness.key_press_modifiers(Modifiers::SHIFT, Key::R);
    harness.run_steps(2);
    assert_eq!((view(&harness).focal_length, view(&harness).yaw), (35.0, 35.0));

    // One notch of the wheel moves the camera away by a fortieth of its distance
    let distance = view(&harness).distance;
    harness.hover_at(area.center());
    harness.event(Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, -1.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    });
    harness.run_steps(30);
    let moved = view(&harness).distance / distance;
    assert!(moved > 1.0 && (moved - 0.025f32.exp()).abs() < 0.002, "scrolling down moves away by 2.5%: {moved}");

    // Only zoom direction should reverse
    harness.state_mut().ui.prefs.invert_zoom = true;
    harness.run_steps(2);
    let before = view(&harness).distance;
    harness.event(Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, -1.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    });
    harness.run_steps(30);
    assert!(view(&harness).distance < before, "Invert Wheel Zoom makes the same notch zoom in");
}

#[test]
fn temporary_light_controls_leave_control_shift_drag_for_the_environment() {
    let mut harness = harness();
    let from = picture(&harness).center();
    let to = from + vec2(60.0, 30.0);
    drag(&mut harness, PointerButton::Primary, Modifiers::SHIFT, from, to);
    assert!(!view(&harness).lights[0].enabled);
    harness.state_mut().run("view.3d", json!({"light1":{"enabled":true}})).unwrap();
    let start = view(&harness).clone();
    drag(&mut harness, PointerButton::Primary, Modifiers::SHIFT, from, to);
    let lit = view(&harness).lights[0];
    assert!(lit.enabled && lit.yaw != start.lights[0].yaw);
    assert_eq!(view(&harness).yaw, start.yaw);
    drag(&mut harness, PointerButton::Secondary, Modifiers::SHIFT, from, to);
    let moved = view(&harness).lights[0];
    assert!(moved.distance > lit.distance);
    drag(&mut harness, PointerButton::Secondary, Modifiers::SHIFT | Modifiers::CTRL, from, to);
    assert_ne!(view(&harness).env_rotation, start.env_rotation);
    assert_eq!(view(&harness).lights[0], moved);
}

#[test]
fn scene_browser_matches_library_row_spacing_and_keeps_selection_through_collapse() {
    use egui_kittest::kittest::NodeT as _;

    let mut h = app_harness(vec2(1600.0, 1200.0));
    h.get_by_label("Scene browser").click();
    h.run_steps(4);
    let row = |name: &str| h.get_by_role_and_label(Role::TreeItem, name).rect();
    let camera = row("Camera");
    let favorite = row("Favorites");

    assert_eq!(camera.height(), favorite.height());
    assert_eq!(camera.top() - row("Root").top(), row("Graph items").top() - favorite.top());
    let scene = h.get_by_role_and_label(Role::List, "Scene").rect();

    assert!((scene.right() - picture(&h).left()).abs() < 1.0, "the tree extends to the viewport edge");

    click(&mut h, Role::TreeItem, "Camera");
    assert_eq!(h.get_by_role_and_label(Role::TreeItem, "Camera").accesskit_node().is_selected(), Some(true));
    click(&mut h, Role::Button, "Collapse Root");
    assert!(h.query_by_role_and_label(Role::TreeItem, "Camera").is_none());
    click(&mut h, Role::Button, "Expand Root");
    assert_eq!(h.get_by_role_and_label(Role::TreeItem, "Camera").accesskit_node().is_selected(), Some(true));
}

#[test]
fn the_light_tool_moves_the_second_light_selected_in_the_scene_browser() {
    let mut harness = app_harness(vec2(1800.0, 1500.0));
    harness.state_mut().run("view.3d", json!({"light1":{"enabled":true},"light2":{"enabled":true}})).unwrap();
    harness.state_mut().view3d.tool = Tool::Light;
    harness.state_mut().view3d.scene_browser = true;
    harness.run_steps(4);
    click(&mut harness, Role::TreeItem, "Point Light 2");
    let start = view(&harness).lights;
    let from = picture(&harness).center();
    let to = from + vec2(60.0, 30.0);

    drag(&mut harness, PointerButton::Primary, Modifiers::NONE, from, to);
    drag(&mut harness, PointerButton::Secondary, Modifiers::NONE, from, to);

    let moved = view(&harness).lights;
    assert_eq!(moved[0], start[0]);
    assert_ne!(moved[1].yaw, start[1].yaw);
    assert_ne!(moved[1].pitch, start[1].pitch);
    assert!(moved[1].distance > start[1].distance);

    harness.key_press_modifiers(Modifiers::SHIFT, Key::R);
    harness.run_steps(3);

    assert_eq!(view(&harness).lights, start);
}

#[test]
fn a_floating_toolbar_stays_above_the_raised_3d_window() {
    let mut harness = app_harness(vec2(1800.0, 1500.0));
    click_view_title(&mut harness, "Undock");
    let grip = harness.get_by_role_and_label(Role::Button, "Move 3D view tools").rect().center();
    let center = picture(&harness).center();
    drag(&mut harness, PointerButton::Primary, Modifiers::NONE, grip, center);
    let floated = harness.get_by_role_and_label(Role::Button, "Move 3D view tools").rect().center();
    assert!(picture(&harness).contains(floated));

    let point = picture(&harness).center_bottom() - vec2(0.0, 20.0);
    harness.hover_at(point);
    press(&mut harness, PointerButton::Primary, point, true);
    press(&mut harness, PointerButton::Primary, point, false);
    harness.run_steps(3);
    harness.get_by_label("Scene browser").click();
    harness.run_steps(4);

    assert!(harness.state().view3d.scene_browser);
}

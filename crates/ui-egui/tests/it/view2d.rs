//! The 2D view's toolbars, panels and pointer input change what the view shows.
use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use materialcraft_ui_egui::state::ImageCamera;
use materialcraft_ui_egui::{MaterialCraftApp, UiState, view2d};
use serde_json::json;

const GRAPH_SIZE: u32 = 256;

/// An app whose 2D view shows a uniform node, gray or color, with two graph outputs behind it
fn app(color: bool) -> MaterialCraftApp {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.run("file.new", json!({"template": "empty", "size": GRAPH_SIZE})).unwrap();
    let node = add(&mut app, json!({"def": "uniform", "params": {"color_mode": color}}));
    add(&mut app, json!({"def": "output", "params": {"identifier": "basecolor"}, "connectFrom": {"node": node}}));
    add(&mut app, json!({"def": "output", "params": {"identifier": "roughness"}, "connectFrom": {"node": node}}));
    app.run("view.2d", json!({"node": node})).unwrap();
    app.session.cook();
    app
}

fn add(app: &mut MaterialCraftApp, node: serde_json::Value) -> u64 {
    app.run("graph.node.add", node).unwrap()["id"].as_u64().unwrap()
}

/// The component harness (sh.A31) drawing the 2D view alone in a `width` by 640 window
fn harness_sized(app: MaterialCraftApp, width: f32) -> Harness<'static, MaterialCraftApp> {
    let mut harness = Harness::builder()
        .with_size(vec2(width, 640.0))
        .with_step_dt(1.0 / 60.0)
        .with_context_setup(|ctx| {
            MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
        })
        .build_ui_state(|ui, app: &mut MaterialCraftApp| view2d::show(app, ui), app);
    harness.run();
    harness
}

fn harness(app: MaterialCraftApp) -> Harness<'static, MaterialCraftApp> {
    harness_sized(app, 900.0)
}

#[test]
fn fit_can_show_an_image_wider_than_the_manual_zoom_limit() {
    let mut app = app(false);
    app.session.graph_mut().unwrap().size = [GRAPH_SIZE.ilog2(); 2];
    app.session.cook();
    let graph = app.session.graph;
    app.session.pkg.graphs[graph].physical_size = [100.0, 1.0, 0.0];
    app.session.view2d.physical_size = true;
    let mut harness = harness_sized(app, 300.0);
    harness.run_steps(2);

    let camera = harness.state().ui.image_camera;
    assert!(camera.fit);
    assert!(camera.zoom < view2d::ZOOM_SCHEME.rungs[0], "Fit needs to use the whole available width; zoom was {}", camera.zoom);
}

/// Presses "Copy Image to Clipboard", replaces the displayed buffer with `pixels` while the button is held, and
/// releases it: the copy reads the buffer at the click
fn copy_with(harness: &mut Harness<'static, MaterialCraftApp>, pixels: (u32, u32, Vec<u8>)) {
    let position = harness.get_by_role_and_label(egui::accesskit::Role::Button, "Copy Image to Clipboard").rect().center();
    harness.event(Event::PointerMoved(position));
    harness.event(Event::PointerButton { pos: position, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    harness.step();
    let (width, height, pixels) = pixels;
    harness.state_mut().view2d.shown = Some((width, height, std::sync::Arc::new(pixels)));
    harness.event(Event::PointerButton { pos: position, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    harness.step();
}

/// The first pixel of the image the pass offered to egui's clipboard
fn copied_pixel(harness: &Harness<'static, MaterialCraftApp>) -> Option<egui::Color32> {
    harness.output().platform_output.commands.iter().find_map(|command| match command {
        egui::OutputCommand::CopyImage(image) => image.pixels.first().copied(),
        _ => None,
    })
}

#[test]
fn copying_premultiplied_pixels_keeps_their_display_brightness() {
    let mut harness = harness(app(true));
    harness.state_mut().session.view2d.premultiplied = true;
    harness.run();
    copy_with(&mut harness, (1, 1, vec![64, 0, 0, 128]));

    let [red, _, _, alpha] = copied_pixel(&harness).expect("the copy offers an image").to_srgba_unmultiplied();

    // Straight alpha converts premultiplied 64 over alpha 128 to about 127.5
    let straight = 64.0 * 255.0 / 128.0;
    assert_eq!(alpha, 128);
    assert!((f32::from(red) - straight).abs() <= 1.0, "the color keeps its brightness over its alpha: {red}");
}

#[test]
fn copy_button_rejects_an_invalid_display_buffer_before_the_clipboard_write() {
    let mut harness = harness(app(true));
    copy_with(&mut harness, (2, 1, vec![1, 2, 3]));

    assert!(copied_pixel(&harness).is_none(), "nothing reaches the clipboard");

    // The component harness leaves the toast in the outbox
    assert!(harness.state().toasts.iter().any(|toast| toast.error && toast.text.contains("displayed RGBA")));
}

fn click(harness: &mut Harness<'static, MaterialCraftApp>, label: &str) {
    harness.get_by_role_and_label(egui::accesskit::Role::Button, label).click();
    harness.run();
}

fn image_area(harness: &Harness<'static, MaterialCraftApp>) -> Rect {
    harness.get_by_label("2D view").rect()
}

fn press(harness: &mut Harness<'static, MaterialCraftApp>, button: PointerButton, position: Pos2, pressed: bool) {
    harness.event(Event::PointerButton { pos: position, button, pressed, modifiers: Modifiers::NONE });
    harness.run();
}

/// Press `button` at `from`, move to `to` and release there
fn drag(harness: &mut Harness<'static, MaterialCraftApp>, button: PointerButton, from: Pos2, to: Pos2) {
    harness.hover_at(from);
    harness.run();
    press(harness, button, from, true);
    for step in 1..=4 {
        harness.hover_at(from + (to - from) * (step as f32 / 4.0));
        harness.run();
    }
    press(harness, button, to, false);
}

#[test]
fn the_zoom_buttons_step_the_zoom_and_fit_fills_the_view_exactly() {
    let mut harness = harness(app(false));
    let first = harness.state().ui.image_camera;
    assert!(first.fit);

    // While the fit holds the zoom follows the area
    harness.set_size(vec2(600.0, 400.0));
    harness.run();
    let fitted = harness.state().ui.image_camera;
    assert!(fitted.fit, "a resize keeps the fit");
    assert!(fitted.zoom < first.zoom, "a smaller area fits a smaller zoom: {first:?} then {fitted:?}");

    // A fitted square fills the shorter side
    let area = image_area(&harness);
    let side = fitted.zoom * f64::from(GRAPH_SIZE);
    assert!(area.width() > area.height(), "the view is wider than tall: {area:?}");
    assert!((side - f64::from(area.height())).abs() < 1.0, "the fitted image is {side} high in {area:?}");

    click(&mut harness, "Zoom in");
    let closer = harness.state().ui.image_camera;
    assert!(!closer.fit);
    assert!(closer.zoom > fitted.zoom, "{fitted:?} then {closer:?}");

    click(&mut harness, "Zoom out");
    click(&mut harness, "Zoom out");
    assert!(harness.state().ui.image_camera.zoom < fitted.zoom);

    click(&mut harness, "1:1");
    assert!((harness.state().ui.image_camera.zoom - 1.0).abs() < 1.0e-9, "{:?}", harness.state().ui.image_camera);

    click(&mut harness, "Make the image fit in the view");
    let refitted = harness.state().ui.image_camera;
    assert!(refitted.fit);
    assert!((refitted.zoom - fitted.zoom).abs() < 1.0e-9, "{fitted:?} then {refitted:?}");
}

#[test]
fn dragging_pans_until_the_information_panel_gives_the_primary_button_to_the_sampler() {
    let mut harness = harness(app(false));
    let center = image_area(&harness).center();
    let before = harness.state().ui.image_camera.center;

    drag(&mut harness, PointerButton::Primary, center, center + vec2(40.0, 20.0));
    assert_ne!(harness.state().ui.image_camera.center, before, "a primary drag pans");
    assert!(!harness.state().ui.image_camera.fit);
    assert_eq!(harness.state().session.view2d.sampler, None);

    // With the panel open a click places the sampler under the pointer and the image stays put
    click(&mut harness, "Make the image fit in the view");
    click(&mut harness, "Image Information");
    let center = image_area(&harness).center();
    let fitted = harness.state().ui.image_camera.center;
    drag(&mut harness, PointerButton::Primary, center, center);
    let sampler = harness.state().session.view2d.sampler.expect("a click places the sampler");
    assert!(sampler.iter().all(|coordinate| (coordinate - 0.5).abs() < 0.05), "{sampler:?}");
    assert!(harness.state().ui.image_camera.fit);

    // The middle button still pans
    drag(&mut harness, PointerButton::Middle, center, center + vec2(-30.0, 10.0));
    assert_ne!(harness.state().ui.image_camera.center, fitted, "a middle drag pans");

    // Pausing the sampler restores primary panning without a hand over the pixel being inspected
    harness.get_by_label("Color sampler").click();
    harness.run();
    let before = harness.state().ui.image_camera.center;
    let center = image_area(&harness).center();
    drag(&mut harness, PointerButton::Primary, center, center + vec2(20.0, 0.0));

    assert_ne!(harness.state().ui.image_camera.center, before);
    assert_eq!(harness.state().session.view2d.sampler, Some(sampler));
    assert_eq!(craft_ui::runtime::cursor::current(&harness.ctx), Some(craft_behavior::CursorIcon::Default.into()));

    click(&mut harness, "Remove the color sampler");
    assert_eq!(harness.state().session.view2d.sampler, None);
}

#[test]
fn the_zoom_lock_decides_what_a_new_image_size_does() {
    for (maintain_zoom, expected_ratio) in [(true, 1.0), (false, 2.0)] {
        let mut harness = harness(app(false));
        harness.state_mut().run("view.2d", json!({"maintainZoom": maintain_zoom})).unwrap();
        let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0)), Point::new(128.0, 128.0), 0.5);
        harness.state_mut().ui.image_camera = ImageCamera::from_view(&view, false);
        harness.run();
        let before = harness.state().ui.image_camera.zoom;

        // Halving the parent dimensions halves the inherited image
        let app = harness.state_mut();
        app.run("graph.size", json!({"width": GRAPH_SIZE / 2})).unwrap();
        app.session.cook();
        harness.run();

        let (_, image) = harness.state().session.view2d_image().unwrap();
        assert_eq!(image.width(), GRAPH_SIZE / 2);
        let ratio = harness.state().ui.image_camera.zoom / before;
        assert!((ratio - expected_ratio).abs() < 1.0e-6, "maintain zoom {maintain_zoom}: the zoom changed by {ratio}");
    }
}

#[test]
fn fit_tracks_the_view_during_a_parent_resize_when_zoom_is_unlocked() {
    let mut h = harness(app(false));
    h.state_mut().run("view.2d", json!({"maintainZoom": false})).unwrap();
    let before = h.state().ui.image_camera;
    h.state_mut().run("graph.size", json!({"width": GRAPH_SIZE * 2})).unwrap();
    h.step();
    let after = h.state().ui.image_camera;
    assert!(before.fit && after.fit);
    assert_eq!(after.zoom * 2.0, before.zoom);
    assert_eq!(h.state().view2d.screenshot_pixels().unwrap().0, GRAPH_SIZE * 2);
}

#[test]
fn resizing_from_fit_draws_a_resampled_image_on_the_first_frame_until_exact_pixels_arrive() {
    use egui_kittest::kittest::{By, NodeT};
    use std::sync::Arc;

    fn picture(h: &Harness<'_, MaterialCraftApp>, size: [usize; 2]) -> (egui::TextureId, Rect) {
        let output = h.output();
        let textures = h.ctx.tex_manager();
        h.ctx
            .tessellate(output.shapes.clone(), output.pixels_per_point)
            .into_iter()
            .filter_map(|primitive| {
                let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive else { return None };
                let matches = textures.read().meta(mesh.texture_id).is_some_and(|texture| texture.size == size);
                matches.then(|| (mesh.texture_id, mesh.calc_bounds()))
            })
            .max_by(|(_, left), (_, right)| left.area().total_cmp(&right.area()))
            .expect("the image texture is drawn")
    }

    use materialcraft_engine::core::{FunctionGraph, Value};
    let mut app = app(true);
    let noise = add(&mut app, json!({"def": "pixel_processor"}));
    let mut function = FunctionGraph::default();
    let one = function.add_constant(Value::Float(1.0));
    function.output = Some(function.add("rand", &[one], None));
    app.run("graph.node.param", json!({"id": noise, "param": "function", "value": Value::Function(Box::new(function))})).unwrap();
    app.run("view.2d", json!({"node": noise})).unwrap();
    app.session.cook();
    let mut h = harness(app);
    assert!(h.state().ui.image_camera.fit);
    let zoom = h.state().ui.image_camera.zoom;
    let source = Arc::clone(&h.state().view2d.shown.as_ref().unwrap().2);
    assert!(source.as_chunks::<4>().0.windows(2).any(|pair| pair[0] != pair[1]));
    let (_, before) = picture(&h, [GRAPH_SIZE as usize; 2]);
    let ctx = h.ctx.clone();
    let copy = |app: &mut MaterialCraftApp| materialcraft_ui_egui::control::handle(app, &ctx, "command.run", &json!({"id":"view.2d.copyImage"}));

    for [width, height] in [[GRAPH_SIZE * 2; 2], [GRAPH_SIZE * 2, GRAPH_SIZE / 2], [GRAPH_SIZE / 2, GRAPH_SIZE * 2]] {
        h.state_mut().run("graph.size", json!({"width": width, "height": height})).unwrap();
        h.step();

        let (drawn, rect) = picture(&h, [width as usize, height as usize]);
        assert_eq!(h.state().ui.image_camera.zoom, zoom);
        assert_eq!(rect.size(), vec2(before.width() * width as f32 / GRAPH_SIZE as f32, before.height() * height as f32 / GRAPH_SIZE as f32));
        assert_eq!(rect.center(), before.center());
        let (w, hgt, pixels) = h.state().view2d.screenshot_pixels().unwrap();
        assert_eq!([w, hgt], [width, height]);
        for (x, y) in [(0, 0), (width / 2 + 1, height / 3), (width - 1, height - 1)] {
            let (sx, sy) = ((2 * x + 1) * GRAPH_SIZE / (2 * width), (2 * y + 1) * GRAPH_SIZE / (2 * height));
            let (i, j) = (4 * (y * width + x) as usize, 4 * (sy * GRAPH_SIZE + sx) as usize);
            assert_eq!(pixels[i..i + 4], source[j..j + 4], "each resize samples the original pixels");
        }
        assert!(Arc::ptr_eq(&source, &h.state().view2d.shown.as_ref().unwrap().2));
        assert_eq!(h.get(By::new().label_contains("Rendering · resized from")).accesskit_node().live(), egui::accesskit::Live::Polite);
        assert!(h.get_by_label("Copy Image to Clipboard").accesskit_node().is_disabled());
        assert_eq!(copy(h.state_mut())["ok"], false);
        h.step();
        assert!(Arc::ptr_eq(&source, &h.state().view2d.shown.as_ref().unwrap().2));
        assert_eq!(picture(&h, [width as usize, height as usize]).0, drawn, "successive draws reuse the resized texture");
    }

    materialcraft_ui_egui::cook::toggle_suspended(h.state_mut());
    h.step();
    assert!(h.query(By::new().label_contains("Rendering suspended")).is_some());
    assert!(h.query(By::new().label_contains("Rendering · resized from")).is_none());
    assert_eq!(copy(h.state_mut())["ok"], false);
    materialcraft_ui_egui::cook::toggle_suspended(h.state_mut());
    h.step();
    assert!(h.query(By::new().label_contains("Rendering · resized from")).is_some());

    // Returning to the already cooked size can resolve immediately, before the resized picture has been replaced
    h.state_mut().run("graph.size", json!({"width": GRAPH_SIZE, "height": GRAPH_SIZE})).unwrap();
    assert_eq!(copy(h.state_mut())["ok"], false);
    h.step();
    assert!(Arc::ptr_eq(&source, &h.state().view2d.shown.as_ref().unwrap().2));
    assert_eq!(copy(h.state_mut())["ok"], true);
    h.state_mut().run("graph.size", json!({"width": GRAPH_SIZE / 2, "height": GRAPH_SIZE * 2})).unwrap();
    h.step();
    h.state_mut().session.cook();
    assert_eq!(copy(h.state_mut())["ok"], false, "the old display buffer still precedes the exact frame");
    h.step();

    let (width, height, full) = h.state().view2d.shown.as_ref().unwrap();
    assert_eq!([*width, *height], [GRAPH_SIZE / 2, GRAPH_SIZE * 2]);
    assert!(!Arc::ptr_eq(&source, full));
    assert!(h.query(By::new().label_contains("Rendering · resized from")).is_none());
    assert!(!h.get_by_label("Copy Image to Clipboard").accesskit_node().is_disabled());
    assert_eq!(copy(h.state_mut())["ok"], true);
}

#[test]
fn select_output_switches_between_the_graph_outputs() {
    use egui_kittest::kittest::NodeT;

    let mut harness = harness(app(true));

    // A single port offers no choice
    assert!(harness.get_by_label("Select output").accesskit_node().is_disabled());
    assert!(view2d::title(harness.state()).ends_with(" - 2D VIEW"));

    let outputs: Vec<u64> = {
        let graph = harness.state().session.graph().unwrap();
        graph.nodes.iter().filter(|node| node.def == "output").map(|node| node.id.0).collect()
    };
    harness.state_mut().run("view.2d", json!({"node": outputs[0]})).unwrap();
    harness.state_mut().session.cook();
    harness.run();
    assert_eq!(view2d::title(harness.state()), "Basecolor - 2D VIEW");

    click(&mut harness, "Select output");
    harness.get_by_label("Roughness (roughness)").click();
    harness.run();

    assert_eq!(harness.state().session.view2d.node.map(|node| node.0), Some(outputs[1]));
    assert_eq!(view2d::title(harness.state()), "Roughness - 2D VIEW");

    harness.state_mut().run("graph.node.port_settings", json!({"id": outputs[0], "visibleIf": "false"})).unwrap();
    harness.state_mut().session.cook();
    harness.run();
    click(&mut harness, "Select output");
    assert!(harness.query_by_label("Basecolor (basecolor)").is_none());
    assert!(harness.query_by_label("Roughness (roughness)").is_some());
}

#[test]
fn the_channel_menu_settles_and_accepts_keyboard_selection() {
    let mut harness = harness(app(true));

    // The icon exposes the active channel as its accessible value
    assert_eq!(harness.get_by_label("Channels shown").value().as_deref(), Some("RGB"));

    harness.get_by_label("Channels shown").hover();

    // Allow for the hover delay before checking the tooltip
    for _ in 0..300 {
        if harness.query_by_label_contains("Channels shown: RGB").is_some() {
            break;
        }

        harness.step();
    }
    assert!(harness.query_by_label_contains("Channels shown: RGB").is_some(), "the tooltip names the shown channel");

    harness.get_by_label("Channels shown").click();
    harness.run();
    harness.key_press(egui::Key::End);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();

    assert_eq!(harness.state().session.view2d.channel, "a");
    assert_eq!(harness.get_by_label("Channels shown").value().as_deref(), Some("Alpha"));
}

/// The bottom bar in reading order as the reference lays it out: tiling, sizing, Fit and 1:1; Zoom out, the zoom field
/// and Zoom in; the zoom lock. Each group sits apart from the next.
#[test]
fn the_zoom_controls_come_in_groups_in_reading_order() {
    let harness = harness(app(false));
    let at = |label: &str| harness.get_by_label(label).rect();
    let controls = [
        at("Toggle repeated tiling on or off"),
        at("Use the physical size to display the image"),
        at("Make the image fit in the view"),
        at("1:1"),
        at("Zoom out"),
        at("Zoom"),
        at("Zoom in"),
        at("Maintain zoom"),
    ];
    for pair in controls.windows(2) {
        assert!(pair[0].max.x <= pair[1].min.x, "{pair:?} are out of reading order");
    }

    let gap = |from: usize| controls[from + 1].min.x - controls[from].max.x;
    let within = gap(2);
    assert!(gap(3) > within, "no rule between the sizing buttons and the zoom: {} against {within}", gap(3));
    assert!(gap(6) > within, "no rule between the zoom and the zoom lock: {} against {within}", gap(6));
}

#[test]
fn the_histogram_panel_selects_a_range_and_changes_how_it_counts() {
    let mut harness = harness(app(true));
    click(&mut harness, "Display Histogram");

    let plot = harness.get_by_label("Histogram plot").rect();
    drag(&mut harness, PointerButton::Primary, plot.left_center() + vec2(plot.width() * 0.25, 0.0), plot.left_center() + vec2(plot.width() * 0.75, 0.0));
    let selection = harness.state().session.view2d.histogram_selection.expect("a drag selects a range");
    assert!((selection[0] - 0.25).abs() < 0.02 && (selection[1] - 0.75).abs() < 0.02, "{selection:?}");

    click(&mut harness, "Sqrt");
    assert!(harness.state().session.view2d.histogram_sqrt);

    harness.get_by_label("Histogram channel").click();
    harness.run();
    harness.get_by_label("Alpha").click();
    harness.run();
    assert_eq!(serde_json::to_value(&harness.state().session.view2d).unwrap()["histogramChannel"], "alpha");

    harness.get_by_label("Histogram bit depth").click();
    harness.run();
    harness.get_by_label("8 bits").click();
    harness.run();
    assert_eq!(harness.state().session.view2d.histogram_bits, 8);

    // A click on the plot clears the selection, and the panel's own button closes it
    harness.get_by_label("Histogram plot").click();
    harness.run();
    assert_eq!(harness.state().session.view2d.histogram_selection, None);

    // The panel header uses the framework's close label
    click(&mut harness, "Close");
    assert!(!harness.state().session.view2d.histogram);
}

#[test]
fn a_gray_image_only_offers_its_luminance() {
    let mut harness = harness(app(false));
    harness.state_mut().run("view.2d", json!({"histogram": true, "histogramChannel": "red"})).unwrap();
    harness.run();

    harness.get_by_label("Histogram channel").click();
    harness.run();

    assert!(harness.query_by_label("Red").is_none());
    assert!(harness.query_all_by_label("Luminance").count() >= 1);
}

#[test]
fn the_checkerboard_toolbar_floats_and_redocks_above_the_image() {
    use egui::accesskit::Role;
    let mut harness = harness(app(false));
    let grip = |h: &Harness<'_, MaterialCraftApp>| h.get_by_role_and_label(Role::Button, "Move 2D view display bar").rect().center();
    let image = |h: &Harness<'_, MaterialCraftApp>| h.get_by_role_and_label(Role::Canvas, "2D view").rect();
    let from = grip(&harness);
    let before = image(&harness);
    super::view3d::drag(&mut harness, PointerButton::Primary, Modifiers::NONE, from, before.center());
    let floated = grip(&harness);
    let canvas = image(&harness);
    assert!(canvas.contains(floated) && canvas.bottom() > before.bottom(), "grip {from:?} -> {floated:?}, canvas {before:?} -> {canvas:?}");
    let checker = harness.get_by_label("Show Checkerboard").rect();
    assert!(checker.y_range().contains(floated.y), "the checkerboard moved with the grip");
    super::view3d::drag(&mut harness, PointerButton::Primary, Modifiers::NONE, floated, canvas.center_top() + vec2(0.0, 3.0));
    assert!(grip(&harness).y < image(&harness).top());
}

/// Save both appearances of a synchronously cooked 2D view for manual inspection.
#[test]
#[ignore = "requires an offscreen GPU; run explicitly with --ignored"]
fn view2d_panel() {
    let directory = std::path::PathBuf::from(std::env::var_os("MC_SNAPSHOT_DIR").expect("set MC_SNAPSHOT_DIR"));
    std::fs::create_dir_all(&directory).unwrap();

    for name in ["light", "dark"] {
        let mut app = app(true);
        if name == "dark" {
            let pro = craft_theme::ThemePair::same(craft_theme::ThemeId::parse("craft.pro").unwrap());
            app.ui.prefs.appearance = materialcraft_ui_egui::state::AppearanceChoice::new(Some(pro), Some(craft_theme::ModeChoice::Dark), None);
        }

        let mut harness = Harness::builder().with_size(vec2(1500.0, 1100.0)).wgpu().build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
            app
        });
        harness.run();

        assert!(harness.query_by_label("2D view").is_some());
        harness.render().expect("render").save(directory.join(format!("view2d-{name}.png"))).unwrap();
        std::fs::write(directory.join(format!("view2d-{name}-accessibility.txt")), format!("{:#?}", harness.root())).unwrap();
    }
}

#[test]
fn the_information_toggle_controls_the_dimensions_line() {
    let mut harness = harness(app(true));
    let dimensions = format!("{GRAPH_SIZE} x {GRAPH_SIZE}");
    assert!(harness.query_by_label_contains(&dimensions).is_none());

    click(&mut harness, "Image Information");
    assert!(harness.query_by_label_contains(&dimensions).is_some());
    click(&mut harness, "Image Information");
    assert!(harness.query_by_label_contains(&dimensions).is_none());
}

#[test]
fn a_2d_screenshot_includes_the_loaded_background() {
    use base64::Engine;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("background.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255])).save(&path).unwrap();
    let mut harness = harness(app(true));
    let context = harness.ctx.clone();

    harness.state_mut().run("view.2d", json!({"background": path, "backgroundMix": 1.0, "checkerboard": true})).unwrap();
    harness.run();

    let screenshot = materialcraft_ui_egui::control::handle(harness.state_mut(), &context, "view.screenshot", &json!({"view": "2d"}));

    assert_eq!(screenshot["ok"], true);
    let bytes = base64::engine::general_purpose::STANDARD.decode(screenshot["result"]["base64"].as_str().unwrap()).unwrap();
    let pixels = image::load_from_memory(&bytes).unwrap().to_rgba8();
    assert!(pixels.pixels().all(|pixel| pixel.0 == [255, 0, 0, 255]));
}

#[test]
fn numbered_output_labels_survive_renaming_and_reopening() {
    use materialcraft_engine::formats::sbs::{read_sbs, write_sbs};

    let mut app = app(false);
    let graph = app.session.graph().unwrap();
    let output = graph.nodes.iter().rfind(|node| node.def == "output").unwrap().id;

    app.run("graph.node.rename", json!({"id":output,"label":"Output 42"})).unwrap();
    let bytes = write_sbs(&app.session.pkg).unwrap();
    let reopened = read_sbs(&bytes, "Outputs", &|_| None).unwrap().pkg;
    let mut session = materialcraft_engine::Session::new(reopened);
    session.graph = app.session.graph;
    let mut app = MaterialCraftApp::headless(session, UiState::default());
    let outputs: Vec<_> = app.session.graph().unwrap().nodes.iter().filter(|node| node.def == "output").map(|node| node.id).collect();

    app.run("view.2d", json!({"node": outputs[1]})).unwrap();
    app.session.cook();
    let mut harness = harness(app);
    click(&mut harness, "Select output");

    assert_eq!(view2d::title(harness.state()), "Output 42 - 2D VIEW");
    assert!(harness.query_by_label("Output 42 (roughness)").is_some());
    assert!(harness.query_by_label("Basecolor (basecolor)").is_some());
}

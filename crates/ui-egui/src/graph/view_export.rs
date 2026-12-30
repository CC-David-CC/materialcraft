//! Row 1's "Export the full graph view at 1:1 resolution" (`ui.graph.exportView`): the material graph's canvas, all
//! of it, as a PNG with one graph unit per pixel and a clear background. The canvas shows the graph a window-sized
//! tile at a time at 1:1, without its grid; each tile is captured over a black and then a white ground, the two
//! captures give each pixel's colour and opacity, and the camera returns to where it was.

use craft_behavior::kurbo::Rect as DocRect;
use craft_ui::runtime::windows::{ScreenshotSlot, WindowHost};

use crate::MaterialCraftApp;
use crate::i18n::tr;
use crate::state::GraphCamera;
use materialcraft_engine::GraphTarget;

/// The frames a tile's camera or ground is shown before its capture: the canvas draws it, then its node faces arrive.
const SETTLE_FRAMES: u8 = 2;

/// The pixels each capture leaves out along the canvas's edges, where the panel's edge and shadow lie over it.
const INSET: usize = 32;

/// The largest window capture a tile takes, in bytes.
const MAX_CAPTURE_BYTES: usize = 512 << 20;

/// Limit the output allocation separately from the two screenshots used to assemble each tile.
const MAX_VIEW_BYTES: usize = 512 << 20;

/// An export under way.
pub(crate) struct ViewExport {
    /// The graph's extent the image covers, in graph units: one pixel each.
    extent: DocRect,
    /// The image's size in pixels, and its RGBA pixels.
    size: [usize; 2],
    pixels: Vec<u8>,
    /// The first frame supplies the canvas size and pixel density for the tile grid.
    tile_count: usize,
    tile: [usize; 2],
    view: egui::Rect,
    viewport: egui::ViewportId,
    pixels_per_point: f32,
    next: usize,
    /// Frames left before the next capture, the capture awaited, and the tile's capture over the black ground while
    /// the white one is taken.
    settle: u8,
    capture: Option<ScreenshotSlot>,
    dark: Option<std::sync::Arc<egui::ColorImage>>,
    /// The camera to return to, the path the image is written to (none in the browser) and the name the browser's
    /// download offers.
    camera: GraphCamera,
    #[cfg(not(target_arch = "wasm32"))]
    path: Option<String>,
    #[cfg(target_arch = "wasm32")]
    name: String,
    /// The package and graph exported, its revision and the node selection at the start: opening another graph, an
    /// edit or another selection stops the export, as its tiles' two captures must show the same scene
    graph: GraphTarget,
    generation: u64,
    revision: u64,
    selection: Vec<materialcraft_engine::core::NodeId>,
}

/// A measured extent is valid only until the next edit or package replacement.
pub(super) fn scene(app: &MaterialCraftApp) -> (GraphTarget, u64) {
    (GraphTarget::active(&app.session), app.session.revision())
}

/// Exports the open material graph's whole view to `path`: now when the canvas has framed it, else once the canvas
/// frames it (a graph an automation request opened in the same pass).
pub(crate) fn request(app: &mut MaterialCraftApp, path: Option<String>) {
    let graph = scene(app);
    if app.graph.extent_graph == Some(graph) {
        start(app, path);
    } else {
        app.graph.export_pending = Some((graph, path));
    }
}

/// Starts an export the canvas waited to frame its graph for, after the pass that framed it.
pub(crate) fn start_pending(app: &mut MaterialCraftApp) {
    let Some((graph, path)) = app.graph.export_pending.take() else { return };
    if graph != scene(app) {
        return app.toast(tr("The graph view export stopped: another graph was opened"), true);
    }

    start(app, path);
}

/// Allocate the 1:1 RGBA image only when the PNG encoder can represent both dimensions.
fn image_buffer([width, height]: [usize; 2]) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || u32::try_from(width).is_err() || u32::try_from(height).is_err() {
        return None;
    }

    let bytes = width.checked_mul(height)?.checked_mul(4)?;
    if bytes > MAX_VIEW_BYTES {
        return None;
    }

    let mut pixels = Vec::new();
    pixels.try_reserve_exact(bytes).ok()?;
    pixels.resize(bytes, 0);
    Some(pixels)
}

/// Stop retaining a capture when no material canvas will advance it.
pub(crate) fn cancel_if_unavailable(app: &mut MaterialCraftApp) {
    if app.graph.view_export.is_none() && app.graph.export_pending.is_none() {
        return;
    }

    let material = app.function_editor.is_none() && !crate::pattern::active(app) && app.session.graph().is_ok_and(|graph| graph.function.is_none());
    let floating = super::view_tabs::is_floating(app, app.view_tabs.active_id());
    if material && (floating || app.ui.dock.is_shown(crate::docking::Panel::Graph)) {
        return;
    }

    cancel(app);
}

/// A pinned view may be saved before navigation succeeds and the export is cancelled.
pub(super) fn saved_camera(app: &MaterialCraftApp) -> GraphCamera {
    app.graph
        .view_export
        .as_ref()
        .filter(|export| export.graph == GraphTarget::active(&app.session) && export.generation == app.session.package_generation())
        .map_or(app.ui.graph_camera, |export| export.camera)
}

/// Restore the outgoing view before its camera is saved for a tab switch.
pub(super) fn cancel(app: &mut MaterialCraftApp) {
    if app.graph.view_export.is_none() && app.graph.export_pending.is_none() {
        return;
    }

    app.ui.graph_camera = saved_camera(app);
    app.graph.export_pending = None;
    app.graph.view_export = None;
    app.toast(tr("The graph view export stopped: the material graph canvas is no longer visible"), true);
}

fn start(app: &mut MaterialCraftApp, path: Option<String>) {
    #[cfg(target_arch = "wasm32")]
    let _ = path;

    let extent = app.graph.extent;
    let graph = scene(app);

    // Only the canvas can measure a freshly opened graph
    if app.graph.extent_graph != Some(graph)
        || app.session.graph().is_err()
        || app.graph.view_export.is_some()
        || extent.area() <= 0.0
        || !app.graph.view.is_positive()
    {
        return app.toast(tr("The open graph has no view to export"), true);
    }

    let size = [extent.width().ceil() as usize, extent.height().ceil() as usize];
    let Some(pixels) = image_buffer(size) else {
        return app.toast(tr("The graph view is too large to export at 1:1"), true);
    };

    app.graph.view_export = Some(ViewExport {
        extent,
        pixels,
        size,
        tile_count: 0,
        tile: [0; 2],
        view: egui::Rect::NOTHING,
        viewport: egui::ViewportId::ROOT,
        pixels_per_point: 0.0,
        next: 0,
        settle: SETTLE_FRAMES,
        capture: None,
        dark: None,
        camera: app.ui.graph_camera,
        #[cfg(not(target_arch = "wasm32"))]
        path,
        #[cfg(target_arch = "wasm32")]
        name: app.session.graph().map(|graph| graph.name.clone()).unwrap_or_default(),
        graph: graph.0,
        generation: app.session.package_generation(),
        revision: graph.1,
        selection: app.session.selection.clone(),
    });
}

/// The share of the running export done, for the status bar.
pub(crate) fn progress(app: &MaterialCraftApp) -> Option<f32> {
    let export = app.graph.view_export.as_ref()?;
    Some(if export.tile_count == 0 { 0.0 } else { export.next as f32 / export.tile_count as f32 })
}

/// The ground the canvas draws while an export captures it, without the grid: black, then white for the same tile.
pub(crate) fn ground(app: &MaterialCraftApp) -> Option<egui::Color32> {
    let export = app.graph.view_export.as_ref()?;
    Some(if export.dark.is_some() { egui::Color32::WHITE } else { egui::Color32::BLACK })
}

/// Advances a running export by one frame: shows the next tile, captures it over both grounds, and saves the image
/// after the last.
pub(crate) fn step(app: &mut MaterialCraftApp, ctx: &egui::Context) {
    let Some(export) = app.graph.view_export.as_mut() else { return };
    ctx.request_repaint();
    let viewport = ctx.viewport_id();
    let pixels_per_point = ctx.pixels_per_point();

    if export.graph != GraphTarget::active(&app.session) || export.generation != app.session.package_generation() {
        // Leave the replacement graph’s camera alone
        app.graph.view_export = None;
        return app.toast(tr("The graph view export stopped: another graph was opened"), true);
    }

    if export.revision != app.session.revision() || export.selection != app.session.selection {
        let camera = export.camera;
        app.graph.view_export = None;
        app.ui.graph_camera = camera;
        return app.toast(tr("The graph view export stopped: the graph changed while it was captured"), true);
    }

    if export.tile_count > 0 && (export.viewport != viewport || export.view != app.graph.view || export.pixels_per_point != pixels_per_point) {
        if export.next == 0 && export.dark.is_none() && export.capture.is_none() {
            // Before the first capture it is safe to recompute tile geometry
            export.tile_count = 0;
            export.settle = SETTLE_FRAMES;
        } else {
            // Reject mixed tile geometry after capture has begun
            let camera = export.camera;
            app.graph.view_export = None;
            app.ui.graph_camera = camera;
            return app.toast(tr("The graph view export stopped: the canvas moved or changed size"), true);
        }
    }

    if export.tile_count == 0 {
        let view = app.graph.view;
        export.view = view;
        export.viewport = viewport;
        export.pixels_per_point = pixels_per_point;
        let [width, height] = export.size;
        let side = |points: f32| ((points * pixels_per_point).floor() as usize).saturating_sub(2 * INSET).max(1);
        let tile = [side(view.width()), side(view.height())];
        export.tile = tile;

        // There are at most as many tiles as pixels in the checked image
        export.tile_count = width.div_ceil(tile[0]) * height.div_ceil(tile[1]);
    }

    // Compute only this tile's origin, even when the canvas shows very few pixels
    let columns = export.size[0].div_ceil(export.tile[0]);
    let x = (export.next % columns) * export.tile[0];
    let y = (export.next / columns) * export.tile[1];

    // The tile's top-left `INSET` pixels in from the canvas's top-left, one graph unit per pixel
    let pan = [export.extent.x0 + x as f64 - INSET as f64, export.extent.y0 + y as f64 - INSET as f64];
    app.ui.graph_camera = GraphCamera { pan, zoom: 1.0 / pixels_per_point, center_anchor: None };

    if export.settle > 0 {
        export.settle -= 1;
        return;
    }

    let Some(capture) = &export.capture else {
        export.capture = Some(WindowHost::of(ctx).screenshot(viewport, MAX_CAPTURE_BYTES));
        return;
    };

    let image = match capture.take() {
        None => return,
        Some(Ok(image)) => image,
        Some(Err(error)) => {
            let camera = export.camera;
            app.graph.view_export = None;
            app.ui.graph_camera = camera;
            return app.toast(format!("{}: {error:?}", tr("Couldn't export the graph view")), true);
        }
    };
    export.capture = None;
    export.settle = SETTLE_FRAMES;
    let Some(dark) = export.dark.take() else {
        export.dark = Some(image);
        return;
    };

    let origin = [(app.graph.view.min.x * pixels_per_point).round() as usize + INSET, (app.graph.view.min.y * pixels_per_point).round() as usize + INSET];
    if !paste(export, &dark, &image, origin, [x, y]) {
        app.ui.graph_camera = export.camera;
        app.graph.view_export = None;
        return app.toast(tr("The graph view export stopped: the graph view changed size"), true);
    }

    drop((dark, image));
    export.next += 1;
    if export.next == export.tile_count {
        finish(app);
    }
}

/// Copies the tile at `at` in the image out of its captures over black and over white, where the canvas starts at
/// `origin`. A pixel of opacity `a` and colour `c` reads `a·c` over black and `a·c + (1 − a)` over white, so the
/// difference gives `a` and the dark capture `c`.
fn paste(export: &mut ViewExport, dark: &egui::ColorImage, light: &egui::ColorImage, origin: [usize; 2], at: [usize; 2]) -> bool {
    let [width, height] = export.size;
    let size = [dark.size[0].min(light.size[0]), dark.size[1].min(light.size[1])];
    let columns = export.tile[0].min(width - at[0]);
    let rows = export.tile[1].min(height - at[1]);
    if size[0].saturating_sub(origin[0]) < columns || size[1].saturating_sub(origin[1]) < rows {
        return false;
    }

    for row in 0..rows {
        let dark_row = (origin[1] + row) * dark.size[0] + origin[0];
        let light_row = (origin[1] + row) * light.size[0] + origin[0];
        let to = ((at[1] + row) * width + at[0]) * 4;
        for column in 0..columns {
            let pixel = unmatte(dark.pixels[dark_row + column].to_array(), light.pixels[light_row + column].to_array());
            export.pixels[to + column * 4..to + column * 4 + 4].copy_from_slice(&pixel);
        }
    }

    true
}

/// The straight RGBA pixel that reads `dark` over black and `light` over white.
fn unmatte(dark: [u8; 4], light: [u8; 4]) -> [u8; 4] {
    let gap = (0..3).map(|channel| i32::from(light[channel]) - i32::from(dark[channel])).sum::<i32>() as f32 / 3.0;
    let alpha = (255.0 - gap).clamp(0.0, 255.0);
    if alpha < 0.5 {
        return [0; 4];
    }

    let colour = |channel: usize| (f32::from(dark[channel]) * 255.0 / alpha).round().min(255.0) as u8;
    [colour(0), colour(1), colour(2), alpha.round() as u8]
}

/// Returns the camera and saves the image: to the path picked before the export, or as a download in the browser.
fn finish(app: &mut MaterialCraftApp) {
    let Some(export) = app.graph.view_export.take() else { return };
    app.ui.graph_camera = export.camera;
    let bytes = match craft_automation::screenshot::encode_png(export.size[0], export.size[1], &export.pixels) {
        Ok(bytes) => bytes,
        Err(error) => return app.toast(format!("{}: {error}", tr("Couldn't export the graph view")), true),
    };

    drop(export.pixels);

    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = &export.path {
        match materialcraft_engine::formats::write_atomic(std::path::Path::new(path), &bytes) {
            Ok(()) => app.toast(format!("{} {path}", tr("Saved")), false),
            Err(error) => app.toast(format!("{}: {error}", tr("Couldn't export the graph view")), true),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let request = save_request(&export.name);
        crate::native_dialogs::save(app, request, bytes, crate::native_dialogs::Then::Download);
    }
}

/// The save dialog of the export: a PNG named after the graph.
pub(crate) fn save_request(name: &str) -> craft_host::PickRequest {
    craft_host::PickRequest::save("export").title(tr("Save Image")).file_name(format!("{name}.png")).filter(tr("Portable Network Graphics"), &["png"])
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_graph_too_large_for_rgba_leaves_the_camera_and_export_available_for_retry() {
        use super::{DocRect, MaterialCraftApp, request};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let camera = app.ui.graph_camera;
        app.graph.extent_graph = Some(super::scene(&app));
        app.graph.view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0));
        let side = f64::from(u32::MAX);
        app.graph.extent = DocRect::new(0.0, 0.0, side, side);

        request(&mut app, None);

        assert!(app.graph.view_export.is_none());
        assert_eq!(app.ui.graph_camera, camera);
        assert_eq!(app.status, super::tr("The graph view is too large to export at 1:1"));

        app.graph.extent = DocRect::new(0.0, 0.0, 320.5, 96.0);
        request(&mut app, None);

        let export = app.graph.view_export.as_ref().expect("smaller graph can export");
        assert_eq!(export.size, [321, 96]);
        assert_eq!(export.pixels.len(), 321 * 96 * 4);
    }

    #[test]
    fn unmatting_recovers_colour_and_opacity() {
        // Opaque, clear, and half-covered red: 128·(1, 0, 0) over black, plus 127 over white
        assert_eq!(super::unmatte([40, 50, 60, 255], [40, 50, 60, 255]), [40, 50, 60, 255]);
        assert_eq!(super::unmatte([0, 0, 0, 255], [255, 255, 255, 255]), [0; 4]);
        assert_eq!(super::unmatte([128, 0, 0, 255], [255, 127, 127, 255]), [255, 0, 0, 128]);
    }

    #[test]
    fn a_view_beyond_the_capture_memory_budget_is_rejected_before_tiling() {
        use super::{DocRect, MaterialCraftApp, request};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let camera = app.ui.graph_camera;
        app.graph.extent_graph = Some(super::scene(&app));
        app.graph.view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0));
        app.graph.extent = DocRect::new(0.0, 0.0, 16_384.0, 8_193.0);

        request(&mut app, None);

        assert!(app.graph.view_export.is_none());
        assert_eq!(app.ui.graph_camera, camera);
        assert_eq!(app.status, super::tr("The graph view is too large to export at 1:1"));
    }

    fn start_capture(path: &std::path::Path) -> (super::MaterialCraftApp, egui::Context) {
        let mut app = super::MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let ctx = egui::Context::default();
        super::MaterialCraftApp::install_headless_runtime(&ctx, None).unwrap();
        app.graph.view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 100.0));
        app.graph.extent = super::DocRect::new(0.0, 0.0, 69.0, 40.0);
        app.graph.extent_graph = Some(super::scene(&app));

        super::request(&mut app, Some(path.display().to_string()));
        (app, ctx)
    }

    fn capture_frame(app: &mut super::MaterialCraftApp, ctx: &egui::Context) -> Option<egui::ScreenshotCallback> {
        let mut output = ctx.run_ui(Default::default(), |ui| super::step(app, ui.ctx()));
        output.textures_delta.clear();
        output.viewport_output.remove(&egui::ViewportId::ROOT)?.commands.into_iter().find_map(|command| match command {
            egui::ViewportCommand::Screenshot(callback) => Some(callback),
            _ => None,
        })
    }

    #[test]
    fn a_detached_canvas_remains_available_for_export() {
        let directory = tempfile::tempdir().unwrap();
        let (mut app, _) = start_capture(&directory.path().join("detached.png"));
        let id = app.view_tabs.active_id();
        assert!(crate::graph::view_tabs::toggle_float(&mut app, id));
        assert!(!app.ui.dock.is_shown(crate::docking::Panel::Graph));

        super::cancel_if_unavailable(&mut app);

        assert!(app.graph.view_export.is_some());
    }

    #[test]
    fn a_detached_canvas_requests_its_own_viewport_for_export() {
        let directory = tempfile::tempdir().unwrap();
        let (mut app, ctx) = start_capture(&directory.path().join("detached.png"));
        let viewport_id = egui::ViewportId::from_hash_of("detached canvas");
        let mut input = egui::RawInput { viewport_id, ..Default::default() };
        input.viewports.insert(viewport_id, egui::ViewportInfo::default());

        let requested = (0..8).find_map(|_| {
            let mut output = ctx.run_ui(input.clone(), |ui| super::step(&mut app, ui.ctx()));
            output.textures_delta.clear();
            output.viewport_output.into_iter().find_map(|(viewport, output)| {
                output.commands.iter().any(|command| matches!(command, egui::ViewportCommand::Screenshot(_))).then_some(viewport)
            })
        });

        assert_eq!(requested, Some(viewport_id));
    }

    #[test]
    fn a_detached_canvas_cancels_export_after_the_first_capture_in_another_window() {
        use std::sync::Arc;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("moved.png");
        let (mut app, ctx) = start_capture(&path);
        let camera = app.ui.graph_camera;
        let callback = (0..8).find_map(|_| capture_frame(&mut app, &ctx)).unwrap();
        let dark = Arc::new(egui::ColorImage::filled([100, 100], egui::Color32::BLACK));
        let first = Arc::downgrade(&dark);
        callback.complete(dark);
        capture_frame(&mut app, &ctx);
        assert!(first.upgrade().is_some());

        let viewport_id = egui::ViewportId::from_hash_of("detached canvas");
        let mut input = egui::RawInput { viewport_id, ..Default::default() };
        input.viewports.insert(viewport_id, egui::ViewportInfo::default());
        let mut output = ctx.run_ui(input, |ui| super::step(&mut app, ui.ctx()));
        output.textures_delta.clear();

        assert!(app.graph.view_export.is_none());
        assert!(first.upgrade().is_none());
        assert_eq!(app.ui.graph_camera, camera);
        assert!(!path.exists());
    }

    #[test]
    fn switching_views_of_one_graph_cancels_the_capture_and_preserves_both_cameras() {
        use crate::graph::view_tabs;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("switched.png");
        let (mut app, ctx) = start_capture(&path);
        let first = app.view_tabs.active_id();
        let camera = app.ui.graph_camera;
        assert!(view_tabs::duplicate_current(&mut app));
        assert!(app.graph.view_export.is_none());
        app.ui.graph_camera.pan = [700.0, -900.0];
        let second_camera = app.ui.graph_camera;
        let second = app.view_tabs.active_id();
        assert!(view_tabs::activate(&mut app, first));
        super::request(&mut app, Some(path.display().to_string()));
        let callback = (0..8).find_map(|_| capture_frame(&mut app, &ctx)).unwrap();
        callback.complete(std::sync::Arc::new(egui::ColorImage::filled([100, 100], egui::Color32::BLACK)));
        capture_frame(&mut app, &ctx);
        assert_ne!(app.ui.graph_camera, camera);

        assert!(view_tabs::activate(&mut app, second));
        capture_frame(&mut app, &ctx);

        assert!(app.graph.view_export.is_none());
        assert_eq!(app.ui.graph_camera, second_camera);
        assert!(view_tabs::activate(&mut app, first));
        assert_eq!(app.ui.graph_camera, camera);
        assert!(!path.exists());
    }

    #[test]
    fn a_capture_stops_when_the_package_is_replaced_at_the_same_index() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("old.png");
        let (mut app, ctx) = start_capture(&path);
        capture_frame(&mut app, &ctx);
        let mut replacement = materialcraft_engine::new_session();
        replacement.graph_mut().unwrap().add_node("uniform", [0.0; 2]);
        materialcraft_engine::file_cmds::replace_package(&mut app.session, replacement.pkg, None);

        capture_frame(&mut app, &ctx);

        assert!(app.graph.view_export.is_none());
        assert!(!path.exists());
    }

    #[test]
    fn hiding_the_canvas_releases_a_capture_and_a_retry_stitches_partial_tiles() {
        use std::sync::Arc;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("view.png");
        let (mut app, ctx) = start_capture(&path);
        let camera = app.ui.graph_camera;
        let callback = (0..8).find_map(|_| capture_frame(&mut app, &ctx)).unwrap();
        let dark = Arc::new(egui::ColorImage::filled([100, 100], egui::Color32::BLACK));
        let first = Arc::downgrade(&dark);
        callback.complete(dark);
        capture_frame(&mut app, &ctx);
        assert!(first.upgrade().is_some());

        app.ui.dock.hovered = Some(crate::docking::Panel::Explorer);
        app.ui.dock.toggle_maximized();

        assert!(!app.ui.dock.is_shown(crate::docking::Panel::Graph));
        app.step(&ctx);

        assert!(first.upgrade().is_none());
        assert!(app.graph.view_export.is_none());
        assert_eq!(app.ui.graph_camera, camera);
        assert!(!path.exists());

        app.ui.dock.focus(crate::docking::Panel::Graph);
        super::request(&mut app, Some(path.display().to_string()));
        let mut captures = Vec::new();
        for _ in 0..64 {
            if app.graph.view_export.is_none() {
                break;
            }

            if let Some(callback) = capture_frame(&mut app, &ctx) {
                let color = if captures.len() < 2 { egui::Color32::RED } else { egui::Color32::BLUE };
                let image = Arc::new(egui::ColorImage::filled([100, 100], color));
                captures.push(Arc::downgrade(&image));
                callback.complete(image);
            }
        }

        assert!(app.graph.view_export.is_none());
        assert_eq!(app.ui.graph_camera, camera);
        assert!(captures.len() > 2 && captures.iter().all(|image| image.upgrade().is_none()));
        let image = materialcraft_engine::formats::decode(&std::fs::read(path).unwrap(), false).unwrap();
        assert_eq!((image.width(), image.height()), (69, 40));
        assert!(image.data()[0] > 0.9);
        assert!(image.data()[image.data().len() - 2] > 0.9);
    }

    #[test]
    fn a_clipped_tile_cannot_silently_replace_a_working_image() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("original.png");
        std::fs::write(&path, b"original").unwrap();
        let (mut app, ctx) = start_capture(&path);
        let mut captures = Vec::new();

        for _ in 0..64 {
            if app.graph.view_export.is_none() {
                break;
            }

            if let Some(callback) = capture_frame(&mut app, &ctx) {
                let image = egui::ColorImage::filled([16, 16], egui::Color32::RED);
                let image = std::sync::Arc::new(image);
                captures.push(std::sync::Arc::downgrade(&image));
                callback.complete(image);
            }
        }

        assert!(app.graph.view_export.is_none());
        assert!(!captures.is_empty() && captures.iter().all(|image| image.upgrade().is_none()));
        assert_eq!(std::fs::read(path).unwrap(), b"original");
    }
}

//! The 3D view's frames: a quick one right away while the camera moves (2×2 rays per pixel at
//! half resolution, less on a slow machine), the full-quality one on a worker thread once the
//! view's size and the camera have rested for [`SETTLE`]; until it lands the last frame stays up,
//! kept in proportion. A full-quality frame the GPU draws within a moving frame's budget needs no
//! such pause: it starts when the gesture ends, and a resize redraws as it goes. Otherwise a
//! content change while a pointer button is held (a slider or colour drag) shows a quick frame
//! first and waits like a camera move; a one-shot change starts the full-quality frame at once.
//! A frame that is no longer wanted is cancelled. The browser has no threads and renders here.
//!
//! The height output raises the mesh for real ([`Scene::with_relief`]), built on a worker thread
//! and cached until its inputs change. A height resident on the GPU is reduced there first, so
//! only the texels the relief samples come back. While the GPU draws the view, the relief is raised
//! on the GPU itself and nothing but its bounds comes back (see `relief_on_device`).
//!
//! In the window a new mesh or environment builds on worker threads too, and the frame on screen
//! stays up until both are there. The lighting of each environment is kept, so switching back
//! shows at once. A headless view and the browser build them in place when a frame needs them.

use std::sync::Arc;
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use egui::{ColorImage, Rect, TextureOptions, vec2};
use materialcraft_engine::{
    View3d,
    core::MaterialChannel,
    eval::NodeOutput,
    geom::{Mesh, view::Background},
    image::{Image, srgb_to_linear},
};
use materialcraft_render::{Lighting, Maps, Scene, Settings, preview::LayerMaps};

#[cfg(not(target_arch = "wasm32"))]
use super::build_job::BuildJob;
use super::frame_change::FrameChange;
#[cfg(not(target_arch = "wasm32"))]
use super::frame_job::FrameJob;
use super::frame_scene::FrameScene;
#[cfg(not(target_arch = "wasm32"))]
use super::relief_job::ReliefJob;
use crate::MaterialCraftApp;

/// Seconds the view's size and the camera rest before the full-quality frame renders.
pub const SETTLE: f64 = 0.15;

/// What a moving frame is drawn with, smallest first: (fraction of the view's pixels along each
/// side, rays per pixel). The first is the bare minimum a slow machine falls back to
const MOVE_LEVELS: [(f32, u32); 4] = [(0.5, 1), (0.5, 4), (0.75, 4), (1.0, 4)];
/// Milliseconds a moving frame may take before it is drawn smaller
const MOVE_BUDGET_MS: f32 = 32.0;
/// UI frames between wheel steps before a quick full-quality frame starts
const WHEEL_PAUSE_FRAMES: f64 = 2.0;

/// Seconds the view rests after its last change before the full-quality frame starts. A frame the
/// GPU draws within a moving frame's budget starts at once, or after a few UI frames between wheel steps
fn rest_pause(quick_full: bool, change: FrameChange, frame_seconds: f32) -> f64 {
    match (quick_full, change) {
        (false, _) => SETTLE,
        (true, FrameChange::Wheel) => (WHEEL_PAUSE_FRAMES * f64::from(frame_seconds)).min(SETTLE),
        (true, _) => 0.0,
    }
}

/// Whether the view's full-quality frame draws on the GPU within a moving frame's budget
#[cfg(not(target_arch = "wasm32"))]
fn quick_full_frame(app: &MaterialCraftApp, ctx: &egui::Context, key: u64) -> bool {
    app.view3d.full_ms.is_some_and(|ms| ms <= MOVE_BUDGET_MS)
        && app.viewport_gpu_available()
        && !app.view3d.material_map_limit
        && app.view3d.gpu.as_ref().is_some_and(|gpu| gpu.can_draw(key, ctx))
        && materialcraft_render::gpu_viewport::GpuViewport::supports(&frame_settings(&super::pinned_material::rendered_view(app), 1, true))
}

#[cfg(target_arch = "wasm32")]
fn quick_full_frame(_app: &MaterialCraftApp, _ctx: &egui::Context, _key: u64) -> bool {
    false
}

/// Rays per pixel times the pixel count, relative to the view: what a level costs
fn move_cost(level: usize) -> f32 {
    let (scale, rays) = MOVE_LEVELS[level.min(MOVE_LEVELS.len() - 1)];
    scale * scale * rays as f32
}

/// The level (an index of [`MOVE_LEVELS`]) for the next moving frame, given the level of the last
/// one and how long it took: lower when over budget, higher when the next level would fit
pub(super) fn next_move_level(level: usize, ms: f32) -> usize {
    let level = level.min(MOVE_LEVELS.len() - 1);
    if ms > MOVE_BUDGET_MS {
        return level.saturating_sub(1);
    }

    if level + 1 < MOVE_LEVELS.len() && ms * move_cost(level + 1) / move_cost(level) < MOVE_BUDGET_MS * 0.9 { level + 1 } else { level }
}

/// The most triangles of the displaced mesh in the browser, which builds it on the UI thread
const BROWSER_RELIEF_TRIANGLES: usize = 120_000;

/// Triangle budget of the view's displaced mesh
fn relief_triangles(view: &View3d) -> usize {
    let triangles = materialcraft_render::relief_triangles(view);
    if cfg!(target_arch = "wasm32") { triangles.min(BROWSER_RELIEF_TRIANGLES) } else { triangles }
}

/// A rendered frame: RGBA8 pixels and how long they took.
pub(super) struct Frame {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    milliseconds: f32,
    scene: FrameScene,
}

/// The view's size in whole points: part of the content key and of `tex_size`.
fn view_size(rect: Rect) -> (u32, u32) {
    (rect.width() as u32, rect.height() as u32)
}

/// Where the last frame goes in `rect`: all of it when it was rendered for this size, otherwise
/// at the view's height and centred. The camera's field of view is vertical, so that is what a
/// new render will show (cropped, or with bars at the sides) while a resize is in progress,
/// instead of a stretched picture.
fn frame_rect(rect: Rect, rendered: Option<(u32, u32)>) -> Rect {
    match rendered {
        Some((width, height)) if height > 0 && (width, height) != view_size(rect) => {
            Rect::from_center_size(rect.center(), vec2(rect.height() * width as f32 / height as f32, rect.height()))
        }
        _ => rect,
    }
}

/// The view renders at a resolution of its own instead of the size it has on screen
fn fixed_resolution(view: &View3d) -> bool {
    !view.effective_resolution().viewport
}

/// Where a frame of the view's own resolution goes in `rect`: as large as fits, centred, with bars
/// around it. A view that renders at its size on screen fills `rect`
pub(super) fn frame_area(view: &View3d, rect: Rect) -> Rect {
    if !fixed_resolution(view) || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return rect;
    }

    fitted_frame_area(rect, frame_pixels(view, rect, 1.0))
}

fn fitted_frame_area(rect: Rect, (width, height): (u32, u32)) -> Rect {
    let (width, height) = (width.max(1) as f32, height.max(1) as f32);
    let scale = (rect.width() / width).min(rect.height() / height);
    Rect::from_center_size(rect.center(), vec2(width * scale, height * scale))
}

/// Where the texture is drawn in `rect`, and so where the camera's picture is on screen
pub(super) fn shown_rect(app: &MaterialCraftApp, rect: Rect) -> Rect {
    let view = shown_view(app);
    if fixed_resolution(view) {
        app.view3d.shown_size().map_or_else(|| frame_area(view, rect), |size| fitted_frame_area(rect, size))
    } else {
        frame_rect(rect, app.view3d.tex_size)
    }
}

/// The pixels of a resting frame of a view that takes `rect` on screen
pub(super) fn frame_pixels(view: &View3d, rect: Rect, pixels_per_point: f32) -> (u32, u32) {
    let side = |pixels: f32| (pixels as u32).clamp(View3d::MIN_RENDER_SIDE, View3d::MAX_RENDER_SIDE);
    let on_screen = [rect.width() * pixels_per_point, rect.height() * pixels_per_point];
    let resolution = view.effective_resolution();
    let scale = resolution.scale as f32 / 100.0;
    let [width, height] = if resolution.viewport { on_screen } else { resolution.size.map(|pixels| pixels as f32) };
    let (width, height) = (width * scale, height * scale);

    // Reduce both sides by the same factor when the longer side reaches the limit
    let limit_scale = (View3d::MAX_RENDER_SIDE as f32 / width.max(height)).min(1.0);
    (side(width * limit_scale), side(height * limit_scale))
}

/// The view without what only the overlays read, so switching a helper on does not render the frame again
fn rendered_part(view: View3d) -> View3d {
    let fresh = View3d::default();
    View3d {
        show_axis: fresh.show_axis,
        show_grid: fresh.show_grid,
        bounding_box: fresh.bounding_box,
        light_helpers: fresh.light_helpers,
        vertex_tangent_space: fresh.vertex_tangent_space,
        show_resolution: fresh.show_resolution,
        scene_stats: fresh.scene_stats,
        fps: fresh.fps,
        render_time: fresh.render_time,
        show_samples: fresh.show_samples,
        ..view
    }
}

fn content_key(app: &MaterialCraftApp, size: (u32, u32), pixels: (u32, u32), relief_shown: Option<u64>) -> (u64, u64) {
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut hasher = DefaultHasher::new();
    (size, pixels, app.session.custom_mesh.as_ref().map(|(name, _)| (name, app.session.custom_mesh_generation)), relief_shown).hash(&mut hasher);
    app.view3d.studio_background.hash(&mut hasher);
    let mut view = rendered_part(super::pinned_material::rendered_view(app));
    let pose = [view.yaw, view.pitch, view.distance, view.target[0], view.target[1], view.target[2]];
    view.yaw = 0.0;
    view.pitch = 0.0;
    view.distance = 1.0;
    view.target = [0.0; 3];
    serde_json::to_string(&view).unwrap_or_default().hash(&mut hasher);
    (super::pinned_material::key(app), app.viewport_gpu_available()).hash(&mut hasher);
    let content = hasher.finish();
    pose.map(f32::to_bits).hash(&mut hasher);
    (hasher.finish(), content)
}

/// Keep the 3D view's texture up to date: a quick frame right away while the camera moves (`wheeled`
/// when a wheel step moved it), the full-quality one once the view's size and the camera have rested
/// (see [`rest_pause`]).
pub(super) fn render(app: &mut MaterialCraftApp, ctx: &egui::Context, rect: Rect, moving: bool, wheeled: bool) {
    if let Some(pin) = &mut app.view3d.pinned {
        pin.update(&app.session);
    }

    let now = ctx.input(|input| input.time);
    let size = view_size(rect);
    let resized = app.view3d.size.is_some_and(|last| last != size);
    if moving || resized {
        app.view3d.changed_at = Some(now);
        app.view3d.change = match (moving, wheeled) {
            (true, true) => FrameChange::Wheel,
            (true, false) => FrameChange::Camera,
            (false, _) => FrameChange::Resize,
        };
    }

    app.view3d.size = Some(size);

    let ready = prepared(app, ctx);
    let Ok(relief_shown) = update_relief(app, ctx) else {
        report_map_error(app);
        return;
    };

    let full_pixels = frame_pixels(&app.session.view3d, rect, ctx.pixels_per_point());
    let (key, content) = content_key(app, size, full_pixels, relief_shown);

    // Keep the last picture while collecting work for the previous view
    if !ready {
        collect(app, ctx, key);
        #[cfg(not(target_arch = "wasm32"))]
        super::gpu_view::GpuView::collect(app, ctx, key, None);
        return;
    }

    // Slow full frames wait for a content drag to rest like a camera move
    // A one-shot content change clears the preceding content-drag pause
    let quick_full = quick_full_frame(app, ctx, key);
    let content_changed = app.view3d.content.replace(content).is_some_and(|last| last != content);
    let dragging_value = ctx.input(|input| input.pointer.any_down());
    if content_changed && dragging_value && !moving && !resized && !quick_full {
        app.view3d.changed_at = Some(now);
        app.view3d.change = FrameChange::Content;
    } else if content_changed && !dragging_value && app.view3d.change == FrameChange::Content {
        app.view3d.changed_at = None;
    }

    collect(app, ctx, key);
    #[cfg(not(target_arch = "wasm32"))]
    super::gpu_view::GpuView::collect(app, ctx, key, moving.then_some(content));
    #[cfg(not(target_arch = "wasm32"))]
    let retry = app.viewport_gpu_available() && {
        // A CPU frame of this view still running reports back first and repaints when it does
        let cpu_busy = app.view3d.job.as_ref().is_some_and(|job| job.key == key);
        let executor = &app.session.blur_executor;
        let reading = || executor.as_ref().is_some_and(|executor| executor.preview_memory().is_some());
        app.view3d.gpu.as_mut().is_some_and(|gpu| {
            gpu.retry_due(key, ctx, &app.session.view3d, moving) || !cpu_busy && gpu.memory_retry_due(key, ctx, &app.session.view3d, moving, reading)
        })
    };
    #[cfg(target_arch = "wasm32")]
    let retry = false;
    if !retry && (app.view3d.key == Some((key, true)) || (moving && app.view3d.key == Some((key, false)))) {
        #[cfg(not(target_arch = "wasm32"))]
        if !moving {
            continue_path(app, ctx, rect, (key, content), size);
        }
        return;
    }

    let pause = rest_pause(quick_full, app.view3d.change, ctx.input(|input| input.predicted_dt));
    let wait = app.view3d.changed_at.map_or(0.0, |changed| pause - (now - changed));

    // Only the GPU draws intermediate frames during resize
    let unshown = app.view3d.key.is_none_or(|(shown, _)| shown != key);
    let quick = moving || unshown && wait > 0.0 && app.view3d.change == FrameChange::Content;
    let resizing = unshown && wait > 0.0 && app.view3d.change == FrameChange::Resize;
    if quick || resizing {
        // Adapt preview resolution to the last moving frame
        let level = app.view3d.move_level.min(MOVE_LEVELS.len() - 1);
        let (scale, rays) = MOVE_LEVELS[level];
        let pixels = moving_pixels(&app.session.view3d, rect, ctx.pixels_per_point(), scale);
        #[cfg(not(target_arch = "wasm32"))]
        if start_gpu(app, ctx, pixels, rays, (key, content), size, false) {
            ctx.request_repaint_after(Duration::from_secs_f64(SETTLE));
            return;
        }

        if quick {
            if let Some(frame) = render_now(app, ctx, pixels, rays, false) {
                app.view3d.move_level = next_move_level(level, frame.milliseconds);
                show_frame(app, ctx, frame, key, false, size);
            }

            ctx.request_repaint_after(Duration::from_secs_f64(SETTLE));
            return;
        }
    }

    if wait > 0.0 {
        // Keep the last frame until motion settles
        ctx.request_repaint_after(Duration::from_secs_f64(wait.min(SETTLE)));
        return;
    }

    if app.view3d.job.as_ref().is_some_and(|job| job.key == key) {
        return;
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let samples = resting_samples(&app.session.view3d);
        if start_gpu(app, ctx, full_pixels, samples, (key, content), size, true) {
            return;
        }
    }
    start_full(app, ctx, rect, key, size);
}

/// Show a finished full-quality frame if it is still the one wanted; drop (and so cancel) one
/// that is not.
fn collect(app: &mut MaterialCraftApp, ctx: &egui::Context, key: u64) {
    let Some(job) = app.view3d.job.take() else { return };
    if job.key != key {
        return;
    }

    match job.rx.try_recv() {
        Ok(Some(frame)) => show_frame(app, ctx, frame, key, true, job.size),
        Ok(None) | Err(TryRecvError::Disconnected) => {}
        Err(TryRecvError::Empty) => app.view3d.job = Some(job),
    }
}

/// The cache key of the current view's plain scene
fn scene_key(app: &MaterialCraftApp) -> String {
    let view = &app.session.view3d;
    match (&*view.scene, &app.session.custom_mesh) {
        ("custom", Some((name, _))) => format!("custom:{name}:{}", app.session.custom_mesh_generation),
        _ => view.scene.clone(),
    }
}

/// What the current view's plain scene is built from: its id and, for `custom`, the loaded mesh
fn scene_source(app: &MaterialCraftApp) -> (String, Option<Arc<Mesh>>) {
    let id = app.session.view3d.scene.clone();
    let mesh = app.session.custom_mesh.as_ref().filter(|_| id == "custom").map(|(_, mesh)| mesh.clone());
    (id, mesh)
}

fn build_scene(id: &str, mesh: Option<Arc<Mesh>>) -> Scene {
    #[cfg(test)]
    tests::built_here();
    match mesh {
        Some(mesh) => Scene::from_shared(mesh),
        None => Scene::builtin(id),
    }
}

fn build_lighting(environment: &str) -> Lighting {
    #[cfg(test)]
    tests::built_here();
    Lighting::new(environment)
}

#[cfg(not(target_arch = "wasm32"))]
fn scene_ready(app: &MaterialCraftApp, scene_key: &str) -> bool {
    app.view3d.scene.as_ref().is_some_and(|(key, _)| key == scene_key)
}

/// The plain scene of the current view and its cache key, building it here when the scene changed.
pub(super) fn base_scene(app: &mut MaterialCraftApp) -> (String, Arc<Scene>) {
    let scene_key = scene_key(app);
    if let Some((key, scene)) = &app.view3d.scene
        && *key == scene_key
    {
        return (scene_key, scene.clone());
    }

    let (id, mesh) = scene_source(app);
    let scene = Arc::new(build_scene(&id, mesh));
    app.view3d.scene = Some((scene_key.clone(), scene.clone()));
    (scene_key, scene)
}

/// The plain scene of the current view: none while a worker builds it ([`prepared`]), built here
/// in a view that builds in place
fn current_base(app: &mut MaterialCraftApp) -> Option<Arc<Scene>> {
    #[cfg(not(target_arch = "wasm32"))]
    if app.view3d.background_builds {
        let ready = scene_ready(app, &scene_key(app));
        return app.view3d.scene.as_ref().filter(|_| ready).map(|(_, scene)| scene.clone());
    }

    Some(base_scene(app).1)
}

/// The lighting of `environment`, kept per environment so switching back does not prefilter it
/// again; built here when no worker built it
fn lighting(app: &mut MaterialCraftApp, environment: &str) -> Arc<Lighting> {
    if let Some(light) = app.view3d.lights.get(environment) {
        return light.clone();
    }

    let light = Arc::new(build_lighting(environment));
    app.view3d.lights.insert(environment.to_owned(), light.clone());
    light
}

/// Drain background work even when the 3D dock no longer paints.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn collect_builds(app: &mut MaterialCraftApp) {
    let pending = app.view3d.job.is_some() || app.view3d.gpu.as_ref().is_some_and(|gpu| gpu.busy());
    if pending && !app.ui.dock.is_shown(crate::docking::Panel::View3d) {
        // Dropping a CPU job requests cancellation and releases any queued frame
        // Keep the last displayed frame for screenshots and the next visible pass
        app.view3d.job = None;
        super::gpu_view::GpuView::collect_hidden(app);
    }
    collect_scene_builds(app);
}

#[cfg(not(target_arch = "wasm32"))]
fn collect_scene_builds(app: &mut MaterialCraftApp) {
    if let Some(job) = app.view3d.scene_job.take() {
        let scene_key = scene_key(app);
        match job.rx.try_recv() {
            // A scene no longer wanted is dropped; the cached one goes only when its successor lands
            Ok(scene) if job.key == scene_key && !scene_ready(app, &scene_key) => app.view3d.scene = Some((job.key, scene)),
            Ok(_) => {}
            Err(TryRecvError::Empty) => app.view3d.scene_job = Some(job),

            // The worker failed: build here as before
            Err(TryRecvError::Disconnected) => {
                base_scene(app);
            }
        }
    }

    if let Some(job) = app.view3d.light_job.take() {
        match job.rx.try_recv() {
            // An environment switched away from meanwhile is kept for switching back
            Ok(light) => {
                app.view3d.lights.entry(job.key).or_insert(light);
            }
            Err(TryRecvError::Empty) => app.view3d.light_job = Some(job),
            Err(TryRecvError::Disconnected) => {
                let environment = super::pinned_material::rendered_view(app).environment;
                lighting(app, &environment);
            }
        }
    }

    collect_relief(app);
}

/// Whether the current view's plain scene and lighting are built. In the window each that is
/// missing builds on a worker thread, one scene and one lighting at a time, while the frame on
/// screen stays up; a headless view builds them in place when a frame needs them.
#[cfg(not(target_arch = "wasm32"))]
fn prepared(app: &mut MaterialCraftApp, ctx: &egui::Context) -> bool {
    if !app.view3d.background_builds {
        return true;
    }

    collect_scene_builds(app);
    let scene_key = scene_key(app);
    let environment = super::pinned_material::rendered_view(app).environment;

    // Dropping a receiver cannot cancel a running build
    if !scene_ready(app, &scene_key) && app.view3d.scene_job.is_none() {
        let (id, mesh) = scene_source(app);
        app.view3d.scene_job = spawn_build(ctx, scene_key.clone(), move || build_scene(&id, mesh));
        if app.view3d.scene_job.is_none() {
            base_scene(app);
        }
    }

    if !app.view3d.lights.contains_key(&environment) && app.view3d.light_job.is_none() {
        let id = environment.clone();
        app.view3d.light_job = spawn_build(ctx, environment.clone(), move || build_lighting(&id));
        if app.view3d.light_job.is_none() {
            lighting(app, &environment);
        }
    }

    scene_ready(app, &scene_key) && app.view3d.lights.contains_key(&environment)
}

/// The browser has no threads: the scene and lighting build in place when a frame needs them.
#[cfg(target_arch = "wasm32")]
fn prepared(_app: &mut MaterialCraftApp, _ctx: &egui::Context) -> bool {
    true
}

/// Build `T` on a worker thread that repaints the view when it is done; `None` when no thread starts
#[cfg(not(target_arch = "wasm32"))]
fn spawn_build<T: Send + Sync + 'static>(ctx: &egui::Context, key: String, build: impl FnOnce() -> T + Send + 'static) -> Option<BuildJob<T>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (repaint, viewport) = (ctx.clone(), ctx.viewport_id());
    let spawned = std::thread::Builder::new().name("materialcraft-view3d-scene".into()).spawn(move || {
        let _ = tx.send(Arc::new(build()));
        repaint.request_repaint_of(viewport);
    });

    match spawned {
        Ok(_) => Some(BuildJob { key, rx }),
        Err(error) => {
            log::warn!("could not start a 3D view scene thread ({error}); building it here");
            None
        }
    }
}

/// What the displaced scene depends on (scene, height output cook, relief settings, normal map); `None` when nothing is raised.
#[cfg(test)]
fn relief_key(app: &MaterialCraftApp, scene_key: &str, maps: &Maps) -> Option<u64> {
    relief_key_for_maps(app, scene_key, maps.height.is_some(), maps.normal.is_some())
}

fn relief_key_for_maps(app: &MaterialCraftApp, scene_key: &str, has_height: bool, has_normal: bool) -> Option<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};

    let view = &super::pinned_material::rendered_view(app);
    let relief = materialcraft_render::relief_of(view)?;
    if !has_height || relief.depth <= 0.0 {
        return None;
    }

    let height_cook = super::pinned_material::height_key(app)?;
    let shaded_by_normal_map = has_normal && view.uses("geometryNormal");
    let [repeats_u, repeats_v] = materialcraft_render::uv_repeats(view);

    let mut hasher = DefaultHasher::new();
    (scene_key, height_cook, shaded_by_normal_map, relief_triangles(view)).hash(&mut hasher);
    for number in [relief.depth, relief.level, repeats_u, repeats_v] {
        number.to_bits().hash(&mut hasher);
    }

    Some(hasher.finish())
}

/// Whether a new relief is raised on the device ([`materialcraft_render::raised_height_on_device`]):
/// while the GPU draws the view and no helper reads the raised mesh on the host. A relief raised
/// there keeps showing when that changes: helpers, CPU frames and a click that met its raised bounds
/// get its host copy from the relief worker ([`start_host_copy`]), and exporting it raises the copy
/// on request ([`Scene::on_host`])
fn relief_on_device(app: &MaterialCraftApp) -> bool {
    !cfg!(target_arch = "wasm32") && app.viewport_gpu_available() && !super::overlays::helpers_shown(app)
}

/// Collect or start relief. A failed height read leaves the existing frame visible.
fn update_relief(app: &mut MaterialCraftApp, ctx: &egui::Context) -> Result<Option<u64>, ()> {
    collect_relief(app);

    if app.view3d.relief_job.is_none() && relief_off(app) {
        release_relief(app);
        return Ok(None);
    }

    let scene_key = scene_key(app);
    let outputs = super::pinned_material::outputs(&app.view3d.pinned, &app.session);
    let height = outputs.iter().find(|(usage, _)| *usage == "height").map(|(_, output)| *output);
    let has_normal = outputs.iter().any(|(usage, _)| *usage == "normal");
    let wanted = relief_key_for_maps(app, &scene_key, height.is_some(), has_normal);

    // The plain scene shows while a different relief builds, so the old mesh can be released
    if app.view3d.displaced.as_ref().is_some_and(|(key, _)| Some(*key) != wanted) {
        app.view3d.displaced = None;
    }

    // The height can disappear while a relief worker is still building the mesh
    if wanted.is_none() && app.view3d.relief_job.is_none() {
        release_relief(app);
        return Ok(None);
    }

    let (Some(wanted), Some(height)) = (wanted, height) else { return Ok(None) };

    // Raise on the host after a failed copy so helpers and CPU frames can recover
    if app.view3d.displaced.as_ref().is_some_and(|(key, scene)| *key == wanted && scene.host_copy_failed()) {
        app.view3d.relief_on_host = Some(wanted);
        app.view3d.displaced = None;

        // Invalidate the failed frame because the host replacement reuses its content key
        app.view3d.key = None;
        app.view3d.path_progress = None;
    }

    if app.view3d.displaced.as_ref().is_some_and(|(key, _)| *key == wanted) {
        // Helpers, CPU frames and a click waiting to select read the raised mesh on the host
        if !relief_on_device(app) || super::navigation::waits_on_current_relief(app) {
            start_host_copy(app, ctx);
        }
        return Ok(Some(wanted));
    }

    // A failed transfer preserves the displayed frame even during relief work
    if height_unreadable(height) {
        return Err(());
    }

    if app.view3d.relief_job.is_none() {
        let height = height.clone();

        // A new mesh's relief starts once its plain scene is built
        let Some(base) = current_base(app) else { return Ok(None) };
        let view = super::pinned_material::rendered_view(app);
        let on_device = relief_on_device(app) && app.view3d.relief_on_host != Some(wanted);
        start_relief(app, ctx, wanted, base, height, has_normal, view, on_device);
    }

    Ok(None)
}

/// Drain finished relief work without starting a replacement, even while the panel is hidden.
fn collect_relief(app: &mut MaterialCraftApp) {
    let Some(job) = app.view3d.relief_job.take() else { return };
    let result = match job.rx.try_recv() {
        Err(TryRecvError::Empty) => {
            // Keep the worker slot until the old build finishes
            app.view3d.relief_job = Some(job);
            return;
        }
        result => result,
    };

    // Only resolve the wanted key once a worker has finished
    let scene_key = scene_key(app);
    let outputs = super::pinned_material::outputs(&app.view3d.pinned, &app.session);
    let has_height = outputs.iter().any(|(usage, _)| *usage == "height");
    let has_normal = outputs.iter().any(|(usage, _)| *usage == "normal");
    let wanted = relief_key_for_maps(app, &scene_key, has_height, has_normal);

    if let Ok(Some(scene)) = result
        && Some(job.key) == wanted
    {
        app.view3d.displaced = Some((job.key, scene));
    }

    if wanted.is_none() {
        release_relief(app);
    } else if app.view3d.displaced.as_ref().is_some_and(|(key, _)| Some(*key) != wanted) {
        app.view3d.displaced = None;
    }
}

fn relief_off(app: &MaterialCraftApp) -> bool {
    materialcraft_render::relief_of(&app.session.view3d).is_none_or(|relief| relief.depth <= 0.0)
}

/// Drop the displaced scene; the plain scene keeps the subdivided mesh only for the next height edit
fn release_relief(app: &mut MaterialCraftApp) {
    app.view3d.displaced = None;
    app.view3d.relief_on_host = None;
    if let Some((_, scene)) = &app.view3d.scene {
        scene.release_relief();
    }
}

/// The height's transfer and any CPU retry have failed, so no relief can be built from it
fn height_unreadable(height: &NodeOutput) -> bool {
    match height {
        NodeOutput::Device(image) => !image.host_pending() && image.ready_host().is_none(),
        _ => height.ready_image().is_none(),
    }
}

/// The height a relief samples. A resident plane without a host copy is reduced on the device to
/// [`materialcraft_render::RELIEF_HEIGHT_SIDE`], so only that much comes back; the full plane is
/// read when the device cannot reduce it or it is already within that side.
fn relief_height(height: &NodeOutput) -> Option<Image> {
    if let NodeOutput::Device(image) = height
        && image.host_pending()
        && let Some(reduced) = image.plane.reduced_gray(materialcraft_render::RELIEF_HEIGHT_SIDE)
    {
        return Some(reduced);
    }

    height.as_image().cloned()
}

/// Read the height and raise the scene by it; `None` when the height cannot be read or nothing
/// moves. `on_device` raises a resident height on the device where it can
fn build_relief(base: &Arc<Scene>, height: NodeOutput, has_normal: bool, view: &View3d, on_device: bool) -> Option<Scene> {
    #[cfg(not(target_arch = "wasm32"))]
    if on_device
        && let NodeOutput::Device(image) = &height
        && let Some(raised) = materialcraft_render::raised_height_on_device(base, image, has_normal, view, relief_triangles(view))
    {
        return Some(raised);
    }

    #[cfg(target_arch = "wasm32")]
    let _ = on_device;

    let image = relief_height(&height);

    // Release the cooked plane before the mesh work
    drop(height);
    materialcraft_render::raised_height(base, &image?, has_normal, view, relief_triangles(view))
}

/// Run `build` on the relief worker; the scene it gives becomes the displaced scene of `key` while that is still wanted
#[cfg(not(target_arch = "wasm32"))]
fn spawn_relief(app: &mut MaterialCraftApp, ctx: &egui::Context, key: u64, build: impl FnOnce() -> Option<Arc<Scene>> + Send + 'static) -> std::io::Result<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (repaint, viewport) = (ctx.clone(), ctx.viewport_id());
    std::thread::Builder::new().name("materialcraft-relief".into()).spawn(move || {
        let _ = tx.send(build());
        repaint.request_repaint_of(viewport);
    })?;

    app.view3d.relief_job = Some(ReliefJob { key, rx });
    Ok(())
}

/// Read the height and build the displaced scene on a worker thread.
#[cfg(not(target_arch = "wasm32"))]
fn start_relief(
    app: &mut MaterialCraftApp,
    ctx: &egui::Context,
    key: u64,
    base: Arc<Scene>,
    height: NodeOutput,
    has_normal: bool,
    view: View3d,
    on_device: bool,
) {
    let (thread_base, thread_height, thread_view) = (base.clone(), height.clone(), view.clone());
    let spawned = spawn_relief(app, ctx, key, move || build_relief(&thread_base, thread_height, has_normal, &thread_view, on_device).map(Arc::new));

    if let Err(error) = spawned {
        log::warn!("could not start a 3D view relief thread ({error}); building it here");
        app.view3d.displaced = build_relief(&base, height, has_normal, &view, on_device).map(|scene| (key, Arc::new(scene)));
    }
}

/// Raise the host copy of a displaced scene raised on the device on the relief worker, never here.
/// It replaces the displaced scene under the same key, so the relief does not flash, and the
/// frame that shows the device scene finds it there too ([`Scene::on_host_if_built`])
#[cfg(not(target_arch = "wasm32"))]
fn start_host_copy(app: &mut MaterialCraftApp, ctx: &egui::Context) {
    if app.view3d.relief_job.is_some() {
        return;
    }

    let Some((key, scene)) = app.view3d.displaced.clone().filter(|(_, scene)| scene.host_copy_pending()) else { return };

    // Reusing the relief worker keeps concurrent mesh builds bounded
    if let Err(error) = spawn_relief(app, ctx, key, move || scene.on_host()) {
        log::warn!("could not start a 3D view relief thread ({error}); the relief stays on the GPU");
    }
}

/// The browser raises no relief on the device
#[cfg(target_arch = "wasm32")]
fn start_host_copy(_app: &mut MaterialCraftApp, _ctx: &egui::Context) {}

/// The browser has no threads: the displaced scene builds here (the page pauses).
#[cfg(target_arch = "wasm32")]
fn start_relief(
    app: &mut MaterialCraftApp,
    _ctx: &egui::Context,
    key: u64,
    base: Arc<Scene>,
    height: NodeOutput,
    has_normal: bool,
    view: View3d,
    on_device: bool,
) {
    app.view3d.displaced = build_relief(&base, height, has_normal, &view, on_device).map(|scene| (key, Arc::new(scene)));
}

/// The geometry to render next: current relief when available, otherwise the base mesh
fn requested_scene(app: &mut MaterialCraftApp) -> Arc<Scene> {
    let (scene_key, base) = base_scene(app);
    let Some((key, displaced)) = &app.view3d.displaced else { return base };
    let outputs = super::pinned_material::outputs(&app.view3d.pinned, &app.session);
    let wanted = relief_key_for_maps(app, &scene_key, outputs.iter().any(|(usage, _)| *usage == "height"), outputs.iter().any(|(usage, _)| *usage == "normal"));

    if Some(*key) == wanted { displaced.clone() } else { base }
}

/// Export and picking follow the uploaded frame while replacement work is pending. Before the
/// first frame they follow the requested scene once its plain scene is built; `None` while a
/// worker still builds it, so it is not built a second time here.
pub(super) fn shown_scene(app: &mut MaterialCraftApp) -> Option<Arc<Scene>> {
    if let Some(frame) = &app.view3d.shown_scene {
        return Some(frame.scene.clone());
    }

    current_base(app)?;
    Some(requested_scene(app))
}

/// The camera and render settings used for the uploaded frame
pub(super) fn shown_view(app: &MaterialCraftApp) -> &View3d {
    app.view3d.shown_scene.as_ref().map_or(&app.session.view3d, |frame| &frame.view)
}

pub(super) fn shown_label(app: &MaterialCraftApp) -> String {
    app.view3d.shown_scene.as_ref().map_or_else(|| super::scene_label(app), |frame| frame.label.clone())
}

/// The scene, lighting and settings of the current view.
fn scene_inputs(app: &mut MaterialCraftApp, supersample: u32, resting: bool) -> Option<(FrameScene, Arc<Lighting>, Settings)> {
    let scene = requested_scene(app);
    let view = super::pinned_material::rendered_view(app);
    let light = lighting(app, &view.environment);

    let mut settings = frame_settings(&view, supersample, resting);
    // Use the canvas behind both CPU and GPU previews. Explicit color and environment
    // backgrounds still belong to the camera, as do the settings used for exports.
    if settings.background == Background::Studio
        && let Some(craft_theme::Rgba([r, g, b, _])) = app.view3d.studio_background
    {
        settings.background = Background::Color;
        settings.background_color = [r, g, b].map(|channel| srgb_to_linear(f32::from(channel) / 255.0));
    }
    settings.materials = materialcraft_render::MeshMaterials::of(&view, &scene.mesh);
    let outputs = super::pinned_material::outputs(&app.view3d.pinned, &app.session);
    let layout = layer_layout(&settings, &outputs);
    app.view3d.material_map_limit = layout.is_none();
    settings.layer_maps = layout.unwrap_or_default();

    // The frame keeps the rays per pixel it renders with: a moving frame takes fewer than the view's resting count
    let view = View3d { samples: settings.supersample, ..view };
    Some((FrameScene { scene, view, label: super::scene_label(app) }, light, settings))
}

pub(super) fn frame_settings(view: &View3d, supersample: u32, resting: bool) -> Settings {
    let mut settings = Settings { supersample, ..Settings::for_view(view) };
    if !resting {
        settings.ao_rays = 0;
    }
    settings
}

// Keep channel order in sync with the GPU viewport bindings
// Displacement uses height separately in update_relief
fn frame_maps(settings: &Settings, outputs: &[(&str, &NodeOutput)]) -> [(&'static str, bool); 10] {
    // Every material reads the same outputs: a channel is uploaded when any of them uses it
    settings.materials.assigned().fold(look_maps(settings, &settings.look, outputs), |maps, look| {
        let more = look_maps(settings, look, outputs);
        std::array::from_fn(|channel| (maps[channel].0, maps[channel].1 || more[channel].1))
    })
}

fn layer_channel(settings: &Settings, base: &[(&str, bool); 10], usage: &str) -> Option<MaterialChannel> {
    if base.iter().any(|(id, _)| *id == usage) {
        return None;
    }
    MaterialChannel::from_id(usage).filter(|&channel| settings.uses_layer(channel))
}

/// Preserve the fixed base layout for resident images. Additional inputs
/// share the same ten slots where the base model leaves them free.
fn layer_layout(settings: &Settings, outputs: &[(&str, &NodeOutput)]) -> Option<LayerMaps> {
    let base = frame_maps(settings, outputs);
    let occupied = base.map(|(id, enabled)| enabled && outputs.iter().any(|(usage, _)| *usage == id));
    let layers = outputs.iter().filter_map(|(usage, _)| layer_channel(settings, &base, usage));
    LayerMaps::pack(occupied, layers)
}

/// The map channels one material's look reads, in the GPU viewport's binding order
fn look_maps(settings: &Settings, look: &materialcraft_render::Look, outputs: &[(&str, &NodeOutput)]) -> [(&'static str, bool); 10] {
    use materialcraft_engine::geom::view::Shader;
    let look = *look;
    let surface = !settings.alpha_view && look.shader != Shader::MeshInfo;
    let lit = surface && look.shader != Shader::Unlit;
    let alpha = settings.alpha_view || (surface && settings.transparency);
    let opacity = alpha && look.opacity_map && outputs.iter().any(|(usage, _)| *usage == "opacity");

    // Only a color image supplies fallback alpha that parallax can shift
    let base_alpha = alpha
        && !opacity
        && look.base_color_map
        && outputs
            .iter()
            .any(|(usage, output)| *usage == "baseColor" && output.image_info().is_some_and(|(_, kind)| kind == materialcraft_engine::image::Kind::Color));
    let shift = look.parallax && settings.relief.depth > 0.0 && (surface || opacity || base_alpha);
    [
        ("baseColor", (surface && look.base_color_map) || base_alpha),
        ("normal", look.normal_map && lit),
        ("roughness", look.roughness_map && lit),
        ("metallic", look.metalness_map && lit),
        ("ambientOcclusion", look.ambient_occlusion_map && lit),
        ("emissive", look.emission_map && surface),
        ("opacity", opacity),
        ("height", shift),
        ("scattering", look.scattering_map && lit),
        ("scatteringColor", look.scattering_color_map && lit),
    ]
}

fn request_host(output: &NodeOutput, ctx: &egui::Context) -> bool {
    if let NodeOutput::Device(image) = output
        && image.host_pending()
    {
        let (ctx, viewport) = (ctx.clone(), ctx.viewport_id());
        image.request_host(move || ctx.request_repaint_of(viewport));
        return !image.host_pending();
    }

    true
}

fn report_map_error(app: &mut MaterialCraftApp) {
    if !app.view3d.map_error {
        app.view3d.map_error = true;
        app.toast(crate::i18n::tr("The 3D view could not read a material image from the GPU"), true);
    }
}

/// The CPU renderer requests host copies without waiting for any GPU queue on the UI thread.
fn inputs(app: &mut MaterialCraftApp, ctx: &egui::Context, supersample: u32, resting: bool) -> Option<(FrameScene, Arc<Lighting>, Maps, Settings)> {
    let (scene, light, settings) = scene_inputs(app, supersample, resting)?;
    let mut outputs = super::pinned_material::outputs(&app.view3d.pinned, &app.session);
    let channels = frame_maps(&settings, &outputs);
    let relief = materialcraft_render::relief_of(&scene.view).is_some_and(|value| value.depth > 0.0);
    if relief && outputs.iter().any(|(usage, output)| *usage == "height" && height_unreadable(output)) {
        report_map_error(app);
        return None;
    }

    // Tessellation already consumed the height during mesh construction
    outputs.retain(|(usage, _)| channels.contains(&(*usage, true)) || layer_channel(&settings, &channels, usage).is_some());

    // Limit simultaneous readbacks to one 4K color plane, or a single larger channel
    const READBACK_BYTES: u64 = 4096 * 4096 * size_of::<[u16; 4]>() as u64;
    let mut pending = 0_u64;
    for (_, output) in &outputs {
        if let NodeOutput::Device(image) = output
            && image.host_pending()
        {
            let bytes = image.plane.bytes().max(1);
            if pending > 0 && pending.saturating_add(bytes) > READBACK_BYTES {
                return None;
            }

            if !request_host(output, ctx) {
                pending = pending.saturating_add(bytes);
            }
        }
    }

    if pending > 0 {
        return None;
    }

    let Some(images) = outputs.into_iter().map(|(usage, output)| Some((usage, output.ready_image()?))).collect::<Option<Vec<_>>>() else {
        report_map_error(app);
        return None;
    };

    app.view3d.map_error = false;
    let maps = Maps::from_usages(images);
    Some((scene, light, maps, settings))
}

#[cfg(not(target_arch = "wasm32"))]
fn start_gpu(
    app: &mut MaterialCraftApp,
    ctx: &egui::Context,
    pixels: (u32, u32),
    samples: u32,
    (key, content): (u64, u64),
    area: (u32, u32),
    full: bool,
) -> bool {
    if !app.viewport_gpu_available() || !app.view3d.gpu.as_ref().is_some_and(|gpu| gpu.can_draw(key, ctx)) {
        return false;
    }

    let Some((mut scene, light, mut settings)) = scene_inputs(app, samples, full) else { return false };
    if app.view3d.material_map_limit || !materialcraft_render::gpu_viewport::GpuViewport::supports(&settings) {
        return false;
    }

    // Each path tracer pass adds at most one batch of rays per pixel; the worker reports the rays summed
    let view = &app.session.view3d;
    let pixels = [pixels.0, pixels.1];
    scene.view.path_tracer = false;
    if full && view.path_tracer && app.view3d.gpu.as_ref().is_some_and(|gpu| gpu.supports_path_size(pixels)) {
        let done = app.view3d.path_progress.filter(|(shown, ..)| *shown == key).map_or(0, |(_, summed, _)| summed);
        settings.path = Some(materialcraft_render::PathPass {
            done,
            target: view.path_samples,
            reflections: if view.ground_reflections { view.reflections_opacity } else { 0.0 },
            roughness: view.reflections_roughness,
        });
        scene.view.path_tracer = true;
    }

    let outputs = super::pinned_material::outputs(&app.view3d.pinned, &app.session);
    let base = frame_maps(&settings, &outputs);
    let maps = std::array::from_fn(|index| {
        let (channel, enabled) = settings.layer_maps.at(index).map_or(base[index], |layer| (layer.id(), true));
        if !enabled {
            return None;
        }

        outputs.iter().find(|(usage, _)| *usage == channel).map(|(_, output)| (*output).clone())
    });
    let executor = app.session.blur_executor.clone();
    let budget = Duration::from_secs_f32(ctx.input(|input| input.predicted_dt));
    let job = super::viewport_job::ViewportJob { key, content, full, area, budget, pixels, scene, light, settings, maps, executor };
    let renders = app.view3d.renders;
    let started = app.view3d.gpu.as_mut().is_some_and(|gpu| gpu.start(ctx, job, renders));
    if started {
        app.view3d.map_error = false;
    }
    started
}

/// While the camera rests on a path tracer frame that has fewer rays than it gathers, start its next pass
#[cfg(not(target_arch = "wasm32"))]
fn continue_path(app: &mut MaterialCraftApp, ctx: &egui::Context, rect: Rect, (key, content): (u64, u64), size: (u32, u32)) {
    let view = &app.session.view3d;
    let shown_path = app.view3d.shown_scene.as_ref().is_some_and(|scene| scene.view.path_tracer);

    // A CPU fallback is complete even though the displayed view still requests path tracing
    if !view.path_tracer || !shown_path || app.view3d.shown.is_some() || app.view3d.gpu.as_ref().is_some_and(|gpu| gpu.busy()) {
        return;
    }

    let done = app.view3d.path_progress.filter(|(shown, ..)| *shown == key).map_or(0, |(_, samples, _)| samples);
    if done >= view.path_samples {
        return;
    }

    let pixels = frame_pixels(view, rect, ctx.pixels_per_point());
    let samples = resting_samples(view);
    if !start_gpu(app, ctx, pixels, samples, (key, content), size, true) && app.view3d.job.as_ref().is_none_or(|job| job.key != key) {
        start_full(app, ctx, rect, key, size);
    }
}

/// The pixels of a frame drawn while the camera moves: `scale` of the view's pixels on screen, in
/// the proportions of the resting frame and never more than it
fn moving_pixels(view: &View3d, rect: Rect, pixels_per_point: f32, scale: f32) -> (u32, u32) {
    let (width, height) = frame_pixels(view, rect, pixels_per_point);
    let area = frame_area(view, rect);
    let on_screen = (area.height() * pixels_per_point).max(1.0);
    let shrink = (on_screen / height as f32).min(1.0) * scale;
    let side = |pixels: u32| ((pixels as f32 * shrink) as u32).clamp(View3d::MIN_RENDER_SIDE, View3d::MAX_RENDER_SIDE);
    (side(width), side(height))
}

/// Render a frame on this thread.
fn render_now(app: &mut MaterialCraftApp, ctx: &egui::Context, (width, height): (u32, u32), supersample: u32, resting: bool) -> Option<Frame> {
    let (mut scene, light, maps, settings) = inputs(app, ctx, supersample, resting)?;

    // A relief raised on the device is drawn on the CPU from its host copy, raised on the relief worker
    if scene.scene.raised_on_device() {
        let Some(host) = scene.scene.on_host_if_built() else {
            start_host_copy(app, ctx);
            return None;
        };

        scene.scene = host;
    }

    let started = crate::now_ms();
    let pixels = materialcraft_render::render(&scene.scene, &maps, &light, &settings, width, height);
    Some(Frame { width, height, pixels, milliseconds: (crate::now_ms() - started) as f32, scene })
}

/// Rays per pixel along each side of the view's resting frame
fn resting_samples(view: &View3d) -> u32 {
    view.samples.clamp(1, View3d::MAX_SAMPLES)
}

/// Start the full-quality frame (the view's samples per pixel, full resolution) on a worker thread.
#[cfg(not(target_arch = "wasm32"))]
fn start_full(app: &mut MaterialCraftApp, ctx: &egui::Context, rect: Rect, key: u64, size: (u32, u32)) {
    let samples = resting_samples(&app.session.view3d);
    let Some((scene, light, maps, settings)) = inputs(app, ctx, samples, true) else { return };
    let (width, height) = frame_pixels(&app.session.view3d, rect, ctx.pixels_per_point());
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel();
    let (stop, repaint, viewport) = (cancel.clone(), ctx.clone(), ctx.viewport_id());
    let spawned = std::thread::Builder::new().name("materialcraft-view3d".into()).spawn(move || {
        let started = crate::now_ms();

        // A relief raised on the device is drawn from its host copy, raised here
        let scene = scene.scene.on_host().map(|host| FrameScene { scene: host, ..scene });
        let rendered = scene.and_then(|scene| {
            let pixels = materialcraft_render::render_cancellable(&scene.scene, &maps, &light, &settings, width, height, &stop)?;
            Some(Frame { width, height, pixels, milliseconds: (crate::now_ms() - started) as f32, scene })
        });
        let _ = tx.send(rendered);
        repaint.request_repaint_of(viewport);
    });

    match spawned {
        Ok(_) => app.view3d.job = Some(FrameJob { key, size, cancel, rx }),
        Err(error) => {
            log::warn!("could not start a 3D view render thread ({error}); rendering here");
            if let Some(frame) = render_now(app, ctx, (width, height), samples, true) {
                show_frame(app, ctx, frame, key, true, size);
            }
        }
    }
}

/// The browser has no threads: the full-quality frame renders here (the page pauses).
#[cfg(target_arch = "wasm32")]
fn start_full(app: &mut MaterialCraftApp, ctx: &egui::Context, rect: Rect, key: u64, size: (u32, u32)) {
    let samples = resting_samples(&app.session.view3d);
    let pixels = frame_pixels(&app.session.view3d, rect, ctx.pixels_per_point());
    if let Some(frame) = render_now(app, ctx, pixels, samples, true) {
        show_frame(app, ctx, frame, key, true, size);
    }
}

/// Upload a frame and remember what it shows.
fn show_frame(app: &mut MaterialCraftApp, ctx: &egui::Context, frame: Frame, key: u64, full: bool, size: (u32, u32)) {
    let state = &mut app.view3d;
    let renderer = state.backend();
    state.path_progress = None;
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(gpu) = &mut state.gpu {
        gpu.hide();
    }
    let image = ColorImage::from_rgba_unmultiplied([frame.width as usize, frame.height as usize], &frame.pixels);
    match &mut state.tex {
        Some(texture) => texture.set(image, TextureOptions::LINEAR),
        None => state.tex = Some(ctx.load_texture("view3d", image, TextureOptions::LINEAR)),
    }

    state.render_ms = frame.milliseconds;
    if full {
        state.full_ms = Some(frame.milliseconds);
    }
    state.renders += 1;
    state.shown = Some((frame.width, frame.height, Arc::new(frame.pixels)));
    state.shown_scene = Some(frame.scene);
    state.key = Some((key, full));
    state.tex_size = Some(size);

    // Repaint the tab title because the dock drew it before this frame chose a renderer
    if state.backend() != renderer {
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod reducing_plane;

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    thread_local! {
        /// Plain scenes and lighting built on this thread
        static BUILT_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    pub(super) fn built_here() {
        BUILT_HERE.with(|built| built.set(built.get() + 1));
    }

    /// Wait for a worker's build and leave it for the next frame to collect, as a finished worker
    /// does; false when nothing builds
    #[cfg(not(target_arch = "wasm32"))]
    fn finish<T>(job: &mut Option<BuildJob<T>>) -> bool {
        let Some(job) = job else { return false };
        let built = job.rx.recv().expect("the build worker stopped");
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(built).unwrap();
        job.rx = rx;
        true
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn draw(app: &mut MaterialCraftApp, ctx: &egui::Context) {
        ctx.begin_pass(egui::RawInput::default());
        render(app, ctx, Rect::from_min_size(pos2(0.0, 0.0), vec2(16.0, 16.0)), false, false);
        ctx.end_pass().textures_delta.clear();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_new_mesh_or_environment_builds_on_a_worker_and_each_lighting_is_kept() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.view3d.background_builds = true;
        app.session.view3d.displacement = false;
        app.session.view3d.samples = 1;
        let ctx = egui::Context::default();
        let built_before = BUILT_HERE.with(std::cell::Cell::get);
        let mut lighting_builds = 0;
        let mut built = |app: &mut MaterialCraftApp| {
            finish(&mut app.view3d.scene_job);
            lighting_builds += usize::from(finish(&mut app.view3d.light_job));
        };

        // The frame on screen stays up while the first scene and lighting build
        app.view3d.key = Some((1, true));
        draw(&mut app, &ctx);
        assert!(app.view3d.scene_job.is_some() && app.view3d.light_job.is_some() && app.view3d.busy());
        assert_eq!(app.view3d.key, Some((1, true)), "the frame on screen was replaced before its scene was built");
        assert!(shown_scene(&mut app).is_none(), "picking before the first frame built the scene here");
        built(&mut app);
        draw(&mut app, &ctx);
        assert!(app.view3d.job.is_some(), "the built view did not start its frame");
        let studio = app.view3d.lights.get("studio").unwrap().clone();

        // A → B: only the lighting builds, and the frame of the view as it was is cancelled
        app.session.view3d.environment = "overcast".into();
        draw(&mut app, &ctx);
        assert!(app.view3d.scene_job.is_none() && app.view3d.light_job.is_some());
        assert!(app.view3d.job.is_none(), "the frame of the previous environment kept rendering");
        built(&mut app);
        draw(&mut app, &ctx);

        // B → A: the kept lighting starts the frame at once
        app.session.view3d.environment = "studio".into();
        draw(&mut app, &ctx);
        assert!(app.view3d.light_job.is_none() && app.view3d.job.is_some(), "switching back waited for a build");
        assert!(Arc::ptr_eq(app.view3d.lights.get("studio").unwrap(), &studio));

        // A new mesh builds while the previous one stays cached
        app.session.view3d.scene = "torus".into();
        draw(&mut app, &ctx);
        assert!(app.view3d.scene_job.as_ref().is_some_and(|job| job.key == "torus") && app.view3d.light_job.is_none());
        assert!(app.view3d.scene.as_ref().is_some_and(|(key, _)| key != "torus"));
        built(&mut app);
        draw(&mut app, &ctx);
        assert!(app.view3d.scene.as_ref().is_some_and(|(key, _)| key == "torus"));

        assert_eq!(lighting_builds, 2, "switching A → B → A prefiltered the environment again");
        assert_eq!(BUILT_HERE.with(std::cell::Cell::get), built_before, "render built a scene or lighting on the calling thread");
    }

    #[test]
    fn studio_follows_the_canvas_without_overriding_camera_backgrounds() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let canvas = craft_theme::Rgba::rgb(25, 40, 56);
        app.view3d.studio_background = Some(canvas);
        app.session.view3d.background = Background::Studio;
        let (frame, _, settings) = scene_inputs(&mut app, 1, true).unwrap();
        assert_eq!(frame.view.background, Background::Studio);
        assert_eq!(settings.background, Background::Color);
        let [r, g, b, _] = canvas.0;
        let displayed = settings.background_color.map(|v| (materialcraft_engine::image::linear_to_srgb(v) * 255.0).round() as u8);
        assert_eq!(displayed, [r, g, b]);

        for background in [Background::Environment, Background::Color] {
            app.session.view3d.background = background;
            let (_, _, settings) = scene_inputs(&mut app, 1, false).unwrap();
            assert_eq!(settings.background, background);
            assert_eq!(settings.background_color, app.session.view3d.background_color);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_frame_after_a_switch_equals_the_frame_built_in_place() {
        let switched = |background: bool| {
            let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
            app.view3d.background_builds = background;
            app.session.view3d.displacement = false;
            let ctx = egui::Context::default();
            for step in 0..2 {
                if step == 1 {
                    app.session
                        .load_mesh_bytes("quad.obj", b"v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nf 1/1 2/2 3/3\nf 1/1 3/3 4/4\n")
                        .unwrap();
                    app.session.view3d.environment = "overcast".into();
                }
                draw(&mut app, &ctx);
                finish(&mut app.view3d.scene_job);
                finish(&mut app.view3d.light_job);
                draw(&mut app, &ctx);
            }

            render_now(&mut app, &ctx, (16, 16), 1, true).unwrap().pixels
        };

        assert!(switched(true) == switched(false), "the frame after a switch differs from the one built in place");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn scene_and_lighting_jobs_finish_while_the_view_is_hidden() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.view3d.background_builds = true;
        app.session.view3d.displacement = false;
        let ctx = egui::Context::default();

        draw(&mut app, &ctx);
        assert!(finish(&mut app.view3d.scene_job));
        assert!(finish(&mut app.view3d.light_job));

        ctx.begin_pass(egui::RawInput::default());
        app.step(&ctx);
        ctx.end_pass().textures_delta.clear();

        assert!(!app.view3d.busy(), "completed builds are still reported as busy");
        assert!(app.view3d.scene.is_some());
        assert!(app.view3d.lights.contains_key(&app.session.view3d.environment));
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn hidden_relief_app() -> (MaterialCraftApp, u64) {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        app.session.view3d.displacement = true;
        app.session.graph_mut().unwrap().size = [4; 2];
        app.session.cook();
        let (scene_key, _) = base_scene(&mut app);
        let key = relief_key(&app, &scene_key, &Maps::from_usages(app.session.material_maps())).unwrap();
        (app, key)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn step_hidden(app: &mut MaterialCraftApp, ctx: &egui::Context) {
        ctx.begin_pass(egui::RawInput::default());
        app.step(ctx);
        ctx.end_pass().textures_delta.clear();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn hiding_the_3d_view_cancels_its_cpu_job_but_keeps_the_displayed_frame() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let ctx = egui::Context::default();
        let shown = Arc::new(vec![5; 4]);
        app.view3d.shown = Some((1, 1, Arc::clone(&shown)));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        app.view3d.job = Some(FrameJob { key: 1, size: (1, 1), cancel: Arc::clone(&cancel), rx });
        collect_builds(&mut app);
        assert!(!cancel.load(Ordering::Relaxed), "a visible view should collect its frame when it draws");

        let scene = FrameScene { scene: Arc::new(Scene::builtin("plane")), view: View3d::default(), label: "Plane".into() };
        let queued = Arc::downgrade(&scene.scene);
        tx.send(Some(Frame { width: 1, height: 1, pixels: vec![7; 4], milliseconds: 0.0, scene })).unwrap();
        app.ui.dock.close(crate::docking::Panel::View3d);
        step_hidden(&mut app, &ctx);

        assert!(cancel.load(Ordering::Relaxed));
        assert!(queued.upgrade().is_none());
        assert!(!app.view3d.busy());
        assert!(Arc::ptr_eq(&shown, &app.view3d.read_frame().unwrap().unwrap().2));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn wanted_relief_finishes_while_the_view_is_hidden() {
        let (mut app, key) = hidden_relief_app();
        let ctx = egui::Context::default();
        let (sender, receiver) = std::sync::mpsc::channel();
        app.view3d.relief_job = Some(ReliefJob { key, rx: receiver });
        let scene = Arc::new(Scene::builtin("plane"));

        step_hidden(&mut app, &ctx);
        assert!(app.view3d.busy(), "pending work was lost");
        sender.send(Some(scene.clone())).unwrap();
        step_hidden(&mut app, &ctx);

        assert!(!app.view3d.busy(), "completed relief still counts as busy");
        assert!(app.view3d.displaced.as_ref().is_some_and(|(wanted, built)| *wanted == key && Arc::ptr_eq(built, &scene)));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn stale_relief_is_released_while_the_view_is_hidden() {
        let (mut app, key) = hidden_relief_app();
        let ctx = egui::Context::default();
        let (sender, receiver) = std::sync::mpsc::channel();
        app.view3d.relief_job = Some(ReliefJob { key, rx: receiver });
        let scene = Arc::new(Scene::builtin("sphere"));
        let scene_weak = Arc::downgrade(&scene);
        let vertex_bytes = scene.mesh.positions.capacity() * std::mem::size_of::<materialcraft_engine::geom::glam::Vec3>();
        app.session.view3d.height_scale += 0.001;

        sender.send(Some(scene)).unwrap();
        step_hidden(&mut app, &ctx);

        let retained = scene_weak.upgrade().is_some();
        eprintln!("stale scene position capacity: {vertex_bytes} bytes; retained after hidden step: {}", if retained { vertex_bytes } else { 0 });
        assert!(!retained, "the completed stale scene is still owned");
        assert!(!app.view3d.busy(), "the hidden view started more work");
        assert!(app.view3d.displaced.is_none());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn disabled_relief_releases_its_cache_when_the_hidden_worker_finishes() {
        let (mut app, key) = hidden_relief_app();
        let (_, base) = base_scene(&mut app);
        let view = super::super::pinned_material::rendered_view(&app);
        let height = Image::gray(4, 4, |_, _| 0.75);
        let scene = Arc::new(materialcraft_render::raised_height(&base, &height, false, &view, relief_triangles(&view)).unwrap());
        let scene_weak = Arc::downgrade(&scene);
        let (sender, receiver) = std::sync::mpsc::channel();
        app.view3d.relief_job = Some(ReliefJob { key, rx: receiver });
        app.session.view3d.displacement = false;
        let ctx = egui::Context::default();

        step_hidden(&mut app, &ctx);
        assert!(app.view3d.busy() && base.keeps_relief());
        sender.send(Some(scene)).unwrap();
        step_hidden(&mut app, &ctx);

        assert!(!app.view3d.busy());
        assert!(scene_weak.upgrade().is_none());
        assert!(!base.keeps_relief(), "the hidden view kept the disabled relief topology");
        assert!(app.view3d.displaced.is_none());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_content_change_on_the_cpu_renderer_waits_for_the_full_frame_only_while_a_value_is_dragged() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.session.view3d.displacement = false;
        app.session.view3d.samples = 1;
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(16.0, 16.0));
        let render_at = |app: &mut MaterialCraftApp, time: f64, events: Vec<egui::Event>| {
            ctx.begin_pass(egui::RawInput { time: Some(time), events, ..Default::default() });
            render(app, &ctx, rect, false, false);
            ctx.end_pass().textures_delta.clear();
        };
        render_at(&mut app, 0.0, Vec::new());

        // A one-shot edit starts the full frame at once
        let before = app.view3d.job.as_ref().map(|job| job.key);
        app.session.view3d.exposure += 1.0;
        render_at(&mut app, 1.0, Vec::new());
        assert!(app.view3d.job.as_ref().is_some_and(|job| Some(job.key) != before), "a one-shot edit waited for the full frame");

        // An edit while the pointer holds a slider shows a quick frame and waits until the drag rests
        let press = egui::Event::PointerButton { pos: pos2(8.0, 8.0), button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
        app.session.view3d.exposure += 1.0;
        render_at(&mut app, 2.0, vec![press]);
        let quick = app.view3d.key;
        assert!(quick.is_some_and(|(_, full)| !full), "the drag showed no quick frame");
        assert!(app.view3d.job.is_none(), "a full frame started while the drag may still continue");

        render_at(&mut app, 2.0 + SETTLE / 2.0, Vec::new());
        assert!(app.view3d.job.is_none(), "the full frame started before the view rested");

        render_at(&mut app, 2.0 + SETTLE * 2.0, Vec::new());
        assert!(app.view3d.job.as_ref().is_some_and(|job| quick.is_some_and(|(key, _)| key == job.key)), "the full frame did not follow the pause");

        // A cook result after release must ignore the old drag pause
        app.session.view3d.exposure += 1.0;
        render_at(&mut app, 3.0, Vec::new());
        let release =
            egui::Event::PointerButton { pos: pos2(8.0, 8.0), button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE };
        render_at(&mut app, 3.0 + SETTLE / 4.0, vec![release]);
        assert!(app.view3d.job.is_none(), "the drag's full frame started before the view rested");
        app.session.view3d.exposure += 1.0;
        render_at(&mut app, 3.0 + SETTLE / 2.0, Vec::new());
        assert!(app.view3d.job.is_some(), "a one-shot change after the release waited out the drag's pause");
    }

    #[test]
    fn a_quick_device_frame_starts_on_release_and_pauses_only_briefly_between_wheel_steps() {
        let frame = 1.0 / 60.0;
        assert_eq!(rest_pause(true, FrameChange::Camera, frame), 0.0, "a released gesture waited");
        assert_eq!(rest_pause(true, FrameChange::Resize, frame), 0.0, "a finished resize waited");
        let wheel = rest_pause(true, FrameChange::Wheel, frame);
        assert!(wheel > f64::from(frame) && wheel < SETTLE, "wheel steps pause {wheel} s");
        assert_eq!(rest_pause(false, FrameChange::Camera, frame), SETTLE, "a slow or CPU full frame lost its pause");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_partial_path_frame_can_fall_back_after_losing_gpu_progress() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.session.view3d.path_tracer = true;
        app.session.view3d.displacement = false;
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(16.0, 16.0));
        let size = view_size(rect);
        let key = content_key(&app, size, frame_pixels(&app.session.view3d, rect, ctx.pixels_per_point()), None).0;
        let (scene, _, _) = scene_inputs(&mut app, 1, true).unwrap();

        // A failed GPU pass can leave its prior path frame visible after clearing the sample count
        app.view3d.shown_scene = Some(scene);
        app.view3d.key = Some((key, true));
        render(&mut app, &ctx, rect, false, false);

        assert!(app.view3d.job.is_some(), "the partial frame must still qualify for CPU fallback");
    }

    #[test]
    fn an_unreadable_assigned_map_prevents_an_incomplete_cpu_frame() {
        use crate::lost_plane::LostPlane;
        use materialcraft_engine::{core::OutputFormat, image::Kind, nodes::atomic::MaterialImage};

        for height in [false, true] {
            let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
            app.session.view3d.displacement = true;
            app.session.graph_mut().unwrap().size = [4; 2];
            app.session.cook();
            let ctx = egui::Context::default();
            assert!(inputs(&mut app, &ctx, 1, true).is_some());
            let outputs = app.session.material_outputs();
            let target = if height { outputs.iter().find(|(usage, _)| *usage == "height").unwrap().1 } else { outputs[0].1 };
            let (node, port) = app
                .session
                .cooked
                .nodes
                .iter()
                .find_map(|(id, result)| result.outputs.iter().position(|output| std::ptr::eq(output, target)).map(|port| (*id, port)))
                .unwrap();
            let image = Arc::new(MaterialImage::new([16; 2], Kind::Color, OutputFormat::F32, Arc::new(LostPlane), || None));
            assert!(image.host().is_none());
            Arc::make_mut(&mut app.session.cooked.nodes.get_mut(&node).unwrap().outputs)[port] = NodeOutput::Device(image);
            if height {
                assert_eq!(update_relief(&mut app, &ctx), Err(()));
                app.view3d.key = Some((0, true));
                render(&mut app, &ctx, Rect::from_min_size(pos2(0.0, 0.0), vec2(64.0, 64.0)), true, false);
                assert!(app.view3d.map_error, "the frame dispatcher must report the failed relief input");
                assert_eq!(app.view3d.key, Some((0, true)), "the earlier frame must stay visible");
            }
            assert!(inputs(&mut app, &ctx, 1, true).is_none());
            assert!(app.view3d.map_error);
            if !height {
                continue;
            }

            app.session.view3d.displacement = false;
            app.session.view3d.wireframe = true;
            assert!(inputs(&mut app, &ctx, 1, true).is_some());
            assert!(!app.view3d.map_error);
            app.session.view3d.displacement = true;
            app.session.view3d.technique = materialcraft_engine::geom::view::HeightTechnique::Parallax;
            app.session.view3d.height_scale = 0.0;
            assert!(inputs(&mut app, &ctx, 1, true).is_some());
            app.session.view3d.height_scale = 0.04;
            assert!(inputs(&mut app, &ctx, 1, true).is_none());
        }
    }

    /// A resident height larger than the relief's side raises it from its device reduction without
    /// a full read; one within the side is read once at full size, as the host path samples it
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_resident_height_raises_the_relief_from_its_device_reduction() {
        use super::reducing_plane::ReducingPlane;
        use materialcraft_engine::{core::OutputFormat, image::Kind, nodes::atomic::MaterialImage};
        use std::sync::atomic::{AtomicUsize, Ordering};

        for ([width, height], full_reads) in [([1024, 2048], 0), ([256, 256], 1)] {
            let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
            app.session.view3d.displacement = true;
            app.session.graph_mut().unwrap().size = [4; 2];
            app.session.cook();
            let full = Image::gray(width, height, |x, y| ((x * 7 + y * 13) % 101) as f32 / 100.0);
            let plane = Arc::new(ReducingPlane { full: full.clone(), downloads: AtomicUsize::new(0) });
            let image = Arc::new(MaterialImage::new([width, height], Kind::Gray, OutputFormat::F32, plane.clone(), || None));
            let outputs = app.session.material_outputs();
            let target = outputs.iter().find(|(usage, _)| *usage == "height").unwrap().1;
            let (node, port) = app
                .session
                .cooked
                .nodes
                .iter()
                .find_map(|(id, result)| result.outputs.iter().position(|output| std::ptr::eq(output, target)).map(|port| (*id, port)))
                .unwrap();
            Arc::make_mut(&mut app.session.cooked.nodes.get_mut(&node).unwrap().outputs)[port] = NodeOutput::Device(image.clone());
            let ctx = egui::Context::default();

            assert_eq!(update_relief(&mut app, &ctx), Ok(None));
            let job = app.view3d.relief_job.take().expect("the relief waited for a host copy of the height");
            let raised = job.rx.recv().unwrap().expect("the height did not raise the mesh");

            let case = format!("{width}×{height}");
            assert_eq!(plane.downloads.load(Ordering::Relaxed), full_reads, "{case}: full height plane reads");
            assert!(full_reads > 0 || image.ready_host().is_none(), "{case}: the reduction kept a host copy of the full plane");
            let (_, base) = base_scene(&mut app);
            let view = super::super::pinned_material::rendered_view(&app);
            let has_normal = app.session.material_outputs().iter().any(|(usage, _)| *usage == "normal");
            let expected = materialcraft_render::raised_height(&base, &full, has_normal, &view, relief_triangles(&view)).unwrap();
            assert_eq!(raised.mesh.positions, expected.mesh.positions, "{case}: the relief differs from the one the full plane raises");

            // The CPU frame samples the raised mesh, so tessellation does not need the full height again
            app.view3d.displaced = Some((job.key, raised));
            assert!(render_now(&mut app, &ctx, (16, 16), 1, true).is_some(), "{case}: the CPU frame waited for an unused height transfer");
            assert_eq!(plane.downloads.load(Ordering::Relaxed), full_reads, "{case}: the CPU frame read the full height");
        }
    }

    #[test]
    fn turning_the_relief_off_releases_the_kept_relief_mesh() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        app.session.view3d.displacement = true;
        app.session.graph_mut().unwrap().size = [4; 2];
        app.session.cook();
        let (_, base) = base_scene(&mut app);
        let view = super::super::pinned_material::rendered_view(&app);
        let height = Image::gray(64, 64, |x, y| ((x * 7 + y * 13) % 101) as f32 / 100.0);
        materialcraft_render::raised_height(&base, &height, false, &view, relief_triangles(&view)).unwrap();
        assert!(base.keeps_relief());

        app.session.view3d.displacement = false;
        assert_eq!(update_relief(&mut app, &egui::Context::default()), Ok(None));

        assert!(!base.keeps_relief(), "the plain scene kept the subdivided mesh with the relief off");

        // Turned off while the worker runs: the call that collects the worker releases it
        app.session.view3d.displacement = true;
        materialcraft_render::raised_height(&base, &height, false, &view, relief_triangles(&view)).unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        app.view3d.relief_job = Some(ReliefJob { key: 0, rx: receiver });
        app.session.view3d.displacement = false;
        assert_eq!(update_relief(&mut app, &egui::Context::default()), Ok(None));
        assert!(app.view3d.relief_job.is_some(), "the running worker was dropped");
        sender.send(Some(Arc::new(Scene::builtin("sphere")))).unwrap();
        assert_eq!(update_relief(&mut app, &egui::Context::default()), Ok(None));

        assert!(app.view3d.relief_job.is_none() && !base.keeps_relief(), "collecting the worker kept the subdivided mesh with the relief off");
    }

    #[test]
    fn removing_the_height_output_releases_the_kept_relief() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        app.session.view3d.displacement = true;
        app.session.graph_mut().unwrap().size = [4; 2];
        app.session.cook();
        let (_, base) = base_scene(&mut app);
        let view = super::super::pinned_material::rendered_view(&app);
        let height = Image::gray(64, 64, |x, y| ((x * 7 + y * 13) % 101) as f32 / 100.0);
        materialcraft_render::raised_height(&base, &height, false, &view, relief_triangles(&view)).unwrap();
        assert!(base.keeps_relief());
        assert!(app.session.material_outputs().iter().any(|(usage, _)| *usage == "height"));

        app.run("view.3d.clear", serde_json::json!({})).unwrap();
        assert!(!app.session.material_outputs().iter().any(|(usage, _)| *usage == "height"));
        assert_eq!(update_relief(&mut app, &egui::Context::default()), Ok(None));

        assert!(!base.keeps_relief(), "a view without a height output retained its subdivided mesh");
    }

    #[test]
    fn the_layer_layout_reserves_base_maps_and_refuses_overflow_without_losing_inputs() {
        use materialcraft_engine::image::Kind;
        let mut view = View3d::default();
        let image = NodeOutput::Image(Image::filled(1, 1, Kind::Color, [0.5; 4]));
        let outputs = ["baseColor", "normal", "coatColor", "coatNormal", "sheenColor", "specular", "coatOpacity"].map(|channel| (channel, &image));
        assert!(layer_layout(&Settings::for_view(&view), &outputs).is_none());
        view.disabled.insert("coatNormal".into());
        let layout = layer_layout(&Settings::for_view(&view), &outputs).unwrap();
        assert!(layout.at(0).is_none() && layout.at(1).is_none());
        let mapped = (0..10).filter_map(|slot| layout.at(slot)).collect::<Vec<_>>();
        assert!(mapped.contains(&MaterialChannel::CoatColor));
        assert!(mapped.contains(&MaterialChannel::CoatOpacity));
        assert!(mapped.contains(&MaterialChannel::SheenColor));
        assert!(!mapped.contains(&MaterialChannel::Specular));
        view.alpha_view = true;
        let layout = layer_layout(&Settings::for_view(&view), &outputs).unwrap();
        assert!((0..10).all(|slot| layout.at(slot).is_none()));
    }

    #[test]
    fn alpha_only_view_uses_height_only_when_sampling_an_alpha_channel() {
        use materialcraft_engine::{geom::view::HeightTechnique, image::Kind};
        let view = View3d { alpha_view: true, displacement: true, technique: HeightTechnique::Parallax, height_scale: 0.1, ..Default::default() };
        let settings = Settings::for_view(&view);
        let gray = NodeOutput::Image(Image::filled(1, 1, Kind::Gray, [0.5; 4]));
        let color = NodeOutput::Image(Image::filled(1, 1, Kind::Color, [0.5; 4]));
        let selected = |base: &NodeOutput| frame_maps(&settings, &[("baseColor", base), ("height", &gray)]);
        assert!(selected(&gray).iter().all(|(_, used)| !used));
        assert!(selected(&color).contains(&("baseColor", true)));
        assert!(selected(&color).contains(&("height", true)));
    }

    #[test]
    fn reloading_a_custom_mesh_with_the_same_name_invalidates_scene_and_frame() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        let first_mesh = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
        let second_mesh = b"v 0 0 0\nv 2 0 0\nv 0 1 0\nf 1 2 3\n";
        let size = (64, 48);

        app.session.load_mesh_bytes("same.obj", first_mesh).unwrap();
        let (first_scene_key, first_scene) = base_scene(&mut app);
        let first_scene_weak = Arc::downgrade(&first_scene);
        let first_frame_key = content_key(&app, size, size, None);
        app.session.load_mesh_bytes("same.obj", second_mesh).unwrap();
        let (second_scene_key, second_scene) = base_scene(&mut app);
        let second_frame_key = content_key(&app, size, size, None);

        assert_ne!(first_scene_key, second_scene_key);
        assert_ne!(first_frame_key, second_frame_key);
        assert!(!Arc::ptr_eq(&first_scene, &second_scene));
        assert_ne!(first_scene.mesh.positions, second_scene.mesh.positions);
        drop(first_scene);
        assert!(first_scene_weak.upgrade().is_none());
    }

    #[test]
    fn default_preview_skips_relief_until_enabled_and_restores_a_saved_choice() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        app.session.graph_mut().unwrap().size = [4; 2];
        app.session.cook();
        let (scene, _) = base_scene(&mut app);
        let relief = |app: &MaterialCraftApp| relief_key(app, &scene, &Maps::from_usages(app.session.material_maps()));
        assert!(relief(&app).is_none());
        app.run("view.3d", serde_json::json!({"displacement": true})).unwrap();
        app.apply_prefs();
        assert!(relief(&app).is_some());
        app.run("view.3d.saveDefault", serde_json::json!({})).unwrap();
        let mut reopened = MaterialCraftApp::headless(materialcraft_engine::sample_session(), app.ui);
        reopened.session.graph_mut().unwrap().size = [4; 2];
        reopened.session.cook();
        assert!(relief(&reopened).is_some());
    }

    #[test]
    fn relief_tracks_assigned_height_while_another_graph_is_open() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        app.session.view3d.displacement = true;
        app.session.graph_mut().unwrap().size = [4; 2];
        app.session.cook();
        let (scene_key, _) = base_scene(&mut app);
        let original = relief_key(&app, &scene_key, &Maps::from_usages(app.session.material_maps())).unwrap();
        app.session.pkg.graphs.push(materialcraft_engine::core::Graph::new("Other"));
        app.session.graph = 1;
        app.session.cook();
        assert_eq!(relief_key(&app, &scene_key, &Maps::from_usages(app.session.material_maps())), Some(original));
        app.session.pkg.graphs[0].seed += 1;
        app.session.cook();
        assert_ne!(relief_key(&app, &scene_key, &Maps::from_usages(app.session.material_maps())), Some(original));
    }

    #[test]
    fn changing_relief_keeps_one_worker_and_discards_stale_geometry() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        app.session.view3d.displacement = true;
        app.session.cook();
        let (scene_key, base) = base_scene(&mut app);
        let maps = Maps::from_usages(app.session.material_maps());
        let old_key = relief_key(&app, &scene_key, &maps).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        app.view3d.relief_job = Some(ReliefJob { key: old_key, rx });
        let ctx = egui::Context::default();
        for index in 1..=20 {
            app.session.view3d.height_scale = index as f32 * 0.001;
            assert_eq!(update_relief(&mut app, &ctx), Ok(None));
            assert_eq!(app.view3d.relief_job.as_ref().unwrap().key, old_key, "a second subdivision worker started");
            assert!(app.view3d.busy(), "geometry work must count as a busy view");
        }
        let wanted = relief_key(&app, &scene_key, &maps).unwrap();
        assert_ne!(old_key, wanted);
        app.view3d.displaced = Some((wanted, base.clone()));
        tx.send(Some(Arc::new(Scene::builtin("sphere")))).unwrap();
        assert_eq!(update_relief(&mut app, &ctx), Ok(Some(wanted)));
        assert!(app.view3d.relief_job.is_none());
        assert!(!app.view3d.busy());
        assert!(Arc::ptr_eq(&app.view3d.displaced.as_ref().unwrap().1, &base), "outdated geometry replaced the current scene");
    }

    #[test]
    fn a_pending_relief_change_keeps_the_scene_of_the_displayed_frame() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        app.session.view3d.displacement = true;
        app.session.graph_mut().unwrap().size = [4; 2];
        app.session.cook();
        let (scene_key, _) = base_scene(&mut app);
        let maps = Maps::from_usages(app.session.material_maps());
        let old_key = relief_key(&app, &scene_key, &maps).unwrap();
        let displayed_scene = Arc::new(Scene::builtin("sphere"));
        let displayed_camera = app.session.view3d.yaw;
        let displayed_label = super::super::scene_label(&app);
        app.view3d.displaced = Some((old_key, displayed_scene.clone()));
        let context = egui::Context::default();
        let frame = render_now(&mut app, &context, (16, 16), 1, false).unwrap();
        show_frame(&mut app, &context, frame, 0, true, (16, 16));
        let (_sender, receiver) = std::sync::mpsc::channel();
        app.view3d.relief_job = Some(ReliefJob { key: old_key, rx: receiver });

        app.session.view3d.height_scale += 0.001;
        app.session.view3d.yaw += 90.0;
        app.session.view3d.scene = "rounded_cube".into();
        assert_eq!(update_relief(&mut app, &context), Ok(None));

        assert!(
            shown_scene(&mut app).is_some_and(|scene| Arc::ptr_eq(&scene, &displayed_scene)),
            "export and picking must use the mesh still visible on screen"
        );
        assert_eq!(shown_view(&app).yaw, displayed_camera, "picking and overlays must use the displayed camera");
        assert_eq!(shown_label(&app), displayed_label, "export filenames must describe the displayed mesh");
    }

    #[test]
    fn replacing_displayed_frames_releases_each_previous_scene() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        app.session.view3d.displacement = true;
        app.session.graph_mut().unwrap().size = [4; 2];
        app.session.cook();
        let context = egui::Context::default();
        let mut previous = None;
        let mut peak_displayed_vertex_bytes = 0;
        let mut peak_frame_transition_vertex_bytes = 0;

        for index in 0..8 {
            let (scene_key, _) = base_scene(&mut app);
            let maps = Maps::from_usages(app.session.material_maps());
            let key = relief_key(&app, &scene_key, &maps).unwrap();
            let scene = Arc::new(Scene::builtin(if index % 2 == 0 { "sphere" } else { "rounded_cube" }));
            let current = Arc::downgrade(&scene);
            let vertex_bytes = scene.mesh.positions.capacity() * std::mem::size_of::<materialcraft_engine::geom::glam::Vec3>();
            peak_displayed_vertex_bytes = peak_displayed_vertex_bytes.max(vertex_bytes);
            app.view3d.displaced = Some((key, scene));
            let frame = render_now(&mut app, &context, (16, 16), 1, false).unwrap();
            let previous_vertex_bytes = app
                .view3d
                .shown_scene
                .as_ref()
                .map_or(0, |frame| frame.scene.mesh.positions.capacity() * std::mem::size_of::<materialcraft_engine::geom::glam::Vec3>());
            peak_frame_transition_vertex_bytes = peak_frame_transition_vertex_bytes.max(previous_vertex_bytes + vertex_bytes);
            show_frame(&mut app, &context, frame, key, true, (16, 16));

            app.view3d.displaced = None;
            app.session.view3d.height_scale += 0.001;

            assert!(current.upgrade().is_some(), "visible geometry must survive until the next uploaded frame");
            if let Some(old) = previous.replace(current) {
                assert!(old.upgrade().is_none(), "replacing a displayed frame must release its old geometry");
            }
        }

        drop(app);
        assert!(previous.unwrap().upgrade().is_none(), "view shutdown must release the final displayed scene");
        println!(
            "distinct displayed scenes: 8; peak displayed vertex capacity: {peak_displayed_vertex_bytes} bytes; peak displayed plus replacement vertex capacity: {peak_frame_transition_vertex_bytes} bytes; previous scene bytes retained after upload: 0; final scene bytes retained after shutdown: 0"
        );
    }

    #[test]
    fn a_new_relief_key_releases_the_old_displaced_scene_while_the_worker_is_busy() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        app.session.view3d.displacement = true;
        app.session.cook();
        let (scene_key, _) = base_scene(&mut app);
        let maps = Maps::from_usages(app.session.material_maps());
        let mut senders = Vec::new();
        let mut largest_old_vertex_buffer = 0;
        let mut peak_retained_vertex_bytes = 0;

        for index in 0..8 {
            let old_key = relief_key(&app, &scene_key, &maps).unwrap();
            let scene = if index % 2 == 0 { "sphere" } else { "rounded_cube" };
            let old_scene = Arc::new(Scene::builtin(scene));
            let old_scene_weak = Arc::downgrade(&old_scene);
            let old_vertex_bytes = old_scene.mesh.positions.capacity() * old_scene.mesh.positions.first().map_or(0, std::mem::size_of_val);
            largest_old_vertex_buffer = largest_old_vertex_buffer.max(old_vertex_bytes);
            app.view3d.displaced = Some((old_key, old_scene));

            let (sender, receiver) = std::sync::mpsc::channel();
            senders.push(sender);
            app.view3d.relief_job = Some(ReliefJob { key: old_key, rx: receiver });
            app.session.view3d.height_scale += 0.001;
            assert_eq!(update_relief(&mut app, &egui::Context::default()), Ok(None));
            assert!(old_scene_weak.upgrade().is_none(), "old relief retained at least {old_vertex_bytes} vertex bytes while the next builds");
            let current_scene = &app.view3d.scene.as_ref().unwrap().1;
            let current_vertex_bytes = current_scene.mesh.positions.capacity() * current_scene.mesh.positions.first().map_or(0, std::mem::size_of_val);
            peak_retained_vertex_bytes = peak_retained_vertex_bytes.max(current_vertex_bytes);
        }

        println!(
            "distinct relief scenes: 8; largest old vertex buffer: {largest_old_vertex_buffer} bytes; retained old scene vertex bytes after each new key: 0; peak retained current-scene vertex bytes: {peak_retained_vertex_bytes}"
        );
    }

    #[test]
    fn a_frame_for_another_size_keeps_its_proportions() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(400.0, 200.0));
        assert_eq!(frame_rect(rect, None), rect);
        assert_eq!(frame_rect(rect, Some((400, 200))), rect);

        // Rendered narrower (the view was widened): full height, centred, bars at the sides
        let narrower = frame_rect(rect, Some((300, 200)));
        assert_eq!((narrower.width(), narrower.height(), narrower.center()), (300.0, 200.0, rect.center()));

        // A degenerate size never divides by zero
        assert_eq!(frame_rect(rect, Some((300, 0))), rect);
    }
}

#[cfg(test)]
mod resolution_tests {
    use super::*;
    use egui::pos2;

    fn check_framing_uses_capped_dimensions(viewport: bool) {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let context = egui::Context::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 3000.0));
        app.view3d.viewport = Some(rect);
        app.view3d.size = Some(view_size(rect));
        app.session.view3d.renderer_resolution.scale = 200;
        app.session.view3d.renderer_resolution.viewport = viewport;
        app.session.view3d.renderer_resolution.size = [1200, 3000];

        let (width, height) = frame_pixels(&app.session.view3d, rect, context.pixels_per_point());
        assert!(height < 6000 && width < height);
        let expected = app.session.view3d.framing_distance_for_aspect(width as f32 / height as f32);

        assert!(super::super::fired(&mut app, &context, "view3d.frame"));

        assert_eq!(app.session.view3d.distance, expected, "viewport resolution: {viewport}");
    }

    #[test]
    fn framing_uses_the_capped_fixed_render_dimensions() {
        check_framing_uses_capped_dimensions(false);
    }

    #[test]
    fn fixed_frame_area_matches_capped_render_proportions() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 500.0));
        let mut view = View3d::default();
        view.renderer_resolution.viewport = false;
        view.renderer_resolution.size = [1200, 3000];
        view.renderer_resolution.scale = 200;
        let pixels = frame_pixels(&view, rect, 1.0);

        let area = frame_area(&view, rect);

        assert_eq!(area, fitted_frame_area(rect, pixels));
    }

    #[test]
    fn framing_uses_the_capped_viewport_render_dimensions() {
        check_framing_uses_capped_dimensions(true);
    }

    #[test]
    fn a_scaled_renderer_resolution_keeps_its_wide_aspect_at_the_limit() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 500.0));
        let mut view = View3d::default();
        view.renderer_resolution.viewport = false;
        view.renderer_resolution.size = [4096, 2160];
        view.renderer_resolution.scale = 200;

        let (width, height) = frame_pixels(&view, rect, 1.0);

        assert_eq!(width, View3d::MAX_RENDER_SIDE);
        assert_eq!(height, view.renderer_resolution.size[1]);
        assert!(width > height);
    }

    #[test]
    fn a_scaled_camera_override_keeps_its_portrait_aspect_at_the_limit() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 500.0));
        let view = View3d { override_resolution: true, viewport_resolution: false, render_resolution: [1200, 3000], render_scale: 200, ..View3d::default() };

        let (width, height) = frame_pixels(&view, rect, 1.0);

        assert_eq!(height, View3d::MAX_RENDER_SIDE);
        let expected_aspect = view.render_resolution[0] as f32 / view.render_resolution[1] as f32;
        assert!((width as f32 / height as f32 - expected_aspect).abs() <= 1.0 / height as f32);
    }

    #[test]
    fn a_large_high_dpi_viewport_keeps_its_aspect_at_the_limit() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 3000.0));
        let mut view = View3d::default();
        view.renderer_resolution.viewport = true;
        view.renderer_resolution.scale = 200;

        let (width, height) = frame_pixels(&view, rect, 2.0);

        assert_eq!(height, View3d::MAX_RENDER_SIDE);
        assert!((width as f32 / height as f32 - rect.width() / rect.height()).abs() <= 1.0 / height as f32);
    }

    #[test]
    fn a_view_with_its_own_resolution_is_fitted_and_rendered_at_that_size() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 400.0));
        let view = View3d::default();

        assert_eq!(frame_area(&view, rect), rect);
        assert_eq!(frame_pixels(&view, rect, 2.0), (800, 800));

        // The view's size on screen, scaled
        let scaled = View3d { override_resolution: true, render_scale: 50, ..view.clone() };

        assert_eq!(frame_area(&scaled, rect), rect);
        assert_eq!(frame_pixels(&scaled, rect, 2.0), (400, 400));

        // A resolution of its own: bars above and below a wide frame
        let fixed = View3d { override_resolution: true, viewport_resolution: false, render_resolution: [1920, 1080], render_scale: 50, ..view.clone() };
        let area = frame_area(&fixed, rect);

        assert_eq!((area.width(), area.height(), area.center()), (400.0, 225.0, rect.center()));
        assert_eq!(frame_pixels(&fixed, rect, 2.0), (960, 540));

        // A frame drawn while the camera moves is no larger than the view shows it
        assert_eq!(moving_pixels(&fixed, rect, 1.0, 0.5), (200, 112));
        assert_eq!(moving_pixels(&view, rect, 1.0, 0.5), (200, 200));
    }

    #[test]
    fn a_retained_fixed_resolution_frame_keeps_its_uploaded_aspect() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 400.0));
        app.session.view3d.override_resolution = true;
        app.session.view3d.viewport_resolution = false;
        app.session.view3d.render_resolution = [1080, 1920];
        let context = egui::Context::default();
        let scene = FrameScene { scene: Arc::new(Scene::builtin("rounded_cube")), view: app.session.view3d.clone(), label: "Rounded cube".into() };
        show_frame(&mut app, &context, Frame { width: 16, height: 9, pixels: vec![0; 16 * 9 * 4], milliseconds: 0.0, scene }, 1, true, (400, 400));

        let retained = shown_rect(&app, rect);
        assert_eq!((retained.width(), retained.height()), (400.0, 225.0));

        let scene = FrameScene { scene: Arc::new(Scene::builtin("rounded_cube")), view: app.session.view3d.clone(), label: "Rounded cube".into() };
        show_frame(&mut app, &context, Frame { width: 9, height: 16, pixels: vec![0; 9 * 16 * 4], milliseconds: 0.0, scene }, 2, true, (400, 400));
        let replacement = shown_rect(&app, rect);
        assert_eq!((replacement.width(), replacement.height()), (225.0, 400.0));
    }

    #[test]
    fn switching_a_helper_on_keeps_the_rendered_frame() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        let key = content_key(&app, (400, 300), (400, 300), None);

        app.session.view3d.show_grid = true;
        app.session.view3d.bounding_box = true;
        app.session.view3d.scene_stats = true;
        assert_eq!(content_key(&app, (400, 300), (400, 300), None), key);

        app.session.view3d.wireframe = true;
        assert_ne!(content_key(&app, (400, 300), (400, 300), None), key, "the wireframe is part of the picture");
    }

    #[test]
    fn moving_frames_can_lag_camera_but_not_scene_changes() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        let size = (64, 48);
        let (frame, content) = content_key(&app, size, size, None);

        app.session.view3d.yaw += 12.0;
        let (orbit_frame, orbit_content) = content_key(&app, size, size, None);
        assert_ne!(frame, orbit_frame);
        assert_eq!(content, orbit_content);

        app.session.view3d.scene = "torus".into();
        let (_, new_scene) = content_key(&app, size, size, None);
        assert_ne!(content, new_scene);
    }
}

#[cfg(test)]
mod move_level_tests {
    use super::*;

    #[test]
    fn the_moving_frame_grows_when_cheap_and_shrinks_when_slow() {
        assert_eq!(next_move_level(0, 3.5), 1, "one ray at half size in 3.5 ms leaves room for 2×2 rays");
        assert_eq!(next_move_level(1, 11.0), 2, "2×2 at half size in 11 ms leaves room for three quarters");
        assert_eq!(next_move_level(2, 25.0), 2, "full size would take about 44 ms");
        assert_eq!(next_move_level(2, 3.0), 3);
        assert_eq!(next_move_level(3, 20.0), 3, "the largest level stays");
        assert_eq!(next_move_level(3, 80.0), 2);
        assert_eq!(next_move_level(0, 500.0), 0, "a very slow machine stays at one ray at half size");
        assert_eq!(next_move_level(9, 5.0), 3, "a stale level is clamped");
    }
}

//! The pointer and the keys over the 3D view: dragging orbits the camera, the middle button (or
//! Command/Ctrl with the right button) pans, the wheel and Alt+right zoom, Ctrl+Shift+right turns the
//! environment and Shift (or the Light tool) moves the selected point light. A Shift+click, or
//! a click with the Select tool, selects the mesh. The gestures are a [`CanvasTool`]; the keys are
//! command rows run through [`fired`], but Escape, which the canvas hands its tool, clears the selection there.

use craft_behavior::{CancelReason, PointerButton};
use craft_keymap::Mods;
use craft_ui::canvas::{CanvasTool, ToolAction, ToolContext, ToolKey, ToolPath, ToolPointer};
use craft_ui::primitives::Draw;
use egui::{Pos2, Rect, Vec2};
use materialcraft_engine::View3d;
use materialcraft_engine::geom::glam::Vec3;
use materialcraft_engine::geom::view::PointLight;
use materialcraft_render::Settings;
use serde_json::json;

use super::Tool;
use super::pending_pick::PendingPick;
use super::sight::Sight;
use crate::MaterialCraftApp;
use crate::gesture::{Button, Gesture, Pointer};

/// Degrees the camera or a light turns for each point the pointer moves
const ORBIT_SPEED: f32 = 0.4;
/// Degrees the environment turns for each point the pointer moves
const ENVIRONMENT_SPEED: f32 = 0.5;
/// The share of the camera's distance one notch of the wheel takes
const WHEEL_ZOOM: f32 = 0.025;
/// The share of the camera's distance a point of a right-button drag takes
const DRAG_ZOOM: f32 = 0.01;
/// Mesh radii a light moves for each point the pointer moves
const LIGHT_DISTANCE_SPEED: f32 = 0.02;
/// Where the running press has been and whether it moved: a release that never dragged is a click.
#[derive(Clone, Copy, Default)]
pub(super) struct Press {
    pub(super) last: Option<Pos2>,
    pub(super) dragged: bool,
    input: Option<Pointer>,
}

fn button_of(pointer: &ToolPointer) -> Button {
    match pointer.button {
        PointerButton::Middle => Button::Middle,
        PointerButton::Secondary => Button::Right,
        _ => Button::Left,
    }
}

impl Press {
    fn chord(self, pointer: &ToolPointer) -> Pointer {
        // Embedded views without an app input hook get their modifiers from the tool
        self.input.unwrap_or_else(|| Pointer { button: button_of(pointer), mods: pointer.mods, key: None })
    }
}

/// The 3D view's gestures on the canvas; `area` is where the camera's picture is on screen.
pub(super) struct ViewTool<'a> {
    app: &'a mut MaterialCraftApp,
    ctx: egui::Context,
    area: Rect,
    /// The wheel zoomed the camera this pass.
    pub(super) wheeled: bool,
}

/// The tool for this pass over a canvas whose room is `room`. The press state outlives the pass (a drag spans
/// many), so it lives in `View3dState`.
pub(super) fn tool_for<'a>(app: &'a mut MaterialCraftApp, ctx: &egui::Context, room: Rect) -> ViewTool<'a> {
    let area = super::frame::shown_rect(app, room);
    ViewTool { app, ctx: ctx.clone(), area, wheeled: false }
}

impl CanvasTool for ViewTool<'_> {
    fn takes(&self, button: PointerButton, _mods: Mods) -> bool {
        matches!(button, PointerButton::Primary | PointerButton::Secondary | PointerButton::Middle)
    }

    fn press(&mut self, pointer: &ToolPointer, _cx: &mut ToolContext<'_>) -> ToolAction {
        let input = self.app.pointer_press.view.get_mut(button_of(pointer) as usize).and_then(Option::take);
        self.app.view3d.press = Press { last: Some(pointer.pos), dragged: false, input };
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, _cx: &mut ToolContext<'_>) {
        let press = self.app.view3d.press;
        let delta = pointer.pos - press.last.unwrap_or(pointer.pos);
        self.app.view3d.press = Press { last: Some(pointer.pos), dragged: true, ..press };

        let platform = craft_ui::runtime::windows::os_of(&self.ctx);
        let input = press.chord(pointer);
        let active = |action: Gesture| action.matches(&self.app.ui.prefs, platform, input);
        let on_light = self.app.view3d.tool == Tool::Light;
        let (primary, secondary) = (pointer.button == PointerButton::Primary, pointer.button == PointerButton::Secondary);

        if active(Gesture::Environment) {
            let rotation = self.app.session.view3d.env_rotation + delta.x * ENVIRONMENT_SPEED;
            self.app.run("view.3d", json!({"envRotation": rotation}));
        } else if on_light && primary || active(Gesture::LightOrbit) {
            turn_light(self.app, delta);
        } else if on_light && secondary || active(Gesture::LightDistance) {
            move_light(self.app, delta);
        } else if active(Gesture::Pan) {
            pan(self.app, delta, self.area);
        } else if active(Gesture::Orbit) {
            let view = &self.app.session.view3d;
            let pose = json!({"yaw": view.yaw - delta.x * ORBIT_SPEED, "pitch": view.pitch + delta.y * ORBIT_SPEED});

            self.app.run("view.3d", pose);
        } else if active(Gesture::Zoom) {
            zoom(self.app, delta.y * DRAG_ZOOM);
        }
    }

    fn release(&mut self, pointer: &ToolPointer, _cx: &mut ToolContext<'_>) {
        let press = std::mem::take(&mut self.app.view3d.press);
        if press.dragged {
            return;
        }

        let input = press.chord(pointer);
        if self.app.view3d.selection_tool && pointer.button == PointerButton::Primary
            || Gesture::SelectMesh.matches(&self.app.ui.prefs, craft_ui::runtime::windows::os_of(&self.ctx), input)
        {
            pick(self.app, pointer.pos, self.area);
        } else if pointer.button == PointerButton::Primary && pointer.clicks == 2 {
            self.app.run("view.3d.resetCamera", json!({}));
        }
    }

    fn cancel(&mut self, _reason: CancelReason, _cx: &mut ToolContext<'_>) {
        self.app.view3d.press = Press::default();
    }

    /// Escape on the focused picture clears the mesh selection and a click still waiting to select; with neither it
    /// stays the scopes' around the canvas.
    fn key(&mut self, key: &ToolKey, _cx: &mut ToolContext<'_>) -> bool {
        let deselects = matches!(key, ToolKey::Cancel) && (self.app.view3d.selected || self.app.view3d.pending_pick.is_some());
        if deselects {
            self.app.view3d.set_selected(false);
        }
        deselects
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the 3D view's camera, lights and selection are set with the view.3d commands")
    }

    fn paint(&self, _draw: &Draw<'_>, _cx: &ToolContext<'_>) {}

    fn wheel(&mut self, wheel: &craft_behavior::Wheel, _pointer: Pos2, cx: &mut ToolContext<'_>) -> bool {
        let notches =
            if wheel.lines.y != 0.0 { wheel.lines.y } else { wheel.scroll.y / self.ctx.options(|options| options.input_options.line_scroll_speed).max(1.0) };
        let notches = if cx.invert_wheel_zoom { -notches } else { notches };
        zoom(self.app, -notches * WHEEL_ZOOM);
        self.wheeled = true;
        true
    }
}

/// Move the camera nearer (negative) or farther by a share of its distance
fn zoom(app: &mut MaterialCraftApp, amount: f32) {
    let distance = (app.session.view3d.distance * amount.exp()).clamp(*View3d::DISTANCE.start(), *View3d::DISTANCE.end());

    app.run("view.3d", json!({"distance": distance}));
}

/// Slide the point the camera orbits so the mesh follows the pointer
fn pan(app: &mut MaterialCraftApp, delta: Vec2, area: Rect) {
    let Some((_, scene)) = &app.view3d.scene else { return };

    let preferences = app.session.camera;
    let speed = preferences.pan_speed / area.height().max(1.0);
    let target = materialcraft_render::pan(scene, &Settings::for_view(&app.session.view3d), delta.x * speed, delta.y * speed);

    app.run("view.3d", json!({"target": target}));
}

/// Turn the active point light around the scene
fn turn_light(app: &mut MaterialCraftApp, delta: Vec2) {
    let index = app.view3d.active_light();
    let light = app.session.view3d.lights[index];
    if light.enabled {
        let key = if index == 1 { "light2" } else { "light1" };
        app.run("view.3d", json!({key: {"yaw": light.yaw + delta.x * ORBIT_SPEED, "pitch": light.pitch - delta.y * ORBIT_SPEED}}));
    }
}

/// Move the active point light nearer to the scene or farther from it
fn move_light(app: &mut MaterialCraftApp, delta: Vec2) {
    let index = app.view3d.active_light();
    let light = app.session.view3d.lights[index];
    if light.enabled {
        let key = if index == 1 { "light2" } else { "light1" };
        app.run("view.3d", json!({key: {"distance": light.distance + delta.y * LIGHT_DISTANCE_SPEED}}));
    }
}

/// Select the mesh when the ray from the camera through the pointer meets it. A relief raised on the device is
/// tested on its host copy; while the relief worker builds that, a ray that misses the raised bounds selects
/// nothing and one that meets them waits for the copy ([`settle_click`]) and leaves the selection as it is
fn pick(app: &mut MaterialCraftApp, pointer: Pos2, area: Rect) {
    app.view3d.pending_pick = None;
    if area.width() <= 0.0 || area.height() <= 0.0 {
        app.view3d.selected = false;
        return;
    }

    let Some(shown) = super::frame::shown_scene(app) else {
        app.view3d.selected = false;
        return;
    };

    let sight = Sight::of(&shown, super::frame::shown_view(app), area.width() / area.height());
    let ray = sight.ray([(pointer.x - area.left()) / area.width(), (pointer.y - area.top()) / area.height()]);
    let click = PendingPick { scene: shown, ray };
    match click.hit() {
        Some(hit) => app.view3d.selected = hit,
        None if meets_box(ray.origin, ray.dir, click.scene.bounds) => app.view3d.pending_pick = Some(click),
        None => app.view3d.selected = false,
    }
}

/// Select the mesh from outside the viewport (the scene browser); a click still waiting for its host copy is
/// older than this choice, so it is dropped instead of settling over it
pub(super) fn select_mesh(app: &mut MaterialCraftApp) {
    app.view3d.set_selected(true);
}

/// Settle a click that waits for the host copy of the device relief it met the bounds of: once the copy is
/// built, the click selects the mesh when its ray meets the surface and nothing when it passes through a gap.
/// A click whose relief left the screen or is no longer the current relief, or gave no host copy, is dropped
/// and clears the selection: nothing would build the copy it waits for
pub(super) fn settle_click(app: &mut MaterialCraftApp) {
    let Some(click) = &app.view3d.pending_pick else { return };
    let scene = click.scene.clone();
    let host = scene.on_host_if_built();
    let shown = super::frame::shown_scene(app)
        .is_some_and(|shown| std::sync::Arc::ptr_eq(&shown, &scene) || host.as_ref().is_some_and(|host| std::sync::Arc::ptr_eq(host, &shown)));
    if !shown {
        app.view3d.set_selected(false);
        return;
    }

    let Some(click) = &app.view3d.pending_pick else { return };
    if let Some(hit) = click.hit() {
        app.view3d.set_selected(hit);
        return;
    }

    if !waits_on_current_relief(app) || scene.host_copy_failed() {
        // The click could not be settled, so it does not leave the earlier selection standing
        app.view3d.set_selected(false);
    }
}

/// A click waits on the relief the view keeps now, the only one whose host copy the relief worker builds
pub(super) fn waits_on_current_relief(app: &MaterialCraftApp) -> bool {
    let current = app.view3d.displaced.as_ref().map(|(_, scene)| scene);
    app.view3d.pending_pick.as_ref().is_some_and(|click| current.is_some_and(|scene| std::sync::Arc::ptr_eq(scene, &click.scene)))
}

/// The ray from `origin` along `dir` meets the box from `low` to `high`
fn meets_box(origin: Vec3, dir: Vec3, (low, high): (Vec3, Vec3)) -> bool {
    let (to_low, to_high) = ((low - origin) / dir, (high - origin) / dir);
    let enter = to_low.min(to_high).max_element();
    let exit = to_low.max(to_high).min_element();
    enter <= exit && exit >= 0.0
}

/// Runs the 3D view's command `id` (`view3d.frame`, `view3d.resetCamera`, `view3d.saveRender`, ...); true when the
/// id was its own.
pub(crate) fn fired(app: &mut MaterialCraftApp, ctx: &egui::Context, id: &str) -> bool {
    match id {
        "view3d.frame" => super::frame_view(app, ctx),
        "view3d.resetCamera" => {
            app.run("view.3d.resetCamera", json!({}));
        }
        "view3d.resetSelected" => reset_selected(app),
        "view3d.saveRender" => super::output::save_render(app, ctx),
        "view3d.copyRender" => super::output::copy_render(app, ctx),
        "view3d.tool.select" => app.view3d.selection_tool = !app.view3d.selection_tool,
        "view3d.tool.camera" => app.view3d.tool = Tool::Camera,
        "view3d.tool.light" => app.view3d.tool = Tool::Light,
        _ => return false,
    }
    true
}

/// Put back what the active tool moves: where the active light is with the Light tool, else the
/// camera with its lens and the rest of its properties
pub(super) fn reset_selected(app: &mut MaterialCraftApp) {
    if app.view3d.tool == Tool::Light {
        let (key, home) = if app.view3d.active_light() == 1 { ("light2", PointLight::second()) } else { ("light1", PointLight::first()) };

        app.run("view.3d", json!({key: {"yaw": home.yaw, "pitch": home.pitch, "distance": home.distance}}));
    } else {
        app.run("view.3d.resetCamera", json!({"properties": true}));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use materialcraft_engine::geom::Ray;
    use materialcraft_render::Scene;

    use super::*;

    /// A click that met a relief's raised bounds selects the mesh only when its ray meets the surface
    /// of the host copy: through the torus's hole it selects nothing, on the ring it selects the mesh
    #[test]
    fn a_click_waiting_on_the_bounds_selects_only_when_the_host_copy_is_hit() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let torus = Arc::new(Scene::builtin("torus"));
        app.view3d.shown_scene = Some(super::super::frame_scene::FrameScene { scene: torus.clone(), view: app.session.view3d.clone(), label: "Torus".into() });
        let (low, high) = torus.bounds;
        let middle = (low + high) / 2.0;

        // Off the vertex column at the middle's depth, so the ray does not run along a triangle edge
        let depth = middle.z + (high.z - middle.z) * 0.01;
        let above = |x: f32| Ray { origin: Vec3::new(x, high.y + 1.0, depth), dir: Vec3::NEG_Y };

        // The hole spans about half the torus's width, so three quarters out from the middle lies on the ring
        let (hole, ring) = (above(middle.x), above(middle.x + (high.x - middle.x) * 0.75));

        for (ray, hits) in [(hole, false), (ring, true)] {
            assert!(meets_box(ray.origin, ray.dir, torus.bounds), "the ray misses the bounds");
            app.view3d.selected = !hits;
            app.view3d.pending_pick = Some(PendingPick { scene: torus.clone(), ray });

            settle_click(&mut app);

            assert_eq!(app.view3d.selected, hits, "the click at {:?} settled wrongly", ray.origin);
            assert!(app.view3d.pending_pick.is_none(), "the settled click kept waiting");
        }
    }

    /// Choosing the mesh in the scene browser drops a click that still waits, so its miss cannot clear the choice
    #[test]
    fn selecting_the_mesh_in_the_browser_drops_a_waiting_click() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let torus = Arc::new(Scene::builtin("torus"));

        // Through the hole, so the click would settle as a miss
        let middle = (torus.bounds.0 + torus.bounds.1) / 2.0;
        let ray = Ray { origin: Vec3::new(middle.x, torus.bounds.1.y + 1.0, middle.z), dir: Vec3::NEG_Y };
        app.view3d.pending_pick = Some(PendingPick { scene: torus, ray });

        select_mesh(&mut app);
        settle_click(&mut app);

        assert!(app.view3d.selected && app.view3d.pending_pick.is_none(), "the waiting click outlived the browser's choice");
    }

    #[test]
    fn a_completed_pick_cannot_select_a_replacement_scene() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let cube = Arc::new(Scene::builtin("cube"));
        let ray = Ray { origin: Vec3::new(0.0, cube.bounds.1.y + 1.0, 0.0), dir: Vec3::NEG_Y };
        let click = PendingPick { scene: cube, ray };
        assert_eq!(click.hit(), Some(true));
        app.view3d.pending_pick = Some(click);
        app.view3d.shown_scene =
            Some(super::super::frame_scene::FrameScene { scene: Arc::new(Scene::builtin("torus")), view: app.session.view3d.clone(), label: "Torus".into() });

        settle_click(&mut app);

        assert!(!app.view3d.selected);
        assert!(app.view3d.pending_pick.is_none());
    }

    #[test]
    fn selection_from_control_drops_a_waiting_click() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let torus = Arc::new(Scene::builtin("torus"));
        let middle = (torus.bounds.0 + torus.bounds.1) / 2.0;
        let ray = Ray { origin: Vec3::new(middle.x, torus.bounds.1.y + 1.0, middle.z), dir: Vec3::NEG_Y };
        app.view3d.pending_pick = Some(PendingPick { scene: torus, ray });

        let result = crate::control::handle(&mut app, &egui::Context::default(), "ui.set", &json!({"view3d": {"selected": true}}));
        assert_eq!(result["ok"], true);
        settle_click(&mut app);

        assert!(app.view3d.selected && app.view3d.pending_pick.is_none());
    }
}

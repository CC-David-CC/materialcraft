//! What the 3D view draws over its frame: the grid, the bounding box, the light helpers and the
//! vertex tangent space (cut where the mesh hides them), the axes with a scale, the scene
//! statistics, the resolution and the frame rate

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use craft_theme::{Rgba, TypeRole, TypeStyle, TypeTokens};
use craft_ui::primitives::ContentPainterCx;
use egui::{Align2, Rect, Shape, Stroke, pos2, vec2};
use materialcraft_engine::View3d;
use materialcraft_engine::geom::glam::Vec3;
use materialcraft_engine::geom::view::UNITS_PER_MESH_UNIT;

use super::overlay::{AXES, Overlay};
use super::sight::Sight;
use crate::MaterialCraftApp;
use crate::data_colors::{ViewportInk, color32};
use crate::i18n::{tr, trf};
use crate::view_lettering::write;

/// Space between the view's edge and what is written or drawn in its corners
const MARGIN: f32 = 8.0;
/// Length of an arm of the axes in the corner
const AXIS_ARM: f32 = 26.0;
/// The longest the scale bar beside the axes gets
const SCALE_BAR_LIMIT: f32 = 96.0;
/// Scene units in a meter
const UNITS_PER_METER: f32 = 100.0;
/// The lengths the scale bar can show, in meters
const SCALE_LENGTHS: [f32; 13] = [0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0];

/// What `paint` needs of the overlays: owned, because the picture's painter callback cannot hold the app. The
/// `Sight` is rebuilt from the scene, the camera and the aspect, since it borrows the scene.
pub(super) struct Prepared {
    overlay: Option<Arc<Overlay>>,
    scene: Arc<materialcraft_render::Scene>,
    axis_camera: Option<materialcraft_engine::geom::OrbitCamera>,
    aspect: f32,
    pub(super) statistics: Vec<String>,
    resolution: Option<String>,
    rate: Vec<String>,
    /// The samples and the render time of the shown frame, over the resolution
    render: Vec<String>,
}

/// Whether a helper is drawn over the frame: the helpers read the shown mesh and its tree on the host
pub(super) fn helpers_shown(app: &MaterialCraftApp) -> bool {
    let view = &app.session.view3d;
    view.show_grid || view.show_axis || view.bounding_box || view.light_helpers || view.vertex_tangent_space || app.view3d.selected
}

/// Resolves the overlays for the frame shown in `area` and keeps the overlay cache; `None` when no helper is on.
pub(super) fn prepare(app: &mut MaterialCraftApp, area: Rect, view_rect: Rect, pixels_per_point: f32) -> Option<Prepared> {
    let view = &app.session.view3d;
    let helpers = helpers_shown(app);
    if !(helpers || view.scene_stats || view.show_resolution || view.fps || view.render_time || view.show_samples) {
        app.view3d.overlay = None;
        return None;
    }

    // Nothing is drawn over a view whose first scene still builds
    let shown = super::frame::shown_scene(app)?;

    // Only the host copy of a relief raised on the device has the raised mesh and tree: the helpers wait for it
    let raised = shown.on_host_if_built();
    let helpers = helpers && raised.is_some();
    let scene = raised.unwrap_or(shown);
    let view = &app.session.view3d;
    let shown_view = super::frame::shown_view(app);
    let aspect = area.width() / area.height().max(1.0);

    let sight = std::cell::LazyCell::new(|| Sight::of(&scene, shown_view, aspect));
    let cached = helpers.then(|| {
        let key = overlay_key(app, &scene, aspect);
        let overlay = match &app.view3d.overlay {
            Some((cached, overlay)) if *cached == key => overlay.clone(),
            _ => Arc::new(Overlay::of(&sight, view, &shown_view.lights, app.view3d.selected)),
        };

        (key, overlay)
    });
    let axis_camera = view.show_axis.then(|| sight.camera);

    let statistics = if view.scene_stats { statistics(shown_view, &scene, app.view3d.active_light()) } else { Vec::new() };
    let resolution = view.show_resolution.then(|| {
        let (width, height) = app.view3d.shown_size().unwrap_or_else(|| super::frame::frame_pixels(view, view_rect, pixels_per_point));
        trf("{width} × {height} px", &[("width", &width), ("height", &height)])
    });
    let milliseconds = app.view3d.render_ms.max(0.0);
    let rate = if view.fps {
        let rate = if milliseconds > 0.0 { 1000.0 / milliseconds } else { 0.0 };
        vec![format!("{}: {rate:.1}", tr("Frames per second"))]
    } else {
        Vec::new()
    };
    let mut render = Vec::new();
    if view.show_samples {
        // Rays per pixel of the shown frame's settings
        let samples = shown_view.samples.max(1);
        render.push(trf("{label}: {samples}", &[("label", &tr("Samples")), ("samples", &samples)]));
    }
    if view.render_time {
        let seconds = format!("{:.3}", milliseconds / 1000.0);
        render.push(trf("{label}: {seconds} s", &[("label", &tr("Render Time")), ("seconds", &seconds)]));
    }

    app.view3d.overlay = cached;
    let overlay = app.view3d.overlay.as_ref().map(|(_, overlay)| Arc::clone(overlay));

    Some(Prepared { overlay, scene, axis_camera, aspect, statistics, resolution, rate, render })
}

/// Draws the helpers over the frame through the picture's painter, clipped to `view_rect` and `area`.
pub(super) fn paint(painter: &ContentPainterCx<'_>, ink: &ViewportInk, typography: &TypeTokens, prepared: &Prepared, view_rect: Rect, area: Rect) {
    let style = typography.get(TypeRole::Caption);
    let place = |at: [f32; 2]| pos2(area.left() + at[0] * area.width(), area.top() + at[1] * area.height());

    if let Some(overlay) = &prepared.overlay {
        painter.clipped(view_rect.intersect(area), |painter| {
            for line in &overlay.lines {
                let shape = Shape::line_segment([place(line.from), place(line.to)], Stroke::new(line.width, color32(line.color.of(ink))));
                if line.share < 1.0 {
                    painter.faded(line.share, |painter| painter.data_shapes([shape]));
                } else {
                    painter.data_shapes([shape]);
                }
            }
            let marks = overlay
                .marks
                .iter()
                .map(|mark| Shape::rect_filled(Rect::from_center_size(place(mark.at), vec2(mark.side, mark.side)), 1.0, color32(mark.color.of(ink))));
            painter.data_shapes(marks);
        });
    }

    painter.clipped(view_rect, |painter| {
        if let Some(camera) = prepared.axis_camera {
            let sight = Sight { scene: &prepared.scene, camera, aspect: prepared.aspect };
            axes(painter, ink, style, &sight, view_rect, area.height());
        }

        // Match the Scene and Materials menu titles
        let menu_label = typography.get(TypeRole::Label);
        for (row, line) in prepared.statistics.iter().enumerate() {
            let at = view_rect.left_top() + vec2(MARGIN, MARGIN + row as f32 * menu_label.line_height);
            write(painter, ink, at, Align2::LEFT_TOP, line, menu_label, true);
        }

        // From the lower right corner upward: the resolution, then the render time and the samples
        let bottom = prepared.resolution.iter().chain(prepared.render.iter().rev());
        for (row, line) in bottom.enumerate() {
            let at = view_rect.right_bottom() - vec2(MARGIN, MARGIN + row as f32 * style.line_height);
            write(painter, ink, at, Align2::RIGHT_BOTTOM, line, style, true);
        }
        for (row, line) in prepared.rate.iter().enumerate() {
            let at = view_rect.right_top() + vec2(-MARGIN, MARGIN + row as f32 * style.line_height);
            write(painter, ink, at, Align2::RIGHT_TOP, line, style, true);
        }
    });
}

/// What the cached overlay was made for: the camera, the mesh and what is switched on
fn overlay_key(app: &MaterialCraftApp, scene: &Arc<materialcraft_render::Scene>, aspect: f32) -> u64 {
    let view = &app.session.view3d;
    let mut hasher = DefaultHasher::new();
    (Arc::as_ptr(scene) as usize, view.show_grid, view.show_axis, view.bounding_box, view.light_helpers, view.vertex_tangent_space, app.view3d.selected)
        .hash(&mut hasher);
    let view = super::frame::shown_view(app);
    (view.projection.id(), view.lights.map(|light| light.enabled)).hash(&mut hasher);

    let lights = view.lights.iter().flat_map(|light| [light.yaw, light.pitch, light.distance]);
    for number in [view.yaw, view.pitch, view.distance, view.focal_length, aspect].into_iter().chain(view.target).chain(lights) {
        number.to_bits().hash(&mut hasher);
    }
    hasher.finish()
}

/// The world axes as the camera sees them, in the view's lower left corner, with a bar that
/// shows how long a round length is where the camera orbits
fn axes(painter: &ContentPainterCx<'_>, ink: &ViewportInk, style: TypeStyle, sight: &Sight, view_rect: Rect, picture_height: f32) {
    let center = view_rect.left_bottom() + vec2(MARGIN + AXIS_ARM + 8.0, -(MARGIN + AXIS_ARM + 8.0));
    let rotation = sight.camera.view();
    let mut arms: Vec<(Vec3, Rgba, &str)> = [Vec3::X, Vec3::Y, Vec3::Z]
        .into_iter()
        .zip(AXES)
        .zip([tr("X"), tr("Y"), tr("Z")])
        .map(|((axis, arm), name)| (rotation.transform_vector3(axis), arm.of(ink), name))
        .collect();

    // The arm that points away from the camera is drawn first, under the others
    arms.sort_by(|a, b| a.0.z.total_cmp(&b.0.z));
    for (direction, color, name) in arms {
        let tip = center + vec2(direction.x, -direction.y) * AXIS_ARM;
        painter.data_shapes([Shape::line_segment([center, tip], Stroke::new(2.0, color32(color)))]);
        let lettering = ViewportInk { text: color, ..ink.clone() };
        write(painter, &lettering, tip + vec2(direction.x, -direction.y) * 7.0, Align2::CENTER_CENTER, name, style, true);
    }

    let points_per_meter = sight.points_per_unit(picture_height) * UNITS_PER_METER / UNITS_PER_MESH_UNIT;
    let Some(meters) = SCALE_LENGTHS.into_iter().rev().find(|meters| meters * points_per_meter <= SCALE_BAR_LIMIT) else { return };

    let start = pos2(center.x + AXIS_ARM + 18.0, view_rect.bottom() - MARGIN - 4.0);
    let end = start + vec2(meters * points_per_meter, 0.0);

    // A dark line under the light one keeps the bar readable on a bright picture
    let mut shapes = Vec::new();
    for (offset, color) in [(1.0, color32(ink.text_shadow)), (0.0, color32(ink.text))] {
        let shift = vec2(offset, offset);
        let stroke = Stroke::new(1.5, color);
        shapes.push(Shape::line_segment([start + shift, end + shift], stroke));
        for x in [start.x, end.x] {
            shapes.push(Shape::line_segment([pos2(x, start.y - 4.0) + shift, pos2(x, start.y + 4.0) + shift], stroke));
        }
    }
    painter.data_shapes(shapes);
    write(painter, ink, pos2((start.x + end.x) * 0.5, start.y - 6.0), Align2::CENTER_BOTTOM, &length_label(meters), style, true);
}

/// A length in the unit that reads best: millimeters, centimeters or meters
fn length_label(meters: f32) -> String {
    if meters < 0.01 {
        trf("{n} mm", &[("n", &format!("{:.0}", meters * 1000.0))])
    } else if meters < 1.0 {
        trf("{n} cm", &[("n", &format!("{:.0}", meters * 100.0))])
    } else {
        trf("{n} m", &[("n", &format!("{meters:.0}"))])
    }
}

/// The lines of the scene statistics: what the scene holds and how large it is
fn statistics(view: &View3d, scene: &materialcraft_render::Scene, active_light: usize) -> Vec<String> {
    let mesh = &scene.mesh;
    let (low, high) = scene.bounds;
    let size = ((high - low) * UNITS_PER_MESH_UNIT).to_array().map(|side| {
        let text = format!("{side:.2}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    });

    // The implicit whole-mesh material range is not a subset
    let subsets = mesh.submeshes.iter().filter(|part| part.count > 0 && (part.count as usize) < mesh.indices.len()).count();
    let lights = view.lights.iter().filter(|light| light.enabled).count();
    let environment =
        materialcraft_engine::view_cmds::ENVIRONMENTS.iter().find(|(id, _)| *id == view.environment).map_or(view.environment.as_str(), |(_, label)| label);

    vec![
        format!("{}: {}", tr("Faces"), mesh.triangle_count()),
        format!("{}: {}", tr("Vertices"), mesh.vertex_count()),
        format!("{}: {}", tr("Materials"), 1 + view.materials.len()),
        format!("{}: 1", tr("Meshes")),
        format!("{}: {subsets}", tr("Mesh subset")),
        format!("{}: 1", tr("Camera")),
        format!("{}: 1", tr("Environment")),
        format!("{}: {lights}", tr("Other light")),
        format!("{}: {}", tr("Meters per scene unit"), 1.0 / UNITS_PER_METER),
        format!("{}: [ {} ]", tr("Bounding box size"), size.join(", ")),
        format!("{}:", tr("Current setup")),
        format!("\u{2003}{}: {}", tr("Camera"), tr("Camera")),
        format!("\u{2003}{}: {}", tr("Light"), tr(if active_light == 1 { "Point Light 2" } else { "Point Light 1" })),
        format!("\u{2003}{}: {}", tr("Environment"), environment),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view3d::overlay::OverlayInk;
    use materialcraft_render::Scene;

    fn overlay(view: &View3d, selected: bool) -> Overlay {
        let scene = Scene::builtin("cube");
        Overlay::of(&Sight::of(&scene, view, 1.5), view, &view.lights, selected)
    }

    #[test]
    fn each_helper_adds_its_own_lines() {
        let plain = View3d::default();
        assert!(overlay(&plain, false).lines.is_empty() && overlay(&plain, false).marks.is_empty());

        let grid_and_axes = overlay(&View3d { show_grid: true, show_axis: true, ..plain.clone() }, false);
        assert!(grid_and_axes.lines.len() >= 83, "41 lines each way and the vertical axis: {}", grid_and_axes.lines.len());

        let bounds = overlay(&View3d { bounding_box: true, ..plain.clone() }, false);
        assert!(bounds.lines.len() >= 9 && bounds.marks.len() >= 7, "{} edges, {} corners", bounds.lines.len(), bounds.marks.len());

        let mut lit = View3d { light_helpers: true, ..plain.clone() };
        assert!(overlay(&lit, false).marks.is_empty(), "a light that is off has no helper");
        lit.lights[0].enabled = true;
        assert_eq!(overlay(&lit, false).marks.len(), 1);

        let tangents = overlay(&View3d { vertex_tangent_space: true, ..plain.clone() }, false);
        assert!(tangents.lines.len() >= 30 && tangents.lines.len().is_multiple_of(3), "three lines a vertex: {}", tangents.lines.len());

        assert!(overlay(&plain, true).lines.len() >= 9, "the selection box");
    }

    #[test]
    fn grid_and_axis_switch_independently_on_the_same_scene() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), Default::default());
        let area = Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 200.0));
        for (grid, axis) in [(true, false), (true, true), (false, true), (false, false)] {
            app.session.view3d.show_grid = grid;
            app.session.view3d.show_axis = axis;
            let overlay = prepare(&mut app, area, area, 1.0).and_then(|prepared| prepared.overlay);
            let lines = overlay.as_ref().map_or(&[][..], |overlay| overlay.lines.as_slice());
            let has_lines = |ink| lines.iter().any(|line| line.color == ink);
            assert_eq!(has_lines(OverlayInk::Grid), grid);
            for ink in AXES {
                assert_eq!(has_lines(ink), axis);
            }
        }
    }

    #[test]
    fn statistics_follow_mesh_parts_scene_materials_and_lighting() {
        use materialcraft_engine::geom::view::SceneMaterial;

        let cube = Scene::builtin("cube");
        let mut view = View3d::default();
        let initial = statistics(&view, &cube, 0);
        assert!(initial.contains(&"Mesh subset: 0".into()) && initial.contains(&"Bounding box size: [ 100, 100, 100 ]".into()));

        let mut mesh = (*cube.mesh).clone();
        let mut half = mesh.submeshes[0].clone();
        half.count /= 2;
        mesh.submeshes[0].count = half.count;
        half.start = half.count;
        mesh.submeshes.push(half);
        view.lights[1].enabled = true;
        view.materials.push(SceneMaterial::default());
        view.environment = "sunset".into();

        let updated = statistics(&view, &Scene::new(mesh), 1);
        for line in ["\u{2003}Light: Point Light 2", "Mesh subset: 2", "Materials: 2", "Other light: 1", "\u{2003}Environment: spiaggia_di_mondello_1k.exr"] {
            assert!(updated.iter().any(|row| row == line), "{line} missing from {updated:?}");
        }
        let setup = updated.iter().position(|line| line == "Current setup:").unwrap();
        assert!(updated[..=setup].iter().all(|row| !row.starts_with(char::is_whitespace)));
        assert!(updated[setup + 1..].iter().all(|row| row.starts_with(char::is_whitespace)));
    }

    #[test]
    fn the_mesh_hides_what_is_behind_it() {
        // Looking along Z at a cube: the grid line through its middle shows only beside it
        let view = View3d { show_grid: true, yaw: 0.0, pitch: 0.0, ..View3d::default() };
        let scene = Scene::builtin("cube");
        let sight = Sight::of(&scene, &view, 1.0);

        assert!(!sight.sees(Vec3::ZERO), "the middle of the cube");
        assert!(!sight.sees(Vec3::new(0.0, 0.0, -3.0)), "a point behind the cube");
        assert!(sight.sees(Vec3::new(0.0, 0.0, 3.0)) && sight.sees(Vec3::new(3.0, 0.0, 0.0)));

        let middle = sight.place(Vec3::ZERO).unwrap();
        assert!((middle[0] - 0.5).abs() < 1e-3 && (middle[1] - 0.5).abs() < 1e-3, "the orbit point is the middle of the frame");
        let ray = sight.ray(middle);
        assert!(scene.bvh.closest(ray.origin, ray.dir, f32::MAX).is_some(), "the ray through the middle hits the cube");
    }
}

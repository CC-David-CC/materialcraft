//! Graphite marks the graph's snap positions. The picture slot puts the grid below all node layers.

use super::NodeColors;
use crate::i18n::tr;
use craft_behavior::kurbo::{Point, Vec2 as DocVec};
use craft_ui::canvas::CanvasSpace;
use craft_ui::canvas_controls::CanvasGrid;
use craft_ui::contract::Show as _;
use craft_ui::primitives::TextureCache;
use craft_ui::runtime::env::Env;
use craft_ui::style::{DataColor, StyleCx, rgba_color};
use egui::emath::GuiRounding as _;
use egui::{Color32, ColorImage, Mesh, Rect, Shape, TextureId, Ui, Vec2};

/// Preserve the existing line grids for non-Graphite themes and high contrast.
pub(crate) fn grid(ui: &mut Ui, rect: Rect, space: &CanvasSpace, step: f64, material: bool) {
    let env = Env::of(ui);
    let colors = StyleCx::of_env(ui.ctx(), &env).token_group::<NodeColors>();
    if !crate::appearance::is_graphite(&env) {
        let subdivisions = if material { 8 } else { 1 };
        let major = step * f64::from(subdivisions);
        let _ = CanvasGrid::new(tr("Grid"))
            .spacing(DocVec::new(major, major))
            .subdivisions(subdivisions)
            .color(DataColor::new(rgba_color(colors.grid())))
            .picture()
            .show_at(ui, rect);
        return;
    }

    if space.picture_slot().is_none() {
        return;
    }

    // One texture for all zooms and themes. A single shared mesh avoids a shape per dot on every hover
    let texture = TextureCache::texture(ui.ctx(), "materialcraft-snap-dot", dot_mask);
    let ink = [rgba_color(colors.grid_dot), rgba_color(colors.major_dot)];
    let key = (space.view, space.pixels_per_point, step, ink, texture);
    let id = egui::Id::unique("materialcraft-snap-grid");
    let shape = ui.data_mut(|data| {
        let held = data.get_temp_mut_or_insert_with(id, || (key, dots(space, step, ink, texture)));
        if held.0 != key {
            *held = (key, dots(space, step, ink, texture));
        }
        held.1.clone()
    });
    space.paint_picture(ui.ctx(), vec![shape]);
}

// The white disc occupies half the tile width. The extra margin leaves the filtered edge transparent
fn dot_mask() -> ColorImage {
    const SIZE: usize = 8;
    let mut image = ColorImage::filled([SIZE; 2], Color32::TRANSPARENT);
    for (i, pixel) in image.pixels.iter_mut().enumerate() {
        let dx = (i % SIZE) as f32 + 0.5 - SIZE as f32 * 0.5;
        let dy = (i / SIZE) as f32 + 0.5 - SIZE as f32 * 0.5;
        let coverage = (SIZE as f32 * 0.25 + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
        *pixel = Color32::from_white_alpha((255.0 * coverage).round() as u8);
    }
    image
}

fn dots(space: &CanvasSpace, step: f64, [minor, major]: [Color32; 2], texture: TextureId) -> Shape {
    const MIN_PITCH: f64 = 10.0;
    const MAJOR_INTERVAL: f64 = 4.0;
    const MINOR_DIAMETER: f32 = 2.25;
    const MAJOR_DIAMETER: f32 = 3.5;
    // Keep very large viewports within the same crossing budget as CanvasGrid
    const MAX_DOTS: usize = 200_000;
    let pitch = step * space.view.zoom;
    if !(pitch > 0.0 && pitch.is_finite()) {
        return Shape::Noop;
    }

    // Crossfade to every other snap point before the dots crowd together. Even the sparsest grid stays
    // anchored to the document origin, including when the user pans through negative coordinates
    let stride = (MIN_PITCH / pitch).log2().ceil().max(0.0).exp2();
    let visibility = |spacing: f64| ((spacing / MIN_PITCH - 1.0).clamp(0.0, 1.0)) as f32;
    let fine = visibility(pitch * stride);
    let mut mesh = Mesh::with_texture(texture);
    let uv = Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(1.0));
    for (interval, color, diameter) in [
        (stride * 2.0, minor.gamma_multiply(1.0 - fine), MINOR_DIAMETER),
        (stride, minor.gamma_multiply(fine), MINOR_DIAMETER),
        (MAJOR_INTERVAL, major.gamma_multiply(visibility(pitch)), MAJOR_DIAMETER),
    ] {
        if color.a() == 0 {
            continue;
        }

        let spacing = step * interval;
        let lines = CanvasGrid::new(tr("Grid")).spacing(DocVec::new(spacing, spacing)).lines(space);
        let count = lines.x.major.len().saturating_mul(lines.y.major.len());
        if count > MAX_DOTS - mesh.vertices.len() / 4 {
            continue;
        }

        mesh.reserve_vertices(count * 4);
        mesh.reserve_triangles(count * 2);
        let transform = space.view.affine();
        for &x in &lines.x.major {
            for &y in &lines.y.major {
                let center = transform * Point::new(x, y);
                let at = egui::pos2(center.x as f32, center.y as f32).round_to_pixels(space.pixels_per_point);
                mesh.add_rect_with_uv(Rect::from_center_size(at, Vec2::splat(diameter * 2.0)), uv, color);
            }
        }
    }
    Shape::mesh(mesh)
}

#[test]
fn panning_and_thinning_the_grid_only_mark_real_snap_positions() {
    use craft_behavior::CanvasView;
    use materialcraft_engine::graph_grid::snap_position;

    let step = 27;
    let viewport = Rect::from_min_size(egui::pos2(15.0, 23.0), egui::vec2(480.0, 320.0));
    for zoom in [1.25, 0.5, 0.125] {
        let view = CanvasView::new(viewport, Point::new(-49.5, 17.25), zoom);
        let space = CanvasSpace::new(view, 1.5);
        let ink = [Color32::from_white_alpha(64), Color32::from_white_alpha(128)];
        let Shape::Mesh(mesh) = dots(&space, f64::from(step), ink, TextureId::default()) else { panic!("expected visible snap points") };
        let mut near_origin = Vec::new();
        for quad in mesh.vertices.as_chunks::<4>().0 {
            let bounds = Rect::from_two_pos(quad[0].pos, quad[3].pos);
            let point = view.to_doc(bounds.center());
            let [x, y] = snap_position([point.x as f32, point.y as f32], Some(step));
            let snapped = view.to_screen(Point::new(f64::from(x), f64::from(y)));
            assert!(snapped.distance(bounds.center()) * space.pixels_per_point < 1.0);
            if y == 0.0 && x.abs() <= step as f32 {
                near_origin.push((x, bounds.width()));
            }
        }

        assert!(near_origin.iter().any(|&(x, _)| x == 0.0));
        if zoom > 1.0 {
            let neighbor = near_origin.iter().find(|&&(x, _)| x < 0.0).expect("the next snap position");
            assert!(near_origin.iter().any(|&(x, width)| x == 0.0 && width > neighbor.1));
        } else if zoom * f64::from(step) < 5.0 {
            assert!(near_origin.iter().all(|&(x, _)| x == 0.0));
        }
    }
}

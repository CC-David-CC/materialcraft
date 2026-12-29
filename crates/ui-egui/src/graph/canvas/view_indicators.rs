//! View assignments above material cards, separate from the selection and inspection marks.

use super::CanvasTopology;
use crate::{
    MaterialCraftApp,
    docking::{Panel, title_actions},
    i18n::tr,
};
use craft_behavior::IconId;
use craft_ui::{
    graph::NodeGraphResponse,
    primitives::{IconSpec, paint_icon},
    runtime::env::Env,
    style::rgba_color,
};
use egui::{Rect, Stroke, Ui, Vec2, vec2};

/// Paint in node units on a passive layer. Leave pointer hits to the canvas.
pub(super) fn paint(app: &MaterialCraftApp, ui: &Ui, canvas: Rect, zoom: f32, topology: &CanvasTopology, response: &NodeGraphResponse<()>) {
    let image = crate::view2d::active_target(app).filter(|_| app.ui.dock.is_open(Panel::View2d)).map(|(id, _)| id);
    let material = if app.ui.dock.is_open(Panel::View3d) { crate::view3d::active_material_nodes(app) } else { Default::default() };
    if image.is_none() && material.is_empty() {
        return;
    }

    let env = Env::of(ui);
    let tokens = &env.tokens;
    let layer = egui::LayerId::new(ui.layer_id().order, ui.scope_id().with("node-view-indicators"));
    ui.ctx().set_sublayer(ui.layer_id(), layer);
    let painter = ui.ctx().layer_painter(layer).with_clip_rect(canvas.intersect(ui.clip_rect()));
    let ink = rgba_color(tokens.color.text.normal);
    let fill = rgba_color(tokens.color.surface.panel);
    let edge = Stroke::new(tokens.stroke.thin * zoom, ink);
    let gap = tokens.space.gap.tight * zoom;
    let side = tokens.size.control.sm * zoom;
    let size = tokens.size.icon.sm * zoom;
    let radius = side * 0.5;
    for row in &response.collection.shown {
        let index = row.key.0 as usize;
        let Some(&(id, card)) = app.graph.rects.get(index) else { continue };
        let in_image = image == Some(id) && super::super::node_style::shows_preview(&topology.cards[index].outputs);
        let in_material = material.contains(&id);
        let label = match (in_image, in_material) {
            (true, true) => tr("Shown in the 2D and 3D views"),
            (true, false) => tr("Shown in the 2D view"),
            (false, true) => tr("Shown in the 3D view"),
            (false, false) => continue,
        };

        // Craft already uses the node description for the resolution and timings
        ui.ctx().accesskit_node_builder(row.id, |node| {
            let description = node.description().map_or_else(|| label.to_owned(), |old| format!("{old}. {label}"));
            node.set_description(description);
        });

        if app.graph.filter.matches().is_some_and(|matches| !matches.contains(&id)) {
            continue;
        }

        let mut center = card.left_top() + vec2(radius, -radius - gap);
        for (panel, shown) in [(Panel::View2d, in_image), (Panel::View3d, in_material)] {
            if shown {
                let icon = title_actions::glyph(title_actions::PanelTitleTarget::Panel(panel));
                let glyph = IconSpec::svg(IconId::new(icon)).data_color(ink.into());
                painter.circle(center, radius, fill, edge);
                paint_icon(&painter, tokens, env.direction, Rect::from_center_size(center, Vec2::splat(size)), &glyph);
                center.x += side + gap;
            }
        }
    }
}

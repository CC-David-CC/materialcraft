//! View badges above graph cards, independent of the selection outline.

use super::CanvasTopology;
use crate::{
    MaterialCraftApp,
    docking::{Panel, title_actions},
    i18n::tr,
    properties::{OwnerProperties, PinnedProperties},
};
use craft_behavior::IconId;
use craft_ui::{
    contract::{Tooltip, tooltip},
    graph::{NodeGraphResponse, NodeKind, NodeShape},
    primitives::{IconSpec, paint_icon},
    runtime::env::Env,
    style::rgba_color,
};
use egui::{Rect, Stroke, Ui, Vec2, vec2};
use materialcraft_engine::{GraphTarget, core::NodeId};

/// Resolve the same owner the inspector would pin before a canvas borrows its editor.
/// Node numbers are local to a graph and, for nested graphs, to a particular owner.
pub(crate) fn properties_node(app: &MaterialCraftApp) -> Option<NodeId> {
    if !app.ui.prefs.display_node_badges || !app.ui.dock.is_open(Panel::Properties) || app.graph.view_export.is_some() {
        return None;
    }

    let current;
    let target = if let Some(pin) = &app.pinned_properties {
        pin
    } else {
        current = PinnedProperties::capture(app)?;
        &current
    };
    let PinnedProperties::Owner(tab, owner) = target else { return None };
    if tab.target != GraphTarget::active(&app.session) {
        return None;
    }

    match (owner, &app.function_editor, &app.pattern_editor) {
        (OwnerProperties::Material(id), None, None) => Some(*id),
        (OwnerProperties::Function { target, node }, Some(editor), _) if editor.command_target().as_ref() == Some(target) => Some(NodeId(u64::from(*node))),
        (OwnerProperties::Pattern { owner, node }, None, Some(editor)) if *owner == editor.node => Some(NodeId(u64::from(*node))),
        _ => None,
    }
}

/// Function and FX-Map cards can be inspected, but material assignments refer to the outer graph.
pub(crate) fn paint_editor(
    app: &MaterialCraftApp,
    ui: &Ui,
    view: &craft_behavior::CanvasView,
    response: &NodeGraphResponse<()>,
    properties: Option<NodeId>,
    cards: &[impl NodeKind<()>],
) {
    let Some(properties) = properties.filter(|_| crate::appearance::is_graphite(&Env::of(ui))) else {
        hide_hint(ui, response);
        return;
    };

    paint_badges(app, ui, view.rect, view.zoom as f32, response, |_, id| [false, false, id == properties], |index| cards[index].shape() == NodeShape::Dot);
}

/// Advance the graph's tooltip state even on passes that skip badge painting.
pub(super) fn hide_hint(ui: &Ui, response: &NodeGraphResponse<()>) {
    tooltip::at_pointer(ui, response.collection.response.id, None, None, false);
}

pub(super) fn paint(app: &MaterialCraftApp, ui: &Ui, canvas: Rect, zoom: f32, topology: &CanvasTopology, response: &NodeGraphResponse<()>) {
    let image = crate::view2d::active_target(app).filter(|_| app.ui.dock.is_open(Panel::View2d)).map(|(id, _)| id);
    let material = if app.ui.dock.is_open(Panel::View3d) { crate::view3d::active_material_nodes(app) } else { Default::default() };
    let properties = properties_node(app);
    if image.is_none() && material.is_empty() && properties.is_none() {
        hide_hint(ui, response);
        return;
    }

    paint_badges(
        app,
        ui,
        canvas,
        zoom,
        response,
        |index, id| {
            [image == Some(id) && super::super::node_style::shows_preview(&topology.cards[index].outputs), material.contains(&id), properties == Some(id)]
        },
        |index| topology.cards[index].dot,
    );
}

/// Paint in node units on a passive layer. Leave clicks and drags to the canvas.
fn paint_badges(
    app: &MaterialCraftApp,
    ui: &Ui,
    canvas: Rect,
    zoom: f32,
    response: &NodeGraphResponse<()>,
    badges: impl Fn(usize, NodeId) -> [bool; 3],
    dot: impl Fn(usize) -> bool,
) {
    let env = Env::of(ui);
    let tokens = &env.tokens;
    let layer = egui::LayerId::new(ui.layer_id().order, ui.scope_id().with("node-view-indicators"));
    ui.ctx().set_sublayer(ui.layer_id(), layer);

    // The transformed graph can be raised above existing siblings when the canvas is recreated
    ui.ctx().move_to_top(layer);
    let painter = ui.ctx().layer_painter(layer).with_clip_rect(canvas.intersect(ui.clip_rect()));
    let ink = rgba_color(tokens.color.text.normal);
    let fill = rgba_color(tokens.color.surface.panel);
    let edge = Stroke::new(tokens.stroke.thin * zoom, ink);
    let gap = tokens.space.gap.tight * zoom;
    let side = tokens.size.control.sm * zoom;
    let size = tokens.size.icon.sm * zoom;
    let radius = side * 0.5;
    // Withhold the text during a press, including the tooltip's exit fade
    let pressed = ui.input(|i| i.pointer.any_down());
    let pointer = ui.ctx().pointer_hover_pos().filter(|at| !pressed && painter.clip_rect().contains(*at));
    let mut hint = None;
    for row in &response.collection.shown {
        let index = row.key.0 as usize;
        let Some(&(id, card)) = app.graph.rects.get(index) else { continue };
        let [in_image, in_material, inspected] = badges(index, id);
        let label = match (in_image, in_material) {
            (true, true) => Some(tr("Shown in the 2D and 3D views")),
            (true, false) => Some(tr("Shown in the 2D view")),
            (false, true) => Some(tr("Shown in the 3D view")),
            (false, false) if inspected => None,
            (false, false) => continue,
        };

        // Craft already uses the node description for the resolution and timings
        ui.ctx().accesskit_node_builder(row.id, |node| {
            let mut description = node.description().unwrap_or_default().to_owned();
            for text in [label, inspected.then(|| tr("Displayed in Properties"))].into_iter().flatten() {
                if !description.is_empty() {
                    description.push_str(". ");
                }
                description.push_str(text);
            }
            node.set_description(description);
        });

        if dot(index) || app.graph.filter.matches().is_some_and(|matches| !matches.contains(&id)) {
            continue;
        }

        let mut center = card.left_top() + vec2(radius, -radius - gap);
        for (panel, shown, tooltip) in [
            (Panel::View2d, in_image, "Displayed in 2D"),
            (Panel::View3d, in_material, "Displayed in 3D"),
            (Panel::Properties, inspected, "Displayed in Properties"),
        ] {
            if shown {
                let icon = title_actions::glyph(title_actions::PanelTitleTarget::Panel(panel));
                let glyph = IconSpec::svg(IconId::new(icon)).data_color(ink.into());
                painter.circle(center, radius, fill, edge);
                paint_icon(&painter, tokens, env.direction, Rect::from_center_size(center, Vec2::splat(size)), &glyph);
                if let Some(at) = pointer.filter(|at| at.distance(center) <= radius) {
                    hint = Some((at, tooltip));
                }
                center.x += side + gap;
            }
        }
    }

    // Registering a badge widget would intercept marquee gestures
    let hint = hint.filter(|(at, _)| !ui.ctx().layer_id_at(*at).is_some_and(|over| over.order > layer.order));
    let tip = hint.map(|(_, tooltip)| Tooltip::from(tr(tooltip).to_owned()));
    tooltip::at_pointer(ui, response.collection.response.id, tip.as_ref(), hint.map(|(at, _)| at), pressed);
}

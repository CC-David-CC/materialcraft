//! A navigation marker is anchored at the tip. The drawing, pointer target, accessibility
//! and exported extent use the same geometry, including the text to the right of the shaft.
use super::{AnnotationLayers, commit_move, select};
use crate::{
    MaterialCraftApp,
    graph::{add_node_menu, context_menu},
};
use craft_behavior::{CanvasView, IconId, kurbo::Point};
use craft_ui::{
    contract::ShowContainer as _,
    graph::AnnotationKey,
    menu::Menu,
    primitives::{IconSpec, paint_icon},
    runtime::env::Env,
};
use egui::{PointerButton, Pos2, Rect, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};

pub(crate) struct Pins {
    pub(crate) extent: Rect,
    pub(crate) picked: bool,
    pub(crate) menu: Option<Pos2>,
}

impl AnnotationLayers {
    pub(crate) fn show_pins(&self, app: &mut MaterialCraftApp, ui: &mut Ui, view: &CanvasView, material: bool) -> Pins {
        let mut result = Pins { extent: Rect::NOTHING, picked: false, menu: None };
        if self.pins.is_empty() {
            return result;
        }
        let clip = view.rect.intersect(ui.clip_rect());
        let zoom = view.zoom as f32;
        let layer = egui::LayerId::new(ui.layer_id().order, ui.scope_id().with("navigation-pins"));
        // The transformed node surface can be recreated when a dock closes. Keep the
        // marker hit regions above that surface even after the sibling order changes.
        ui.ctx().set_sublayer(ui.layer_id(), layer);
        ui.ctx().move_to_top(layer);
        let env = Env::of(ui);
        let tokens = crate::theme::Tokens::get(ui.ctx());
        let canvas = (app.session.document_id, app.session.graph, &app.graph.annotation_target);
        let mut pins = ui.new_child(UiBuilder::new().id_salt(("navigation-pins", canvas)).layer_id(layer).max_rect(view.rect));
        pins.set_clip_rect(clip);
        let ink = craft_ui::style::StyleCx::of_env(ui.ctx(), &env).ink_on(crate::graph::canvas::ground(ui)).egui();
        let mut active_drag = false;
        for pin in &self.pins {
            let key = AnnotationKey::Marker(pin.id);
            let selected = self.selected == Some(key);
            let at = Point::new(f64::from(pin.pos[0]), f64::from(pin.pos[1]));
            let tip = view.to_screen(at);
            let height = 46.0 * zoom;
            let square = Rect::from_center_size(tip - vec2(0., height / 2.), Vec2::splat(height));
            let body = Rect::from_center_size(square.center(), vec2(22.0 * zoom, height));
            let label = pins.painter().layout_no_wrap(pin.name.clone(), super::label_font(zoom), ink);
            let text = pos2(body.right(), tip.y - 10.0 * zoom - label.size().y / 2.);
            let rect = body.union(Rect::from_min_size(text, label.size()));
            let doc = rect.translate(-tip.to_vec2());
            let point = pos2(pin.pos[0], pin.pos[1]);
            result.extent = result.extent.union(Rect::from_min_max(point + doc.min.to_vec2() / zoom, point + doc.max.to_vec2() / zoom));
            app.graph.pins.push((pin.id, rect));
            if rect.intersects(clip) {
                paint_icon(pins.painter(), &env.tokens, env.direction, square, &IconSpec::svg(IconId::new("mc-navigation-marker")));
                pins.painter().galley(text, label, ink);
            }
            if material && app.graph.view_export.is_some() {
                continue;
            }
            let response = pins.interact(rect, pins.scope_id().with(pin.id), Sense::click_and_drag());
            response.widget_info(|| WidgetInfo::selected(Role::Button, pins.is_enabled(), selected, pin.name.as_str()));
            if selected || response.has_focus() {
                pins.painter().rect_stroke(
                    rect.expand(env.tokens.stroke.thin),
                    env.tokens.shape.radius.sm,
                    Stroke::new(env.tokens.stroke.thin, tokens.accent),
                    StrokeKind::Outside,
                );
            }
            let pressed = response.is_pointer_button_down_on() && response.ctx.input(|i| i.pointer.primary_pressed());
            if pressed || response.clicked() || response.secondary_clicked() {
                select(app, Some(key));
                result.picked = true;
                if response.secondary_clicked() {
                    result.menu = response.interact_pointer_pos();
                }
            }
            if response.dragged_by(PointerButton::Primary)
                && let Some(delta) = response.total_drag_delta()
            {
                app.graph.moving = Some((key, delta / zoom));
                active_drag = true;
            }
            if response.drag_stopped_by(PointerButton::Primary)
                && let Some((moving, by)) = app.graph.moving
                && moving == key
            {
                app.graph.moving = None;
                if commit_move(app, key, by) {
                    app.session.finish_edit();
                }
            }
            if material {
                if let Some(pos) = result.menu {
                    let pt = view.to_doc(pos);
                    app.graph.menu_at = pos2(pt.x as f32, pt.y as f32);
                }
                let _ = Menu::context(crate::i18n::tr("Graph context menu"), &response).show(ui, |ui, _| {
                    let items = context_menu::rows(app, None, app.graph.menu_at);
                    add_node_menu::show(ui, &items);
                });
            }
        }
        if !active_drag && matches!(app.graph.moving, Some((AnnotationKey::Marker(_), _))) {
            app.graph.moving = None;
        }
        result
    }
}

//! Placing the toolbars inside a viewport. Craft UI's grips and drop targets own the drag session.

use craft_ui::contract::{DropOperation, DropTarget, DropZone, Props as _, Show as _, ShowContainer as _};
use craft_ui::menu::Menu;
use craft_ui::primitives::{IconSpec, paint_icon};
use craft_ui::runtime::{
    drag,
    env::{Env, with_env},
    measure,
};
use craft_ui::shell::{BarGrip, OptionsBarDrag};
use craft_ui::style::{Ink, rgba_color};
use egui::emath::GuiRounding as _;
use egui::{Align, Layout, Rect, Ui, UiBuilder, Vec2};

use crate::MaterialCraftApp;
use crate::i18n::tr;

mod bar_target;
mod place;
mod toolbar;
mod toolbar_layout;

use bar_target::BarTarget;
use place::Place;
pub(crate) use toolbar::Toolbar;
pub(crate) use toolbar_layout::ToolbarLayout;

/// The grip owns the drag and its context menu offers the same placement choices to the keyboard.
pub(crate) fn grip(ui: &mut Ui, label: &'static str, across: bool, mut positions: impl FnMut(&mut Ui)) -> bool {
    let grip = with_env(
        ui,
        |scope| scope.size = Some(craft_theme::ControlSize::Sm),
        |ui| {
            // BarGrip supplies the hit target, focus and drag
            let opacity = ui.opacity();
            ui.set_opacity(0.0);
            let grip = BarGrip::new().id_salt(label).label(tr(label)).tooltip(tr(label)).show(ui);
            ui.set_opacity(opacity);
            paint_grip(ui, grip.rect, across);
            if grip.has_focus() && crate::docking::title_controls::keyboard_navigation(ui.ctx()) {
                let env = Env::of(ui);
                crate::docking::title_controls::focus_ring(&env, ui.painter(), grip.rect, env.tokens.color.text.normal);
            }
            grip
        },
    );
    Menu::context(tr(label), &grip).show(ui, |ui, _| positions(ui));

    if !drag::sourced_by(ui.ctx(), grip.id) {
        return false;
    }

    if let Some(origin) = ui.input(|input| input.pointer.press_origin()) {
        drag::amend::<OptionsBarDrag>(ui.ctx(), |drag| drag.grab = origin - grip.rect.min);
    }

    true
}

/// Six-dot grip shared by toolbars and reorderable Properties rows.
pub(crate) fn grip_icon() -> IconSpec<'static> {
    IconSpec::svg(craft_behavior::IconId::new("grip")).ink(Ink::Muted)
}

fn paint_grip(ui: &Ui, bounds: Rect, across: bool) {
    let env = Env::of(ui);

    // Snap to pixels so the dots have consistent coverage across toolbar origins
    let layer = ui.layer_id();
    let screen = ui.ctx().layer_transform_to_global(layer).unwrap_or_default();
    let corner = (screen * bounds.min).round_to_pixels(ui.ctx().pixels_per_point());
    let rect = Rect::from_min_size(screen.inverse() * corner, bounds.size());
    let first = across.then(|| ui.ctx().graphics(|graphics| graphics.get(layer).map_or(0, |list| list.next_idx().0)));
    let dots = grip_icon().data_color(rgba_color(env.tokens.color.line.grip).into());
    paint_icon(ui.painter(), &env.tokens, env.direction, rect, &dots);

    // Rotate only the grip's textured meshes in a vertical strip
    if let Some(first) = first {
        ui.ctx().graphics_mut(|graphics| {
            let list = graphics.entry(layer);
            for index in first..list.next_idx().0 {
                list.mutate_shape(egui::layers::ShapeIdx(index), |clipped| {
                    if let egui::Shape::Mesh(mesh) = &mut clipped.shape {
                        std::sync::Arc::make_mut(mesh).rotate(egui::emath::Rot2::from_angle(std::f32::consts::FRAC_PI_2), rect.center());
                    }
                });
            }
        });
    }
}

pub(crate) fn show(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    bars: &[(Toolbar, f32)],
    mut draw_bar: impl FnMut(Toolbar, &mut MaterialCraftApp, &mut Ui, bool) -> bool,
    scene: impl FnOnce(&mut MaterialCraftApp, &mut Ui),
) {
    let room = ui.available_rect_before_wrap().intersect(ui.clip_rect());
    if !room.is_positive() {
        return;
    }

    let tokens = &Env::of(ui).tokens;
    let side = tokens.size.control.sm + 2.0 * tokens.space.pad.control;
    let mut remaining = room;
    let mut moving = None;

    for &(toolbar, floating_width) in bars {
        let target = BarTarget { toolbar, room, side, rail_width: side, floating_width, dock_room: remaining };
        let place = *toolbar.place(&mut app.ui.view_toolbars);
        let rect = target.rect(place, &mut remaining);
        let dragging = if matches!(place, Place::Floating(_)) {
            floating(ui, toolbar, room, rect, |bar| draw_bar(toolbar, app, bar, false))
        } else {
            let mut bar = child(ui, rect, toolbar);
            let moving = draw_bar(toolbar, app, &mut bar, matches!(place, Place::Left | Place::Right));
            let stroke = tokens.stroke.thin;
            let edge = match place {
                Place::Bottom => Some(rect.with_max_y(rect.top() + stroke)),
                Place::Left => Some(rect.with_min_x(rect.right() - stroke)),
                Place::Right => Some(rect.with_max_x(rect.left() + stroke)),
                Place::Top | Place::Floating(_) => None,
            };
            if let Some(edge) = edge {
                let color = if crate::appearance::is_graphite(&Env::of(ui)) { tokens.color.surface.sunken } else { tokens.color.line.divider };
                bar.painter().rect_filled(edge, 0.0, rgba_color(color));
            }
            moving
        };
        if dragging {
            moving = Some(target);
        }
    }

    // The fixed row meets the canvas when the movable tools are elsewhere.
    crate::toolbar::content_divider(ui, room.with_min_y(remaining.top()));
    if remaining.is_positive() {
        scene(app, &mut child(ui, remaining, "scene"));
    }

    if let Some(target) = moving {
        let landed = drop_in(ui, room, &target);
        if let Some((place, _)) = landed {
            *target.toolbar.place(&mut app.ui.view_toolbars) = place;
            ui.ctx().request_repaint();
        }
    }

    ui.advance_cursor_after_rect(room);
}

pub(crate) fn floating_rect(room: Rect, at: [f32; 2], size: Vec2) -> Rect {
    let size = size.min(room.size());
    let offset = Vec2::from(at).max(Vec2::ZERO).min(room.size() - size);
    Rect::from_min_size(room.min + offset, size)
}

pub(crate) fn floating<R: Default>(ui: &Ui, id: impl egui::AsIdSalt, room: Rect, rect: Rect, draw: impl FnOnce(&mut Ui) -> R) -> R {
    // An overlay takes no layout space and must open its UI stages only in the drawing pass
    if measure::active(ui.ctx()) {
        return R::default();
    }

    let id = ui.scope_id().with(id);

    // An embedded window can rise above a separate area when the scene gets focus
    if ui.layer_id().order == egui::Order::Middle {
        ui.ctx().set_sublayer(ui.layer_id(), egui::LayerId::new(egui::Order::Middle, id));
    }

    egui::Area::new(id)
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .default_size(rect.size())
        .movable(false)
        .constrain_to(room)
        .show(ui.ctx(), |ui| {
            ui.set_min_size(rect.size());
            draw(&mut child(ui, rect, "bar"))
        })
        .inner
}

pub(crate) fn drop_in<T: DropTarget<OptionsBarDrag>>(ui: &Ui, room: Rect, target: &T) -> Option<T::Drop> {
    if measure::active(ui.ctx()) {
        return None;
    }

    ui.ctx().request_repaint();
    let owner = ui.scope_id().with("toolbar drop");
    egui::Area::new(owner)
        .order(egui::Order::Foreground)
        .fixed_pos(room.min)
        .default_size(room.size())
        .movable(false)
        .constrain_to(room)
        .show(ui.ctx(), |ui| {
            ui.set_min_size(room.size());
            let ctx = ui.ctx();
            let ordinal = drag::next_ordinal(ctx, owner);
            let delivered = drag::zone_target::<OptionsBarDrag, _>(ui, owner, DropZone::new(ui.layer_id(), room), target);

            // Capture the winning placement before releasing remounts the dock pane
            delivered.or_else(|| {
                let at = ui.input(|i| i.pointer.button_released(egui::PointerButton::Primary).then(|| i.pointer.interact_pos()).flatten())?;
                if !room.contains(at) || !drag::winning(ctx, owner, ordinal) || ctx.layer_id_at(at) != Some(ui.layer_id()) {
                    return None;
                }

                target.accept(&*drag::active::<OptionsBarDrag>(ctx)?, at, DropOperation::Move)
            })
        })
        .inner
}

fn child(ui: &mut Ui, rect: Rect, id: impl egui::AsIdSalt) -> Ui {
    let mut child = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect).layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(ui.clip_rect().intersect(rect));
    child
}

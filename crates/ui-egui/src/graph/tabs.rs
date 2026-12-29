//! Graph document titles in the dock caption and the detached windows of individual graph views.

use super::view_tabs;
use crate::docking::{
    title_actions::{self, PanelTitleAction, PanelTitleTarget},
    title_controls,
};
use crate::{MaterialCraftApp, i18n::tr};
use craft_ui::contract::{ShowContainer as _, ThemeScope};
use craft_ui::layout_components::Stack;
use craft_ui::primitives::{ContentPainterCx, TextRun};
use craft_ui::runtime::env::Env;
use craft_ui::style::{Ink, TypeRole};
use egui::{Align, Id, Key, Layout, Ui, UiBuilder};

pub(crate) fn title(name: &str) -> String {
    format!("{name} - {}", tr("Graph"))
}

fn caption(ui: &mut Ui, id: usize, label: &str, selected: bool, index: usize, max_width: f32) -> egui::Response {
    // Measure the same bold face and icon spacing the dock heading actually paints.
    let env = Env::of(ui);
    let pad = env.tokens.space.pad.control + env.tokens.space.gap.tight;
    let text = TextRun::new(title_controls::display_title(label)).role(TypeRole::BodyStrong);
    let width = ContentPainterCx::new(ui.painter().clone(), &env, Ink::OnPanel).with_draw(|draw| draw.layout(&text, f32::INFINITY).galley.size().x.ceil());
    let ideal = 2.0 * pad + env.tokens.size.icon.sm + env.tokens.space.pad.control + width;
    let size = egui::vec2(ideal.min(max_width.max(0.0)), env.tokens.size.panel_header);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Tab, ui.is_enabled(), label));
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_selected(selected);
        node.set_author_id(format!("graph.tabs.{id}"));
        node.set_position_in_set(index);
    });
    title_controls::heading(ui, ui.painter(), PanelTitleTarget::Graph(id), label, rect.shrink2(egui::vec2(pad, 0.0)), selected);
    if response.has_focus() && title_controls::keyboard_navigation(ui.ctx()) {
        title_controls::focus_ring(&env, ui.painter(), rect, crate::appearance::dock_title_ink(&env, true));
    }
    response.on_hover_text(label)
}

/// The title and action buttons of each tab stay together, including in a horizontally scrolled group.
pub(crate) fn strip(app: &mut MaterialCraftApp, ui: &mut Ui, views: &[(usize, String)], selected: usize) {
    title_controls::keyboard_navigation(ui.ctx());
    let env = Env::of(ui);
    let height = env.tokens.size.panel_header;
    let native = ui.ctx().viewport_id() != egui::ViewportId::ROOT && view_tabs::is_floating(app, selected);
    let sense = if native { egui::Sense::focusable_noninteractive() } else { egui::Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), sense);
    let rect = title_controls::pixel_rect(ui, ui.layer_id(), rect);
    let rail = craft_ui::style::rgba_color(crate::appearance::dock_title_fill(&env));

    // Distinguish the selected document from the graphite rail when multiple graphs share it.
    let selected_fill = craft_ui::style::rgba_color(crate::appearance::dock_tab_fill(&env, true));
    ui.painter().rect_filled(rect, 0.0, rail);

    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::TabList);
        node.set_label(tr("Graph tabs"));
        node.set_bounds(egui::accesskit::Rect { x0: rect.left().into(), y0: rect.top().into(), x1: rect.right().into(), y1: rect.bottom().into() });
        node.set_orientation(egui::accesskit::Orientation::Horizontal);
        node.set_size_of_set(views.len());
    });
    let mut row = ui.new_child(UiBuilder::new().id_salt("graph titles").max_rect(rect).accessibility_parent(response.id));
    row.set_clip_rect(row.clip_rect().intersect(rect));
    if let [(id, name)] = views {
        let title = title(name);
        let (action, edge) = title_controls::trailing(app, &mut row, PanelTitleTarget::Graph(*id), &title, rect);
        // An OS drag can consume the release that activates a title button
        if native && ui.interact(rect.with_max_x(edge), response.id.with("move"), egui::Sense::DRAG).drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }

        let face = caption(&mut row, *id, &title, true, 0, edge - rect.left());
        if let Some(action) = action.or_else(|| face.middle_clicked().then_some(PanelTitleAction::Close)) {
            title_actions::invoke(app, PanelTitleTarget::Graph(*id), action);
        } else if face.clicked() {
            view_tabs::activate(app, *id);
        }
        return;
    }

    let mut activate = None;
    let mut action = None;
    let mut responses = Vec::with_capacity(views.len());
    egui::ScrollArea::horizontal().id_salt("graph title overflow").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(
        &mut row,
        |ui| {
            let layout = if env.direction.is_rtl() { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) };
            ui.with_layout(layout, |ui| {
                ui.set_height(height);
                // The action group provides its own inset before the next tab.
                ui.spacing_mut().item_spacing.x = 0.0;
                for (index, (id, label)) in views.iter().enumerate() {
                    let active = *id == selected;
                    let title = title(label);
                    ui.push_id(id, |ui| {
                        let background = ui.painter().add(egui::Shape::Noop);
                        let tab = caption(ui, *id, &title, active, index, f32::INFINITY);
                        if tab.middle_clicked() {
                            action = Some((PanelTitleTarget::Graph(*id), PanelTitleAction::Close));
                        } else if tab.clicked() {
                            activate = Some(index);
                        } else if tab.has_focus() {
                            ui.input_mut(|input| {
                                let mut press = |key| input.consume_key(egui::Modifiers::NONE, key);
                                let forward = if env.direction.is_rtl() { Key::ArrowLeft } else { Key::ArrowRight };
                                if press(forward) {
                                    activate = Some((index + 1) % views.len());
                                } else if press(if forward == Key::ArrowLeft { Key::ArrowRight } else { Key::ArrowLeft }) {
                                    activate = Some((index + views.len() - 1) % views.len());
                                } else if press(Key::Home) {
                                    activate = Some(0);
                                } else if press(Key::End) {
                                    activate = Some(views.len() - 1);
                                }
                            });
                        }

                        let controls = ui.scope_builder(UiBuilder::new().accessibility_parent(tab.id), |ui| {
                            title_controls::show(app, ui, PanelTitleTarget::Graph(*id), &title, active, rect.height())
                        });
                        if let Some(command) = controls.inner.0 {
                            action = Some((PanelTitleTarget::Graph(*id), command));
                        }

                        let face = egui::Rect::from_x_y_ranges(ui.min_rect().x_range(), rect.y_range());
                        let over_close = crate::appearance::is_graphite(&env) && ui.rect_contains_pointer(controls.inner.1);
                        if active || (!over_close && ui.rect_contains_pointer(face)) {
                            let fill = if active { selected_fill } else { craft_ui::style::rgba_color(crate::appearance::dock_tab_fill(&env, false)) };
                            ui.painter().set(background, egui::Shape::rect_filled(face, 0.0, fill));
                        }
                        responses.push(tab);
                    });
                }
            });
        },
    );
    if let Some((target, command)) = action {
        title_actions::invoke(app, target, command);
    } else if let Some(index) = activate {
        let (id, _) = &views[index];
        if view_tabs::activate(app, *id) {
            responses[index].request_focus();
            responses[index].scroll_to_me(Some(Align::Center));
        }
    }
}

pub(crate) fn canvas(app: &mut MaterialCraftApp, ui: &mut Ui, id: usize) {
    let area = ui.available_rect_before_wrap();
    let floating = view_tabs::is_floating(app, id);
    app.ui.dock.record_graph_view(id, ui, floating);
    let focused = ui.rect_contains_pointer(area) && ui.input(|input| input.pointer.any_pressed()) || {
        ui.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::Key { pressed: true, .. } | egui::Event::AccessKitActionRequest(_))))
            && ui.memory(|memory| memory.focused()).and_then(|id| ui.ctx().read_response(id)).is_some_and(|control| {
                area.contains(control.rect.center())
                    && (control.layer_id == ui.layer_id() || ui.memory(|memory| memory.areas().parent_layer(control.layer_id) == Some(ui.layer_id())))
            })
    };

    let interactive = focused || app.view_tabs.active_id() == id;
    view_tabs::show_in(app, id, focused, |app| {
        ui.push_id(("graph view", id), |ui| {
            if !interactive {
                ui.visuals_mut().disabled_alpha = 1.0;
                ui.disable();
            }
            super::show(app, ui);
        });
    });
}

/// A detached tab uses the same title and actions as its docked presentation. Maximizing uses a separate
/// window geometry key so restoring the floating view also restores its previous size and position.
pub(crate) fn floating(app: &mut MaterialCraftApp, ui: &mut Ui, body_theme: &ThemeScope) {
    // Floating windows do not contribute to the shell's size. Opening one during measurement
    // registers its title and controls twice in the same pass, at different positions.
    if craft_ui::runtime::measure::active(ui.ctx()) || ui.is_sizing_pass() {
        return;
    }
    let detached = view_tabs::floating_ids(app);
    if detached.is_empty() {
        return;
    }

    let views = view_tabs::tabs(app);
    let panel = craft_ui::style::rgba_color(Env::of(ui).tokens.color.surface.panel);
    const INITIAL_WINDOW_FRACTION: f32 = 0.65;
    let available = ui.max_rect();
    let initial_size = available.size() * INITIAL_WINDOW_FRACTION;
    for id in detached {
        let Some((_, label, _)) = views.iter().find(|(candidate, _, _)| *candidate == id) else { continue };
        let maximized = title_actions::is_maximized(app, PanelTitleTarget::Graph(id));
        let contents = |app: &mut MaterialCraftApp, ui: &mut Ui| {
            // The title meets the graph path directly, even in a window with egui's default item spacing
            let gap = ui.spacing().item_spacing.y;
            ui.spacing_mut().item_spacing.y = 0.0;
            strip(app, ui, &[(id, label.clone())], id);
            ui.spacing_mut().item_spacing.y = gap;
            if view_tabs::is_floating(app, id) {
                Stack::new().theme(body_theme.clone()).show_at_taking_room(ui, ui.available_rect_before_wrap(), |ui, _| canvas(app, ui, id));
            }
        };

        if !cfg!(target_arch = "wasm32") && app.control.is_none() && !ui.ctx().embed_viewports() {
            let viewport = egui::ViewportId::from_hash_of(("detached graph", id));
            let builder = egui::ViewportBuilder::default()
                .with_title(title(label))
                .with_inner_size(initial_size)
                .with_min_inner_size(crate::docking::GRAPH_MIN_SIZE)
                .with_decorations(false)
                .with_resizable(true)
                .with_maximized(maximized);
            if ui
                .ctx()
                .try_show_viewport_immediate(viewport, builder, |child, _| {
                    if child.input(|input| input.viewport().close_requested()) {
                        title_actions::invoke(app, PanelTitleTarget::Graph(id), PanelTitleAction::Close);
                    } else {
                        child.painter().rect_filled(child.max_rect(), 0.0, panel);
                        contents(app, child);
                        crate::toolbar::finish(child);
                    }
                })
                .is_some()
            {
                continue;
            }
        }

        let mut window = egui::Window::new(title(label))
            .id(Id::unique(("detached graph", id, maximized)))
            .title_bar(false)
            .default_size(initial_size)
            .constrain_to(available)
            .frame(egui::Frame::window(ui.style()).inner_margin(0.0).fill(panel));
        if maximized {
            window = window.fixed_rect(available).movable(false).resizable(false);
        }
        window.show(ui.ctx(), |ui| contents(app, ui));
    }
}

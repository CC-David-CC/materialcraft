//! The four views use the same selection and project source filter.
use super::*;
use crate::{
    i18n::trf,
    theme::Tokens,
    toolbar::{dropdown, option_button},
};
use craft_behavior::IconId;
use craft_keymap::{Chord, Key};
use craft_ui::{
    menu::MenuItem,
    primitives::{ContentPainterCx, IconSpec, paint_icon},
    runtime::keys,
    style::Ink,
};
use egui::{Align2, Response, Sense, Stroke, StrokeKind, TextStyle, UiBuilder};
use materialcraft_engine::samples::CATEGORIES;

const CARD: egui::Vec2 = vec2(112.0, 160.0);
const GAP: f32 = 10.0;
const PICTURE: f32 = 70.0;
const LINE: f32 = 20.0;

fn mark(ui: &Ui, rect: Rect, name: &'static str) {
    let env = Env::of(ui);
    paint_icon(ui.painter(), &env.tokens, env.direction, rect, &IconSpec::svg(IconId::new(name)));
}

fn help_rect(ui: &Ui, rect: Rect) -> Rect {
    let side = Env::of(ui).tokens.size.control.sm.min(rect.height());
    Rect::from_center_size(pos2(rect.right() - side * 0.5, rect.center().y), egui::Vec2::splat(side))
}

fn help(ui: &mut Ui, square: Rect, id: &str, name: &str) -> Option<Response> {
    let tk = Tokens::get(ui.ctx());
    let tokens = &Env::of(ui).tokens;
    let size = tokens.size.icon.md.min(square.width());
    let marker = ui.interact(square, ui.scope_id().with(("details", id)), Sense::focusable_noninteractive());
    marker.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), name));
    ui.ctx().accesskit_node_builder(marker.id, |node| node.set_label(name));
    if marker.gained_focus() {
        marker.scroll_to_me(None);
    }
    if marker.has_focus() {
        ui.painter().rect_stroke(square, tk.radius, Stroke::new(tokens.stroke.focus, tk.accent), StrokeKind::Outside);
    }

    let symbol = if id == "name" { "?" } else { "i" };
    ui.painter().circle_filled(square.center(), size / 2.0, tk.text_dim);
    ui.painter().text(square.center(), Align2::CENTER_CENTER, symbol, TextStyle::Body.resolve(ui.style()), tk.field);

    // The panel touches the marker's padded hit area so the pointer can travel to Learn more
    let popup = marker.id.with("description");
    let panel = ui.ctx().widget_rect_last_pass(popup);
    let in_panel =
        panel.is_some_and(|panel| ui.memory(|m| m.focused()).and_then(|id| ui.ctx().widget_rect_last_pass(id)).is_some_and(|w| w.layer_id == panel.layer_id));
    let over_panel = panel.is_some_and(|panel| ui.ctx().rect_contains_pointer(panel.layer_id, panel.interact_rect));
    let active = marker.container_contains_pointer() || marker.has_focus() || over_panel || in_panel;
    let dismissed = popup.with("dismissed");
    if !active || !ui.is_rect_visible(square) {
        if ui.data(|d| d.get_temp::<bool>(dismissed).is_some()) {
            ui.data_mut(|d| d.remove::<bool>(dismissed));
        }

        return None;
    }

    if keys::take_claimed_press(ui.ctx(), popup, Chord::plain(Key::Escape)) {
        if in_panel {
            marker.request_focus();
        }
        ui.data_mut(|d| d.insert_temp(dismissed, true));
    }

    (!ui.data(|d| d.get_temp::<bool>(dismissed).unwrap_or_default())).then_some(marker)
}

fn help_panel(ui: &Ui, marker: &Response, name: &str, align: egui::RectAlign, contents: impl FnOnce(&mut Ui)) {
    const MAX_WIDTH: f32 = 285.0;
    let popup = marker.id.with("description");
    keys::capture(ui.ctx(), popup, Chord::plain(Key::Escape));
    let tokens = &Env::of(ui).tokens;
    let pad = tokens.space.pad.regular;
    let frame = crate::appearance::popup_frame(ui).inner_margin(pad);
    let width = MAX_WIDTH.min((ui.ctx().content_rect().width() - 2.0 * pad).max(0.0));
    egui::Popup::from_response(marker)
        .id(popup)
        .kind(egui::PopupKind::Tooltip)
        .sense(Sense::hover())
        .align(align)
        .frame(frame)
        .width(width)
        .max_height_from_constrain(true)
        .show(|ui| {
            ui.set_width((width - frame.total_margin().sum().x).max(0.0));
            ui.spacing_mut().item_spacing.y = tokens.space.gap.item;
            egui::ScrollArea::vertical().min_scrolled_height(0.0).auto_shrink([false, true]).show(ui, |ui| {
                let title = Text::new(name.to_owned()).role(TypeRole::BodyStrong).show(ui);
                ui.ctx().accesskit_node_builder(title.id, |node| {
                    node.set_role(egui::Role::Heading);
                    node.set_live(egui::accesskit::Live::Polite);
                });
                contents(ui);
            });
        });
}

pub(super) type Details<'a> = (Response, String, &'a CatalogEntry);

pub(super) fn show_help(ui: &mut Ui, rect: Rect, app: &MaterialCraftApp, details: Option<Details<'_>>, contents: impl FnOnce(&mut Ui)) {
    let name = tr("Graph name help");
    let marker = help(ui, help_rect(ui, rect), "name", name);
    if let Some((info, title, card)) = details
        && (info.has_focus() || marker.is_none())
    {
        let detail = if card.source.is_some() { &card.description } else { tr(&card.description) };
        help_panel(ui, &info, &title, egui::RectAlign::RIGHT_START, |ui| project_details(ui, app, card, detail));
    } else if let Some(marker) = marker {
        help_panel(ui, &marker, name, egui::RectAlign::BOTTOM_END, contents);
    }
}

fn project_details(ui: &mut Ui, app: &MaterialCraftApp, card: &CatalogEntry, detail: &str) {
    use materialcraft_engine::core::{GRAPH_TYPES, Value};
    let class = GRAPH_TYPES.iter().find(|(id, _)| *id == card.graph_type).map_or(card.graph_type.as_str(), |(_, label)| tr(label));
    Text::new(trf("Graph type · {type}", &[("type", &class)])).show(ui);
    if !detail.is_empty() {
        Text::new(detail.to_owned()).show(ui);
    }
    let output_names = |graph: &materialcraft_engine::core::Graph| {
        graph
            .nodes
            .iter()
            .filter(|node| node.def == "output")
            .filter_map(|node| match node.params.get("identifier") {
                Some(Value::Text(name)) => Some(name.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let names = match &card.source {
        Some(source) => app.session.package(source.document).ok().and_then(|p| p.graph_by_name(&source.path)).map(|(_, graph)| output_names(graph)),
        None => {
            // Keep only the text for a built-in card, without retaining the
            // graph's nodes, function bodies or textures after inspection.
            let key = ui.scope_id().with(("project-outputs", &card.id));
            let cached = ui.data(|data| data.get_temp::<String>(key));
            cached.or_else(|| {
                let package = materialcraft_engine::samples::template_package(&card.id, "Preview", 7).ok()?;
                let names = output_names(package.graphs.first()?);
                ui.data_mut(|data| data.insert_temp(key, names.clone()));
                Some(names)
            })
        }
    };
    if let Some(names) = names {
        let names = if names.is_empty() { tr("None") } else { names.as_str() };
        Text::new(trf("Outputs · {names}", &[("names", &names)])).show(ui);
    } else {
        Text::new(tr("The template could not be inspected.")).show(ui);
    }
}

fn toolbar(ui: &mut Ui, rect: Rect, draft: &mut NewGraph, cards: &[CatalogEntry]) {
    let row = |x: f32, w: f32| Rect::from_min_size(pos2(x, rect.top()), vec2(w, rect.height()));
    let mut options = vec![Entry::new(None, tr("All templates")), Entry::separator()];
    options.extend(CATEGORIES.iter().map(|&category| Entry::new(Some(category.to_owned()), tr(category))));
    let extra: std::collections::BTreeSet<_> =
        cards.iter().filter(|card| card.source.is_some() && !CATEGORIES.contains(&card.category.as_str())).map(|card| &card.category).collect();
    options.extend(extra.into_iter().map(|category| Entry::new(Some(category.clone()), category.clone())));
    let caption = Text::new(tr("Category")).role(TypeRole::BodyStrong).show_at(ui, row(rect.left(), 62.0));
    let left = caption.rect.right() + Env::of(ui).tokens.space.gap.inline;
    let _ =
        Select::new(tr("Category"), Bind::bound(&mut draft.category), &options).show_picker_at(ui, row(left, (rect.right() - left - 62.0).clamp(42.0, 200.0)));

    let menu = |ui: &mut Ui, icon: &'static str, name: &'static str, x: f32, selected: bool| {
        let button = option_button(IconSpec::svg(IconId::new(icon))).label(tr(name)).tooltip(tr(name));
        crate::toolbar::selectable_menu_tool(ui, button, selected).show_at(ui, row(x, 24.0)).response
    };
    let source = menu(ui, "mc-filter", "Project filter", rect.right() - 52.0, draft.source.is_some());
    dropdown::values(ui, tr("Project filter"), &source, |ui| {
        for (key, label) in [(None, "All projects"), (Some("bundled"), "Built-in projects"), (Some("personal"), "Personal projects")] {
            if MenuItem::new(tr(label)).check(draft.source == key).show(ui).ran {
                draft.source = key;
            }
        }
    });
    let view = menu(ui, "mc-grid", "Template view", rect.right() - 24.0, false);
    dropdown::values(ui, tr("Template view"), &view, |ui| {
        for (list, grouping, label) in
            [(false, None, "Thumbnails"), (true, None, "Compact list"), (true, Some("package"), "Packages"), (true, Some("folder"), "Directories")]
        {
            if MenuItem::new(tr(label)).check(draft.list == list && draft.grouping == grouping).show(ui).ran {
                draft.list = list;
                draft.grouping = grouping;
            }
        }
    });
}

pub(super) fn show<'a>(app: &mut MaterialCraftApp, ui: &mut Ui, rect: Rect, draft: &mut NewGraph, cards: &'a [CatalogEntry]) -> (bool, Option<Details<'a>>) {
    app.ui.new_graph_previews_pending = 0;
    let tokens = &Env::of(ui).tokens;
    let height = tokens.size.control.sm.max(21.0);
    toolbar(ui, Rect::from_min_size(rect.min, vec2(rect.width(), height)), draft, cards);
    let viewport = Rect::from_min_max(rect.min + vec2(0.0, height + tokens.space.gap.section), rect.max);
    let mut groups: Vec<(String, Vec<&CatalogEntry>)> = Vec::new();
    for card in cards.iter().filter(|card| draft.visible(card)) {
        let heading = match (draft.grouping, &card.source) {
            (Some("package"), None) => tr("Built-in projects").to_owned(),
            (Some("folder"), Some(source)) => {
                source.path.rsplit_once('/').map_or_else(|| card.section.clone(), |(folder, _)| format!("{} / {folder}", card.section))
            }
            (Some("folder"), None) => tr(&card.category).to_owned(),
            (_, Some(_)) => card.section.clone(),
            _ => tr(&card.section).to_owned(),
        };
        if let Some((_, entries)) = groups.iter_mut().find(|(label, _)| *label == heading) {
            entries.push(card);
        } else {
            groups.push((heading, vec![card]));
        }
    }
    let list = ui.interact(viewport, ui.scope_id().with("templates"), Sense::hover());
    list.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, ui.is_enabled(), tr("Project templates")));
    ui.ctx().accesskit_node_builder(list.id, |node| node.set_role(egui::accesskit::Role::List));
    let mut area = ui.new_child(UiBuilder::new().id_salt("template-scroll").max_rect(viewport).accessibility_parent(list.id));
    area.set_clip_rect(area.clip_rect().intersect(viewport));
    area.spacing_mut().item_spacing.y = 0.0;
    let scroll = &mut area.spacing_mut().scroll;
    scroll.floating = false;
    scroll.bar_width = GAP;
    scroll.bar_inner_margin = GAP * 0.5;
    scroll.bar_outer_margin = 0.0;
    let tk = Tokens::get(ui.ctx());
    area.visuals_mut().extreme_bg_color = tk.field;
    area.visuals_mut().widgets.inactive.bg_fill = tk.button_border;
    let columns = if draft.list { 1 } else { ((viewport.width() - 12.0) / (CARD.x + GAP)).floor().clamp(1.0, 4.0) as usize };
    let mut activated = false;
    let mut focus = None;
    let mut keys = Vec::new();
    let mut picked = None;
    let mut details = None;

    egui::ScrollArea::vertical()
        .id_salt((draft.grouping, draft.list, draft.source, &draft.category))
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
        .show(&mut area, |ui| {
            if groups.is_empty() {
                Text::new(tr("No templates match these filters.")).show(ui);
            }
            for (title, entries) in groups {
                if !heading(ui, &title, draft) {
                    continue;
                }
                for row in entries.chunks(columns) {
                    let height = if draft.list { LINE } else { CARD.y + GAP };
                    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                    for (column, card) in row.iter().enumerate() {
                        let rect = if draft.list { line } else { Rect::from_min_size(line.min + vec2(column as f32 * (CARD.x + GAP), 0.0), CARD) };
                        let info = if draft.list {
                            rect.shrink2(vec2(8.0, 0.0))
                        } else {
                            Rect::from_min_size(rect.min + vec2(0.0, 5.0), vec2(rect.width() - 6.0, 18.0))
                        };
                        let square = help_rect(ui, info);
                        let response = cell(app, ui, rect, card, draft, square, &mut details);
                        let at = keys.len();
                        keys.push((response.id, *card));
                        if response.has_focus() {
                            let movement = ui.input(|i| {
                                if i.key_pressed(egui::Key::ArrowRight) {
                                    1
                                } else if i.key_pressed(egui::Key::ArrowLeft) {
                                    -1
                                } else if i.key_pressed(egui::Key::ArrowDown) {
                                    columns as isize
                                } else if i.key_pressed(egui::Key::ArrowUp) {
                                    -(columns as isize)
                                } else {
                                    0
                                }
                            });
                            if movement != 0 {
                                focus = Some(at.saturating_add_signed(movement));
                            }
                        }
                        if response.gained_focus() {
                            response.scroll_to_me(None);
                        }

                        // A non-interactive marker lets egui report the click on its underlying card
                        if (response.clicked() || response.double_clicked()) && !response.interact_pointer_pos().is_some_and(|pos| square.contains(pos)) {
                            response.request_focus();
                            picked = Some(*card);
                            activated |= response.double_clicked();
                        }
                    }
                }
            }
        });
    if let Some(at) = focus
        && let Some((id, card)) = keys.get(at.min(keys.len().saturating_sub(1)))
    {
        ui.memory_mut(|m| m.request_focus(*id));
        picked = Some(*card);
    }
    if let Some(card) = picked {
        draft.choose(card);
    }
    (activated, details)
}

fn heading(ui: &mut Ui, title: &str, draft: &NewGraph) -> bool {
    let tk = Tokens::get(ui.ctx());
    let tree = draft.grouping.is_some();
    let height = if draft.list { LINE } else { 31.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let id = ui.scope_id().with(("heading", title));
    let mut expanded = !tree || ui.data(|data| data.get_temp::<bool>(id)).unwrap_or(true);
    let response = ui.interact(rect, id, if tree { Sense::click() } else { Sense::hover() });
    response.widget_info(|| egui::WidgetInfo::labeled(if tree { egui::Role::Button } else { egui::Role::Label }, ui.is_enabled(), title));
    let mut start = rect.left();
    if tree {
        if response.clicked() {
            expanded = !expanded;
            ui.data_mut(|data| data.insert_temp(id, expanded));
        }
        ui.ctx().accesskit_node_builder(response.id, |node| node.set_expanded(expanded));
        if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(rect, tk.radius, tk.row_hover);
        }
        ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, if expanded { "−" } else { "+" }, TextStyle::Body.resolve(ui.style()), tk.text);
        mark(
            ui,
            Rect::from_center_size(rect.left_center() + vec2(26.0, 0.0), vec2(16.0, 16.0)),
            if draft.grouping == Some("package") { "mc-cube" } else { "mc-folder" },
        );
        start += 42.0;
    }
    let font = if draft.list { TextStyle::Body.resolve(ui.style()) } else { TextStyle::Heading.resolve(ui.style()) };
    let label = ui.painter().text(pos2(start, rect.center().y), Align2::LEFT_CENTER, title, font, tk.text_dim);
    if !tree && label.right() + 8.0 < rect.right() {
        ui.painter().hline(label.right() + 8.0..=rect.right(), rect.center().y, Stroke::new(1.0, tk.text_dim.gamma_multiply(0.6)));
    }
    expanded
}

fn cell<'a>(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    rect: Rect,
    card: &'a CatalogEntry,
    draft: &NewGraph,
    square: Rect,
    details: &mut Option<Details<'a>>,
) -> Response {
    let selected = draft.template == card.id;
    let tk = Tokens::get(ui.ctx());
    let name = if card.source.is_some() { &card.label } else { tr(&card.label) };
    let detail = if card.source.is_some() { &card.description } else { tr(&card.description) };
    let model = materialcraft_engine::geom::view::Shader::from_id(&card.material_model).map_or_else(|| tr(&card.section), |shader| tr(shader.label()));
    let model = if model == name { tr(&card.section) } else { model };
    let label = if model.is_empty() || name == model { name.to_owned() } else { format!("{name} – {model}") };
    let response = ui.interact(rect, ui.scope_id().with(&card.id), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, &label));
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::ListItem);
        node.set_description(detail);
        node.set_selected(selected);
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let hovered = response.hovered() && !ui.rect_contains_pointer(square);
    let bg = if hovered {
        tk.row_hover
    } else if selected && draft.list {
        tk.row_selected
    } else {
        tk.field
    };
    if !draft.list || selected || hovered {
        ui.painter().rect_filled(rect, tk.radius.saturating_add(1), bg);
    }
    if response.has_focus() || selected {
        ui.painter().rect_stroke(rect, tk.radius, Stroke::new(if response.has_focus() { 2.0 } else { 1.0 }, tk.accent), StrokeKind::Inside);
    }
    let picture = if draft.list {
        let indent = if draft.grouping.is_some() { 28.0 } else { 4.0 };
        let icon = Rect::from_center_size(rect.left_center() + vec2(indent + 8.0, 0.0), vec2(16.0, 16.0));
        let text = crate::widgets::elided(ui.painter(), &label, TextStyle::Body.resolve(ui.style()).size, tk.text, rect.width() - indent - 60.0);
        ui.painter().galley(pos2(icon.right() + 6.0, rect.center().y - text.size().y * 0.5), text, tk.text);
        icon
    } else {
        let room = rect.width() - GAP;
        let mut title = egui::text::LayoutJob::simple(name.to_owned(), TextStyle::Body.resolve(ui.style()), tk.text, room);
        title.halign = egui::Align::Center;
        title.wrap.max_rows = 2;
        let title = ui.painter().layout_job(title);
        let center = pos2(rect.center().x, rect.top() + 120.0);
        ui.painter().galley(center - title.rect.center().to_vec2(), title, tk.text);
        let subtitle = if card.source.is_none() && card.section == "Standard Material" { tr(&card.section) } else { model };
        let line = crate::widgets::elided(ui.painter(), subtitle, TextStyle::Small.resolve(ui.style()).size, tk.text_dim, room);
        ui.painter().galley(pos2(rect.center().x - line.size().x / 2.0, rect.top() + 144.0 - line.size().y / 2.0), line, tk.text_dim);
        Rect::from_center_size(pos2(rect.center().x, rect.top() + 63.0), vec2(PICTURE, PICTURE))
    };
    let env = Env::of(ui);
    let cx = ContentPainterCx::new(ui.painter().clone(), &env, Ink::OnPanel);
    if let Some(source) = &card.source
        && let Ok(package) = app.session.package(source.document)
        && let Some(image) = crate::thumbs::GraphIcon::from_package(package, &source.icon)
    {
        image.paint(&cx, picture);
    } else if draft.list
        || card.source.is_some()
        || matches!(card.id.as_str(), "empty" | "scan_metal" | "scan_gloss")
        || card.capabilities.contains(&"imageInputs")
    {
        // The scan cards use the camera icon even with editable sources in their graphs
        let glyph = match card.id.as_str() {
            "empty" => "mc-new",
            "panorama" => "mc-light",
            "filter_mesh" | "generator_mesh" => "mc-wireframe",
            "filter_gray" | "filter_surface" => "mc-filter",
            "measured_metal" | "measured_gloss" | "measured" => "mc-layers",
            "scan_metal" | "scan_gloss" => "mc-camera",
            "convolution" => "mc-grid",
            _ => "mc-graph",
        };
        mark(ui, picture, glyph);
    } else if !app.thumbs.paint_template(ui, picture, &card.id) {
        app.ui.new_graph_previews_pending += 1;
    }
    let title = trf("About {name}", &[("name", &label)]);
    if let Some(marker) = help(ui, square, &card.id, &title)
        && (details.is_none() || marker.has_focus())
    {
        *details = Some((marker, title, card));
    }
    response
}

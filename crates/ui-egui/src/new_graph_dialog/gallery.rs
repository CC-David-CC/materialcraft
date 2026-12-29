//! The four views use the same selection and project source filter.
use super::*;
use crate::{
    i18n::trf,
    library,
    theme::Tokens,
    toolbar::{dropdown, option_button},
};
use craft_behavior::{IconId, MotionMode};
use craft_keymap::{Chord, Key};
use craft_ui::{
    contract::{Gap, Scroll},
    layout_components::Stack,
    list::{HueTarget, LabelLeast, ListRow, ThumbAspect},
    menu::MenuItem,
    primitives::{ContentPainterCx, IconSpec},
    runtime::{env::with_env, keys},
    style::{DataColor, StyleCx, UiTokens, rgba_color},
};
use egui::{Align2, Response, Sense, Stroke, StrokeKind, TextStyle, UiBuilder};
use materialcraft_engine::samples::CATEGORIES;

fn help_rect(ui: &Ui, rect: Rect) -> Rect {
    let side = Env::of(ui).tokens.size.control.sm.min(rect.height());
    Rect::from_center_size(pos2(rect.right() - side * 0.5, rect.center().y), egui::Vec2::splat(side))
}

fn template_info(ui: &mut Ui, square: Rect, id: &str, name: &str, visible: bool) -> Option<Response> {
    let tk = Tokens::get(ui.ctx());
    let tokens = &Env::of(ui).tokens;
    let size = tokens.size.icon.md.min(square.width());
    let marker = ui.interact(square, ui.scope_id().with(("details", id)), Sense::focusable_noninteractive());
    if visible || marker.has_focus() || marker.container_contains_pointer() {
        ui.painter().circle_filled(square.center(), size / 2.0, tk.text_dim);
        ui.painter().text(square.center(), Align2::CENTER_CENTER, "i", TextStyle::Body.resolve(ui.style()), tk.field);
    }
    help(ui, marker, name)
}

fn help(ui: &Ui, marker: Response, name: &str) -> Option<Response> {
    marker.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), name));
    ui.ctx().accesskit_node_builder(marker.id, |node| node.set_label(name));
    if marker.gained_focus() {
        marker.scroll_to_me(None);
    }
    if marker.has_focus() {
        let tk = Tokens::get(ui.ctx());
        let tokens = &Env::of(ui).tokens;
        ui.painter().rect_stroke(marker.rect, tk.radius, Stroke::new(tokens.stroke.focus, tk.accent), StrokeKind::Outside);
    }

    // Keep the details visible while the pointer moves from the marker to the scrolling panel.
    let popup = marker.id.with("description");
    let panel = ui.ctx().widget_rect_last_pass(popup);
    let in_panel =
        panel.is_some_and(|panel| ui.memory(|m| m.focused()).and_then(|id| ui.ctx().widget_rect_last_pass(id)).is_some_and(|w| w.layer_id == panel.layer_id));
    let over_panel = panel.is_some_and(|panel| ui.ctx().rect_contains_pointer(panel.layer_id, panel.interact_rect));
    let active = marker.container_contains_pointer() || marker.has_focus() || over_panel || in_panel;
    let dismissed = popup.with("dismissed");
    if !active || !ui.is_rect_visible(marker.rect) {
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

fn template_panel(ui: &Ui, app: &MaterialCraftApp, (marker, name, card): Details<'_>) {
    const MAX_WIDTH: f32 = 285.0;
    let popup = marker.id.with("description");
    keys::capture(ui.ctx(), popup, Chord::plain(Key::Escape));
    let tokens = &Env::of(ui).tokens;
    let pad = tokens.space.pad.regular;
    let frame = crate::appearance::popup_frame(ui);
    let width = MAX_WIDTH.min((ui.ctx().content_rect().width() - 2.0 * pad).max(0.0));
    egui::Popup::from_response(&marker)
        .id(popup)
        .kind(egui::PopupKind::Tooltip)
        .sense(Sense::hover())
        .align(egui::RectAlign::RIGHT_START)
        .frame(frame)
        .width(width)
        .max_height_from_constrain(true)
        .show(|ui| {
            ui.set_width((width - frame.total_margin().sum().x).max(0.0));
            ui.spacing_mut().item_spacing.y = tokens.space.gap.item;
            Stack::new().fill_width().scroll(Scroll::vertical()).show(ui, |ui, _| {
                let title = Text::new(name.to_owned()).role(TypeRole::BodyStrong).show(ui);
                ui.ctx().accesskit_node_builder(title.id, |node| {
                    node.set_role(egui::Role::Heading);
                    node.set_live(egui::accesskit::Live::Polite);
                });
                let detail = if card.source.is_some() { &card.description } else { tr(&card.description) };
                project_details(ui, app, card, detail);
            });
        });
}

type Details<'a> = (Response, String, &'a CatalogEntry);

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
    let mut options = vec![Entry::new(None, tr("All templates"))];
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
        for (list, grouping, label) in [
            (false, None, "Thumbnails"),
            (true, None, "Compact list"),
            (true, Some(TemplateGrouping::Package), "Packages"),
            (true, Some(TemplateGrouping::Directory), "Directories"),
        ] {
            if MenuItem::new(tr(label)).check(draft.list == list && draft.grouping == grouping).show(ui).ran {
                draft.list = list;
                draft.grouping = grouping;
            }
        }
    });
}

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, rect: Rect, draft: &mut NewGraph, cards: &[CatalogEntry]) -> bool {
    app.ui.new_graph_previews_pending = 0;
    let env = Env::of(ui);
    let tokens = &env.tokens;
    let mut pane = ui.new_child(UiBuilder::new().id_salt("template-pane").max_rect(rect));
    pane.set_clip_rect(rect.intersect(ui.ctx().content_rect()));
    let ui = &mut pane;
    let edge = tokens.stroke.thin;
    let ink = crate::appearance::panel_divider(&env);
    let divider = rect.with_min_x(rect.right() - edge);
    ui.painter().rect_filled(divider, 0, ink);
    let panel = rect.with_max_x(divider.left());
    let height = tokens.size.control.sm.max(21.0);
    let tools = panel.shrink2(vec2(tokens.space.pad.dialog, tokens.space.pad.regular + tokens.space.gap.row));
    let bar = tools.with_max_y(tools.top() + height);
    toolbar(ui, bar, draft, cards);
    let canvas = panel.with_min_y(bar.bottom() + tokens.space.gap.section);
    let rule = Rect::from_x_y_ranges(panel.x_range(), canvas.top() - edge..=canvas.top());
    ui.painter().rect_filled(rule, 0, ink);

    // Keep a scrolled row from painting over the rounded corner of the dialog
    let corner = UiTokens::corner(tokens.shape.radius.surface - edge);
    let bottom = canvas.with_min_y(canvas.bottom() - f32::from(corner.sw));
    let rounding = egui::CornerRadius { sw: corner.sw, ..egui::CornerRadius::ZERO };
    ui.painter().rect_filled(bottom, rounding, rgba_color(tokens.color.surface.canvas));
    let viewport = canvas.with_max_y(bottom.top());
    let (activated, details) = library::asset_pane(ui, viewport, |ui| templates(app, ui, viewport, draft, cards));
    if let Some(details) = details {
        template_panel(ui, app, details);
    }
    activated
}

fn templates<'a>(app: &mut MaterialCraftApp, ui: &mut Ui, viewport: Rect, draft: &mut NewGraph, cards: &'a [CatalogEntry]) -> (bool, Option<Details<'a>>) {
    let env = Env::of(ui);
    let tokens = &env.tokens;
    let mut groups: Vec<(String, Vec<&CatalogEntry>)> = Vec::new();
    for card in cards.iter().filter(|card| draft.visible(card)) {
        let heading = match (draft.grouping, &card.source) {
            (Some(TemplateGrouping::Package), None) => tr("Built-in projects").to_owned(),
            (Some(TemplateGrouping::Directory), Some(source)) => {
                source.path.rsplit_once('/').map_or_else(|| card.section.clone(), |(folder, _)| format!("{} / {folder}", card.section))
            }
            (Some(TemplateGrouping::Directory), None) => tr(&card.category).to_owned(),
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
    let cx = StyleCx::of_env(ui.ctx(), &env);
    let tile = library::large_tile(ui);
    let control = cx.control();
    let indent = control.pad_x + 2.0 * control.icon + control.gap;
    let gap = tokens.space.gap.stack;
    let available = (viewport.width() - cx.scroll_bar().thickness - indent - gap).max(1.0);
    let columns = if draft.list { 1 } else { ((available + gap) / (tile.x + gap)).floor().max(1.0) as usize };
    let tile = tile - egui::Vec2::splat((tile.x - available).max(0.0));
    let mut activated = false;
    let mut focus = None;
    let mut keys = Vec::new();
    let mut picked = None;
    let mut details = None;

    Stack::new().id_salt((draft.grouping, draft.list, draft.source, &draft.category)).fill().gap(Gap::None).scroll(Scroll::vertical()).show_at(
        &mut area,
        viewport,
        |ui, body| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if groups.is_empty() {
                Text::new(tr("No templates match these filters.")).show(ui);
            }
            for (title, entries) in &groups {
                if !heading(ui, title, draft) {
                    continue;
                }
                let mut rows = entries.chunks(columns).peekable();
                while let Some(row) = rows.next() {
                    let height = if draft.list { library::LIST_ROW } else { tile.y + gap };
                    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                    let content = line.with_min_x(line.left() + indent);
                    for (column, card) in row.iter().enumerate() {
                        let rect = if draft.list { line } else { Rect::from_min_size(content.min + vec2(column as f32 * (tile.x + gap), 0.0), tile) };
                        let info = if draft.list {
                            rect.shrink2(vec2(gap, 0.0))
                        } else {
                            rect.shrink(tokens.space.gap.tight).with_max_y(rect.top() + tokens.size.control.sm)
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
                            body.reveal_widget(&response);
                        }

                        // A non-interactive marker lets egui report the click on its underlying card
                        if (response.clicked() || response.double_clicked()) && !response.interact_pointer_pos().is_some_and(|pos| square.contains(pos)) {
                            response.request_focus();
                            picked = Some(*card);
                            activated |= response.double_clicked();
                        }
                    }

                    // Paint the tree guide above the full-width row fill, like the Explorer
                    let start = line.left() + control.pad_x + control.icon * 0.5;
                    let selected = draft.list && row.first().is_some_and(|card| card.id == draft.template);
                    let ink = if selected { tokens.color.text.on_selected } else { tokens.color.line.control_edge };
                    let stroke = Stroke::new(tokens.stroke.thin, rgba_color(ink));
                    crate::sidebar::branch(ui.painter(), line, start, control.icon * 1.4, rows.peek().is_some(), stroke);
                }
            }
            if let Some((marker, _, _)) = &details
                && marker.gained_focus()
            {
                body.reveal_widget(marker);
            }
        },
    );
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
    let env = Env::of(ui);
    let style = StyleCx::of_env(ui.ctx(), &env);
    let control = style.control();
    let height = style.tree_row_height();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let id = ui.scope_id().with(("heading", title));
    let mut expanded = ui.data(|data| data.get_temp::<bool>(id)).unwrap_or(true);
    // Keep the Library tree's edge-to-edge row, with one disclosure action across the entire heading.
    let icon = if draft.grouping == Some(TemplateGrouping::Package) { "mc-cube" } else { "mc-folder" };
    let colors = &env.tokens.color;
    let row = ListRow::new(title.to_owned()).id(id).icon(IconSpec::svg(IconId::new(icon))).group(expanded).disclosure_by_host().label_least(LabelLeast::Short);
    let row = if crate::appearance::is_graphite(&env) { row.hue(DataColor::new(rgba_color(colors.text.muted)), HueTarget::Icon) } else { row.strong(true) };
    // Category navigation responds immediately even inside the animated asset pane.
    let response = with_env(ui, |env| env.motion = Some(MotionMode::Off), |ui| row.show_at(ui, rect)).response;
    if response.clicked() {
        expanded = !expanded;
        ui.data_mut(|data| data.insert_temp(id, expanded));
    }
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::Role::Button);
        node.set_expanded(expanded);
    });
    let accent = rgba_color(colors.accent.fill);
    let rtl = env.view().direction().is_rtl();
    let offset = vec2(control.pad_x + control.icon * 0.5, 0.0);
    let center = if rtl { rect.right_center() - offset } else { rect.left_center() + offset };
    let r = control.icon * 0.25;
    let points = [vec2(-r, -r * 0.5), vec2(0.0, r * 0.5), vec2(r, -r * 0.5)];
    let chevron = points.map(|v| {
        center
            + if expanded {
                v
            } else if rtl {
                vec2(-v.y, v.x)
            } else {
                vec2(v.y, -v.x)
            }
    });
    ui.painter().add(egui::Shape::line(chevron.to_vec(), Stroke::new(crate::sidebar::DISCLOSURE_STROKE, accent)));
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
    let name = if card.source.is_some() { &card.label } else { tr(&card.label) };
    let detail = if card.source.is_some() { &card.description } else { tr(&card.description) };
    let model = materialcraft_engine::geom::view::Shader::from_id(&card.material_model).map_or_else(|| tr(&card.section), |shader| tr(shader.label()));
    let model = if model == name { tr(&card.section) } else { model };
    let label = if model.is_empty() || name == model { name.to_owned() } else { format!("{name} – {model}") };
    let id = ui.scope_id().with(&card.id);
    let response = if draft.list {
        let row = ListRow::new(label.clone())
            .id(id)
            .depth(1)
            .description(detail)
            .selected(selected)
            .trailing_space(option_button(IconSpec::svg(IconId::new("mc-info"))));
        let response = library::asset_row(row, |cx, rect| picture(app, cx, rect, card, true)).show_at(ui, rect).response;

        // Indentation reserves room for the guide, while the project gallery remains a list
        ui.ctx().accesskit_node_builder(response.id, |node| node.set_role(egui::accesskit::Role::ListItem));
        response
    } else {
        // The Library tile paints hover and selection over an otherwise transparent surface.
        let tokens = &Env::of(ui).tokens;
        ui.painter().rect_filled(rect, UiTokens::corner(tokens.shape.radius.control), library::template_fill(&tokens.color));
        library::asset_tile(name.to_owned())
            .id(id)
            .accessible_name(label.clone())
            .description(detail)
            .selected(selected)
            .thumb(ThumbAspect::SQUARE, |cx, rect| picture(app, cx, rect, card, false))
            .show_at(ui, rect)
            .response
    };
    if !ui.is_rect_visible(rect) {
        return response;
    }

    // Leave the picture clear at rest, keeping the info target reachable by Tab
    let title = trf("About {name}", &[("name", &label)]);
    let show_info = draft.list || response.hovered() || response.has_focus();
    if let Some(marker) = template_info(ui, square, &card.id, &title, show_info)
        && (details.is_none() || marker.has_focus())
    {
        *details = Some((marker, title, card));
    }
    response
}

fn picture(app: &mut MaterialCraftApp, cx: &ContentPainterCx, picture: Rect, card: &CatalogEntry, list: bool) {
    if let Some(source) = &card.source
        && let Ok(package) = app.session.package(source.document)
        && let Some(image) = crate::thumbs::GraphIcon::from_package(package, &source.icon)
    {
        image.paint_tile(cx, picture);
    } else if list || card.source.is_some() || matches!(card.id.as_str(), "empty" | "scan_metal" | "scan_gloss") || card.capabilities.contains(&"imageInputs") {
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
        library::asset_glyph(cx, picture, IconId::new(glyph));
    } else if !app.thumbs.paint_template(cx, picture, &card.id) {
        app.ui.new_graph_previews_pending += 1;
    }
}

use super::NodePalette;
use crate::toolbar::dropdown::Picker as _;
use crate::toolbar::{dropdown, option_button, option_toggle};
use crate::{MaterialCraftApp, i18n::tr};
use craft_behavior::DocKey;
use craft_behavior::IconId;
use craft_behavior::overlay::MinWidth;
use craft_ui::dialog::{Alert, HostedAlert};
use craft_ui::runtime::env::{Env, WindowKey, with_values};
use craft_ui::runtime::focus::{self, FocusPolicy, FocusTarget, Initial};
use craft_ui::shell::WindowDialogs;
use craft_ui::{
    bars::{BarItem, BarItems},
    canvas::{ViewCommands, ViewRequest},
    choice::Checkbox,
    contract::{Bind, Entry, Gap, LeastWidth, POPUP_PAD, PopupKind, Props as _, Show as _, ShowContainer as _, Sizing, Trigger, overlay::Anchor, pad_of},
    display::{Divider, Shade, Text},
    layout_components::{Row, Stack},
    menu::{Menu, MenuItem},
    pickers::{Select, SelectLook},
    popover::Popover,
    primitives::IconSpec,
    runtime::commands::CommandRef,
    style::{DataColor, GlyphRole, rgba_color},
    text::TextField,
};
use materialcraft_engine::core::{DEFAULT_PARENT_SIZE, MAX_SIZE_LOG2, MIN_SIZE_LOG2};
use serde_json::json;

/// The align and distribute modes of the alignment tools, in the toolbar's order.
pub(super) const ALIGN_MODES: [&str; 8] = ["left", "hcenter", "right", "top", "vcenter", "bottom", "hdistribute", "vdistribute"];

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut egui::Ui) {
    let function = app.function_editor.is_some();
    let pattern = !function && crate::pattern::active(app);
    let selection = selection(app, function, pattern);
    let center = crate::annotation::camera(app).center;

    {
        // The bar holds both callbacks but runs them separately
        let shared = std::cell::RefCell::new(&mut *app);
        let _ = crate::toolbar::tools("Graph tools").trailing(|ui, _| trailing(&mut shared.borrow_mut(), ui, pattern)).show(ui, |ui, _| {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| graph_tools(&mut shared.borrow_mut(), ui));
        });
    }

    if !app.ui.prefs.show_node_toolbar || function {
        // Discard the import menu when its anchor is hidden
        app.graph.import_menu = None;
    }

    let prefs = &app.ui.prefs;
    if !prefs.show_node_toolbar && (function || pattern || !prefs.show_parent_toolbar) && !prefs.show_align_tools {
        return;
    }

    let annotations = vec![
        ("mc-pin", CommandRef::with_params("graph.pin.add", json!({"at": [center.x as f32, center.y as f32]})), "Pin"),
        ("mc-comment", CommandRef::with_params("graph.comment.add", json!({})), "Comment"),
        ("mc-frame", CommandRef::with_params("graph.frame.add", annotation_frame(app, &selection)), "Frame"),
    ];
    if !pattern {
        super::quick_strip::show(app, ui, annotations);
        return;
    }

    let show_nodes = app.ui.prefs.show_node_toolbar;
    let bar = crate::toolbar::tools("Quick nodes");
    let _ = bar.trailing(|ui, _| node_tools(app, ui)).show(ui, |ui, _| {
        if show_nodes {
            super::quick_strip::pattern(ui, &annotations);
        }
    });
}

/// The search field that Find nodes (`ui.graph.find`, Ctrl+F) focuses in every editor.
const SEARCH_FIELD: DocKey = DocKey::new("materialcraft.graph-search");
/// The characters the search field is wide, about 250 points.
const SEARCH_CHARS: u16 = 34;

fn search_field_id(app: &MaterialCraftApp) -> egui::Id {
    egui::Id::unique((SEARCH_FIELD, app.view_tabs.active_id()))
}

/// The field owns arrow keys while editing. Route Alt+Down to its variable list before the text editor takes the key.
pub(crate) fn variables_shortcut(app: &mut MaterialCraftApp, ctx: &egui::Context, raw: &egui::RawInput) {
    // The menu bar must see the Down press too, so releasing Alt ends a chord instead of focusing File.
    let shortcut = raw.events.iter().any(|event| {
        matches!(event, egui::Event::Key {
        key: egui::Key::ArrowDown, pressed: true, repeat: false, modifiers, ..
    } if *modifiers == egui::Modifiers::ALT)
    });
    if shortcut && focus::is_focused(ctx, search_field_id(app)) {
        app.graph.variables_open = true;
        app.graph.focus_first_variable = true;
    }
}

/// The graph search field at the end of row 1, with its variable list, Node type filter and search options. While it holds text or the
/// filter a type, the nodes that do not match fade on the canvas, as the text is typed (`graph_filter`); the view and the
/// selection stay as they are.
fn graph_search(app: &mut MaterialCraftApp, ui: &mut egui::Ui) {
    let navigate = app.function_editor.is_some() || app.pattern_editor.is_some();
    Row::new().gap(Gap::None).show(ui, |ui, _| {
        let found = app.graph.filter.matches().map(std::collections::HashSet::len);
        let field_id = search_field_id(app);
        let mut field = TextField::search(tr("Search in the graph"), Bind::bound(&mut app.graph.filter.text))
            .id(field_id)
            .doc_key(SEARCH_FIELD)
            .placeholder(tr("Search"))
            .width_chars(SEARCH_CHARS)
            .tooltip(tr("Search in the graph a node name, a variable or a UID"));
        if navigate {
            field = field.submits().tooltip(tr("Search for a node name, variable or UID. Press Enter to find the next match."));
        }

        if let Some(count) = found {
            // Fading alone would not tell a screen reader what the search found
            field = field.description(format!("{count} {}", tr("matching node(s)")));
        }

        if crate::appearance::is_graphite(&Env::of(ui)) {
            field = field.trailing_arrow();
        }
        let field = field.show(ui);
        if navigate && field.submitted {
            super::find::submit(app, ui.ctx());
        }
        variable_menu(app, ui, &field.response);
    });
    if app.graph.focus_search && focus::request(ui.ctx(), FocusTarget::Doc(SEARCH_FIELD)) {
        app.graph.focus_search = false;
    }

    let filtered = app.graph.filter.kind.is_some();
    let label = tr("Node type");
    let filter = option_button(IconSpec::svg(IconId::new("mc-filter"))).label(label).tooltip(label);
    let button = crate::toolbar::selectable_menu_tool(ui, filter, filtered).show(ui);
    dropdown::values(ui, label, &button.response, |ui| {
        if MenuItem::new(tr("All")).check(!filtered).show(ui).ran {
            app.graph.filter.kind = None;
        }

        for (def, name) in node_types(app) {
            if MenuItem::new(name).check(app.graph.filter.kind.as_deref() == Some(def)).show(ui).ran {
                app.graph.filter.kind = Some(def.to_owned());
            }
        }
    });
    let options = tr("Search options");
    let button = menu_button(ui, tool_icon("mc-menu"), options);
    dropdown::show(ui, options, &button, |ui| {
        let prefs = &mut app.ui.prefs;
        for (text, on) in [("Search in recursive mode", &mut prefs.search_recursive), ("Search in fuzzy mode", &mut prefs.search_fuzzy)] {
            if MenuItem::new(tr(text)).check(*on).show(ui).ran {
                *on = !*on;
            }
        }
    });
}

const SEARCH_ARROW: craft_theme::CustomVariant =
    craft_theme::CustomVariant::new::<craft_ui::buttons::icon_button::IconButtonStyleKey>("materialcraft.search-variables", |tokens| {
        let mut look = craft_theme::Variant::GHOST.resolve(tokens);
        look.edge = None;
        look.fill.rest = craft_theme::Rgba::TRANSPARENT;
        look.fill.hover = look.fill.rest;
        look.fill.pressed = look.fill.rest;
        look.fill.disabled = look.fill.rest;
        look
    });

/// The arrow at the search field's end, which Alt+Down in the field presses too, and the list it opens: the variables
/// built into the active editor's finder. A pick becomes the search.
fn variable_menu(app: &mut MaterialCraftApp, ui: &mut egui::Ui, field: &egui::Response) {
    let label = tr("Variables");
    let env = Env::of(ui);
    let arrow = if crate::appearance::is_graphite(&env) {
        // The field reserves its trailing slot after the clear button. Keep the menu button inside
        // its frame, with its own accessible name and keyboard stop.
        let square = dropdown::arrow_slot(&env, field.rect);
        let glyph = dropdown::arrow_face(ui.painter(), &env, field, square, app.graph.variables_open);
        let button = option_button(glyph)
            .label(label)
            .tooltip(label)
            .variant(craft_theme::Variant::Custom(SEARCH_ARROW))
            .selected(app.graph.variables_open)
            .popup(PopupKind::Menu);
        // Keep the real button's selection and keyboard ring above the shared arrow backing
        with_values(
            ui,
            |values| {
                values.set(craft_ui::buttons::ActiveLook::Bare);
            },
            |ui| button.show_at(ui, square),
        )
    } else {
        option_button(tool_icon("mc-chevron")).label(label).tooltip(label).selected(app.graph.variables_open).popup(PopupKind::Menu).show(ui)
    };
    if arrow.clicked() {
        app.graph.variables_open = !app.graph.variables_open;
        app.graph.focus_first_variable = app.graph.variables_open;
    }

    if !app.graph.variables_open {
        return;
    }

    let mut open = true;
    let bounds = field.rect.union(arrow.response.rect);
    let inner_width = (bounds.width() - 2.0 * pad_of(&Env::of(ui).tokens, POPUP_PAD)).round() as u16;
    let mut picked = None;
    let shown = Popover::new(label, Bind::bound(&mut open))
        .pad(POPUP_PAD)
        .overlay(|_| {
            craft_ui::menu::layer(false)
                .opened_by(field, Trigger::Manual)
                .opener_anchor(Anchor::Rect(bounds))
                .min_width(MinWidth::Anchor)
                .focus(FocusPolicy::MENU.initial(Initial::Default))
        })
        .show(ui, |ui, _| {
            dropdown::body(ui, Stack::new().least_width(LeastWidth::Points(inner_width)), |ui| {
                Menu::inline(label).sizing(Sizing::FillWidth).show(ui, |ui, _| {
                    let target = super::graph_filter::target(app);
                    for (index, name) in materialcraft_engine::finder_variables(&app.session, target.as_ref()).into_iter().enumerate() {
                        let row = MenuItem::new(name);
                        let row = if index == 0 { row.default_stop() } else { row };
                        let shown = row.show(ui);
                        if index == 0 && app.graph.focus_first_variable {
                            let id = shown.response.id;
                            if focus::is_focused(ui.ctx(), id) {
                                app.graph.focus_first_variable = false;
                            } else {
                                focus::request(ui.ctx(), FocusTarget::Id(id));
                            }
                        }
                        if shown.ran {
                            picked = Some(name);
                        }
                    }
                });
            });
        });
    app.graph.variables_open = open && shown.output.closed.is_none() && picked.is_none();
    if let Some(name) = picked {
        app.graph.filter.text = name.to_owned();
        app.graph.focus_search = true;
    }
}

/// The node types of the open graph, by their names, for the Node type filter.
fn node_types(app: &MaterialCraftApp) -> Vec<(&'static str, &'static str)> {
    let mut types = std::collections::BTreeMap::new();
    if app.function_editor.is_some() {
        types.insert("instance", tr("Instance"));
        for def in materialcraft_engine::nodes::function::FUNCTIONS {
            types.insert(def.id, tr(def.label));
        }
    } else if app.pattern_editor.is_some() {
        // A search criterion even though no current pattern node has this type.
        types.insert("multi_switch", tr("Multi-switch"));
        for kind in materialcraft_engine::core::PatternNodeKind::ALL {
            types.insert(kind.native_id(), tr(kind.label()));
        }
    } else {
        types.insert("graph_instance", tr("Instance"));
        for def in materialcraft_engine::nodes::catalog().iter().filter(|def| def.id != "dot") {
            let kind = materialcraft_engine::NodeSearch::material_type_id(def.id);
            types.entry(kind).or_insert_with(|| tr(if kind == "input" { "Input" } else { def.label }));
        }
    }

    let mut types: Vec<_> = types.into_iter().collect();
    types.sort_by_cached_key(|(_, label)| label.to_lowercase());
    types
}

/// The Bitmap or SVG quick button's menu opens at the pointer.
pub(super) fn import_menu(app: &mut MaterialCraftApp, ui: &mut egui::Ui, strip: &egui::Response) {
    let Some(vector) = app.graph.import_menu else { return };
    let mut open = true;
    let mut from_file = false;
    let shown = Menu::new(tr(if vector { "SVG" } else { "Bitmap" }))
        .opened_by(strip, Trigger::Manual)
        .open(Bind::bound(&mut open))
        .anchor(Anchor::Pointer)
        .show(ui, |ui, _| {
            from_file = MenuItem::new(tr("From file...")).show(ui).ran;
        });
    if from_file || !open || shown.output.closed.is_some() {
        app.graph.import_menu = None;
    }

    if from_file {
        crate::windows::import_node(app, vector);
    }
}

/// Row 1, in the reference order: frame, zoom, the view and display tools, the toolbar toggles and the graph tools.
fn graph_tools(app: &mut MaterialCraftApp, ui: &mut egui::Ui) {
    let icon = |name: &'static str| IconSpec::svg(IconId::new(name));
    let frame = tr("Focus the view on the selection or on the whole scene if the selection is empty");
    if option_button(icon("mc-focus")).label(frame).tooltip(frame).show(ui).clicked() {
        // Include frames when fitting the whole scene
        let function = app.function_editor.is_some();
        let pattern = !function && crate::pattern::active(app);
        let fit = if selection(app, function, pattern).is_empty() { ViewCommands::FitOnScreen } else { ViewCommands::FitLayers };
        super::actions::request_view(app, ViewRequest::Command(fit));
    }

    let zoom = tr("Reset zoom to 1");
    if option_button(icon("mc-one")).label(zoom).tooltip(zoom).show(ui).clicked() {
        super::actions::request_view(app, ViewRequest::Command(ViewCommands::ActualPixels));
    }

    let export = tr("Export the full graph view at 1:1 resolution");
    option_button(icon("mc-camera")).command("ui.graph.exportView").label(export).tooltip(export).show(ui);
    information_menu(app, ui);
    Divider::vertical().show(ui);
    let prefs = &mut app.ui.prefs;
    toolbar_toggle(ui, "Node toolbar", "mc-flow", &mut prefs.show_node_toolbar);
    toolbar_toggle(ui, "Parent toolbar", "mc-copy", &mut prefs.show_parent_toolbar);
    link_mode_menu(ui);
    Divider::vertical().show(ui);
    reset_menu(app, ui);
    tools_menu(app, ui);
    remove_unused_menu(app, ui);
    toolbar_toggle(ui, "Node alignment tools", "mc-alignment", &mut app.ui.prefs.show_align_tools);
}

/// A row-1 toggle that shows or hides a group of row 2, named and tooltipped `label`.
fn toolbar_toggle(ui: &mut egui::Ui, label: &'static str, icon: &'static str, shown: &mut bool) {
    let label = tr(label);
    option_toggle(label, shown, tool_icon(icon)).tooltip(label).show(ui);
}

/// A row-1 icon.
fn tool_icon(name: &'static str) -> IconSpec<'static> {
    IconSpec::svg(IconId::new(name))
}

/// A row-1 button that opens its menu, an arrow at its corner: `icon`, named and tooltipped `label`.
fn menu_button(ui: &mut egui::Ui, icon: IconSpec<'static>, label: &'static str) -> egui::Response {
    let button = crate::toolbar::menu_tool(ui, option_button(icon).label(label).tooltip(label));
    button.show(ui).response
}

/// Information: what the graph's node cards show.
fn information_menu(app: &mut MaterialCraftApp, ui: &mut egui::Ui) {
    let label = tr("Information");
    let material = material_graph(app);
    let badges = material && crate::appearance::is_graphite(&Env::of(ui));
    let button = menu_button(ui, tool_icon("mc-info"), label);
    dropdown::show(ui, label, &button, |ui| {
        let prefs = &mut app.ui.prefs;
        let mut option = |text: &'static str, on: &mut bool| {
            if MenuItem::new(tr(text)).check(*on).show(ui).ran {
                *on = !*on;
            }
        };
        option("Display connector name", &mut prefs.display_connector_names);
        if material {
            option("Display node format", &mut prefs.display_node_format);
            option("Display timings", &mut prefs.display_timings);
        }
        if badges {
            option("Display node badges", &mut prefs.display_node_badges);
        }
    });
}

fn link_mode_menu(ui: &mut egui::Ui) {
    let label = tr("Link creation mode");
    let icon = tool_icon("mc-link-mode");
    let icon = if crate::appearance::is_graphite(&Env::of(ui)) { icon } else { icon.data_color(DataColor::new(rgba_color(NodePalette::of(ui).material.link))) };
    let button = menu_button(ui, icon, label);
    dropdown::values(ui, label, &button, |ui| {
        let _ = MenuItem::new(tr("Standard")).radio_mark(true).show(ui);
    });
}

/// Reset all drops the computed node images and timings and computes the graph again.
fn reset_menu(app: &mut MaterialCraftApp, ui: &mut egui::Ui) {
    let label = tr("Reset");
    let button = menu_button(ui, tool_icon("mc-timing"), label);
    let mut reset = false;
    let graph = app.session.graph().is_ok();
    dropdown::show(ui, label, &button, |ui| {
        reset = MenuItem::new(tr("Reset all")).enabled(graph).show(ui).ran;
    });
    if reset {
        app.run("graph.resetComputed", json!({}));
    }
}

/// Whether the open editor shows a material graph, the graph the clean-up commands work on.
fn material_graph(app: &MaterialCraftApp) -> bool {
    app.function_editor.is_none() && !crate::pattern::active(app) && app.session.graph().is_ok_and(|graph| graph.function.is_none())
}

/// Remove unused nodes: the nodes that feed no output, in this graph only or also in its parameter functions
/// (`graph.removeUnused`). A message box tells how many went; the Console lists them.
fn remove_unused_menu(app: &mut MaterialCraftApp, ui: &mut egui::Ui) {
    let label = tr("Remove unused nodes");
    let button = menu_button(ui, tool_icon("mc-broom"), label);
    let material = material_graph(app);
    let mut functions = None;
    dropdown::show(ui, label, &button, |ui| {
        dropdown::heading(ui, label);
        if MenuItem::new(tr("This graph only")).enabled(material).show(ui).ran {
            functions = Some(false);
        }

        if MenuItem::new(tr("This graph and parameter functions")).enabled(material).show(ui).ran {
            functions = Some(true);
        }
    });
    if let Some(functions) = functions
        && let Some(removed) = app.run("graph.removeUnused", json!({"functions": functions}))
    {
        let count = removed["nodes"].as_u64().unwrap_or(0) + removed["functionNodes"].as_u64().unwrap_or(0);
        let message = format!("{count} {}", tr("node(s) removed from this graph. See Console for details."));
        let alert = HostedAlert::new(Alert::new(tr("Clean graph(s)"), message));
        WindowDialogs::of(ui.ctx(), &WindowKey::main()).with(|host| {
            host.open(alert);
        });
    }
}

/// The graph's export and clean-up commands.
fn tools_menu(app: &mut MaterialCraftApp, ui: &mut egui::Ui) {
    let label = tr("Tools");
    let button = menu_button(ui, tool_icon("mc-wrench"), label);
    let material = material_graph(app);
    let (mut clean, mut reexport, mut psd) = (false, false, false);
    dropdown::show(ui, label, &button, |ui| {
        // Clean uses the single-graph action without the report dialog
        clean = MenuItem::new(tr("Clean")).enabled(material).show(ui).ran;
        Divider::horizontal().show(ui);
        if MenuItem::new(tr("Export outputs...")).show(ui).ran {
            crate::menus::invoke(app, &ui.ctx().clone(), "ui.export");
        }

        if MenuItem::new(tr("Reexport outputs")).enabled(material).show(ui).ran {
            reexport = true;
        }
        if !cfg!(target_arch = "wasm32") {
            Divider::horizontal().show(ui);
            psd = MenuItem::new(tr("Export layered PSD...")).enabled(material).show(ui).ran;
        }
    });
    if clean {
        app.run("graph.removeUnused", json!({"functions": false}));
    }

    if reexport {
        crate::export::reexport(app);
    }

    if psd {
        super::psd_exporter::open(app);
    }
}

/// The alignment tools at the end of the FX-Map toolbar.
fn node_tools(app: &mut MaterialCraftApp, ui: &mut egui::Ui) {
    if app.ui.prefs.show_align_tools {
        Row::new().show(ui, |ui, _| {
            stack_checkbox(app, ui);
            alignment_tools(ui);
        });
    }
}

/// Stack: whether the alignment tools, and their shortcuts, move the nodes that would overlap apart.
pub(super) fn stack_checkbox(app: &mut MaterialCraftApp, ui: &mut egui::Ui) {
    let tooltip = tr("When enabled, nodes that would overlap when aligned will neatly stack.");
    let env = Env::of(ui);
    let name = tr("Stack");
    if !crate::appearance::is_graphite(&env) {
        let _ = Checkbox::new(Bind::bound(&mut app.ui.prefs.align_stack)).label(name).tooltip(tooltip).show(ui);
        return;
    }

    // Craft measures the box from the icon token. Allocate a full button square and keep one keyboard stop.
    let slot = |ui: &mut egui::Ui, size: egui::Vec2| {
        Row::new().least_points(size.x).least_height(craft_ui::contract::LeastHeight::Points(size.y)).show(ui, |_, _| {}).output.rect
    };
    let square = slot(ui, egui::Vec2::splat(env.tokens.size.control.sm));
    let checked = app.ui.prefs.align_stack;
    let stack = Checkbox::new(Bind::bound(&mut app.ui.prefs.align_stack)).label(name).tooltip(tooltip);
    let check = crate::toolbar::checkbox::show_at(ui, stack, square, checked);

    let room = crate::toolbar::checkbox::caption_size(ui, name);
    let mut rect = slot(ui, room);
    rect.set_center(egui::pos2(rect.center().x, square.center().y));
    let label = Text::new(name).tooltip(tooltip).show_at(ui, rect);
    if label.rect.is_positive()
        && !craft_ui::runtime::measure::active(ui.ctx())
        && ui.interact(label.rect, label.id.with("toggle"), egui::Sense::CLICK).clicked()
    {
        check.response.request_focus();
        app.ui.prefs.align_stack = !app.ui.prefs.align_stack;
    }
}

/// The align, distribute and snap buttons, in the toolbar's order; Snap to the grid stands apart.
fn alignment_items() -> Vec<BarItem> {
    let align = ALIGN_MODES.iter().map(|mode| BarItem::new(CommandRef::with_params("graph.align", json!({"mode": mode}))));
    align.chain(std::iter::once(BarItem::new(CommandRef::new("ui.graph.snapToGrid")).label(tr("Snap to the grid")))).collect()
}

/// Keep Stack above the alignment grid so a translated caption cannot shift the first button.
pub(super) fn alignment_panel(app: &mut MaterialCraftApp, ui: &mut egui::Ui) {
    const PER_ROW: usize = 3;
    Row::new().show(ui, |ui, _| stack_checkbox(app, ui));
    for row in alignment_items().chunks(PER_ROW) {
        BarItems::new(row.to_vec()).glyphs(GlyphRole::Tool).show(ui);
    }
}

/// The align, distribute and snap buttons in one row.
pub(super) fn alignment_tools(ui: &mut egui::Ui) {
    let mut items = alignment_items();
    if let Some(snap) = items.pop() {
        items.push(snap.section(1));
    }
    BarItems::new(items).glyphs(GlyphRole::Tool).show(ui);
}

fn selection(app: &MaterialCraftApp, function: bool, pattern: bool) -> Vec<u64> {
    if pattern {
        app.pattern_editor.as_ref().map(|editor| editor.selection.iter().copied().map(u64::from).collect()).unwrap_or_default()
    } else if function {
        app.function_editor.as_ref().map(|editor| editor.selection.iter().copied().map(u64::from).collect()).unwrap_or_default()
    } else {
        app.session.selection.iter().map(|id| id.0).collect()
    }
}

fn trailing(app: &mut MaterialCraftApp, ui: &mut egui::Ui, pattern: bool) {
    Row::new().show(ui, |ui, _| {
        if super::subgraph_navigation::can_return(app) {
            option_button(IconSpec::svg(IconId::new("return_parent"))).command("ui.graph.parent").label(crate::i18n::tr("Return to parent graph")).show(ui);
        }

        if pattern && app.pattern_editor.as_ref().and_then(|editor| editor.current(app)).is_some_and(|graph| graph.root.is_none()) {
            Text::new(crate::i18n::tr("Set a node as the root")).show(ui);
        }
        graph_search(app, ui);
    });
}

pub(super) fn parent_size_label(ui: &egui::Ui) -> Text {
    let label = Text::new(tr("Parent size:"));
    if crate::appearance::is_graphite(&Env::of(ui)) { label } else { label.shade(Shade::Muted) }
}

pub(super) fn parent_size(app: &mut MaterialCraftApp, ui: &mut egui::Ui) {
    let Ok(graph) = app.session.graph() else { return };

    // Clamp sizes from files to the largest offered entry
    let [width, height] = graph.size.map(|level| level.min(MAX_SIZE_LOG2));
    let entries: Vec<_> = (MIN_SIZE_LOG2..=MAX_SIZE_LOG2).map(|level| Entry::new(level, (1u32 << level).to_string())).collect();
    Row::new().gap(Gap::Tight).show(ui, |ui, _| {
        parent_size_label(ui).show(ui);
        let linked = app.ui.parent_size_linked;
        let picked = Select::new(tr("Parent width"), Bind::given(width), &entries).look(SelectLook::Fitted).show_picker(ui).events;
        let _ = crate::edit_commit::send(app, &picked, "graph.size", |value| json!({"log2": [*value, if linked { *value } else { height }]}));

        let icon = |name: &'static str| IconSpec::svg(IconId::new(name));
        option_toggle(tr("Lock parent width and height"), &mut app.ui.parent_size_linked, icon(if linked { "mc-lock" } else { "mc-unlock" }))
            .tooltip(tr("Keep the width and height the same"))
            .show(ui);
        if !linked && app.ui.parent_size_linked && width != height {
            crate::edit_commit::run_alone(app, "graph.size", json!({"log2": [width, width]}));
        }

        let picked = Select::new(tr("Parent height"), Bind::given(height), &entries).look(SelectLook::Fitted).show_picker(ui).events;
        let _ = crate::edit_commit::send(app, &picked, "graph.size", |value| json!({"log2": [if linked { *value } else { width }, *value]}));
        let reset = tr("Reset to default value");
        if option_button(icon("mc-undo")).label(reset).tooltip(reset).show(ui).clicked() && [width, height] != [DEFAULT_PARENT_SIZE.ilog2(); 2] {
            crate::edit_commit::run_alone(app, "graph.size", json!({"width": DEFAULT_PARENT_SIZE, "height": DEFAULT_PARENT_SIZE}));
        }
    });
}

fn annotation_frame(app: &MaterialCraftApp, selection: &[u64]) -> serde_json::Value {
    if selection.is_empty() {
        return json!({});
    }

    let picked: std::collections::HashSet<_> = selection.iter().copied().collect();
    let bounds = app.graph.rects.iter().filter(|(id, _)| picked.contains(&id.0)).fold(egui::Rect::NOTHING, |bounds, (_, rect)| bounds.union(*rect));
    if !bounds.is_finite() {
        return json!({});
    }

    // Allow extra space for the frame title above the selected cards
    const PADDING: f32 = 24.0;
    const TOP_PADDING: f32 = 44.0;
    let view = crate::annotation::camera(app);
    let start = view.to_doc(bounds.min);
    let size = bounds.size() / view.zoom as f32;

    json!({"rect": [start.x as f32 - PADDING, start.y as f32 - TOP_PADDING, size.x + 2.0 * PADDING, size.y + PADDING + TOP_PADDING]})
}

/// The quick atomic nodes and their icons, by toolbar section, in the reference toolbar's order; the command catalog
/// reads it too.
pub(crate) const ATOMIC_QUICK: &[&[(&str, &str)]] = &[
    &[
        ("pixel_processor", "mc-node-pixel-processor"),
        ("value_processor", "mc-node-value-processor"),
        ("fx_map", "mc-node-fx-map"),
        ("channels_shuffle", "mc-node-channels-shuffle"),
        ("grayscale_conversion", "mc-node-grayscale-conversion"),
        ("blend", "mc-node-blend"),
        ("curve", "mc-node-curve"),
        ("levels", "mc-node-levels"),
        ("hsl", "mc-node-hsl"),
        ("gradient_map", "mc-node-gradient-map"),
        ("gradient_dynamic", "mc-node-gradient-dynamic"),
        ("warp", "mc-node-warp"),
        ("directional_warp", "mc-node-directional-warp"),
        ("transformation", "mc-node-transformation"),
        ("normal", "mc-node-normal"),
        ("bitmap", "mc-node-bitmap"),
        ("text", "mc-node-text"),
        ("svg", "mc-node-svg"),
        ("uniform", "mc-node-uniform"),
        ("emboss", "mc-node-emboss"),
        ("blur", "mc-node-blur"),
        ("directional_blur", "mc-node-directional-blur"),
        ("sharpen", "mc-node-sharpen"),
        ("distance", "mc-node-distance"),
    ],
    &[
        ("input_color", "mc-node-input-color"),
        ("input_grayscale", "mc-node-input-grayscale"),
        ("input_value", "mc-node-input-value"),
        ("output", "mc-node-output"),
    ],
];

/// The dot node of the Dot Node button, after the annotation buttons, with its icon.
pub(crate) const DOT: (&str, &str) = ("dot", "mc-dot");

/// Whether `def` is a quick node of the material graph toolbar: one of [`ATOMIC_QUICK`] or the [`DOT`].
pub(crate) fn is_quick(def: &str) -> bool {
    def == DOT.0 || ATOMIC_QUICK.iter().any(|group| group.iter().any(|(id, _)| *id == def))
}

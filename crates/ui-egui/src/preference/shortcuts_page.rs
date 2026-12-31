//! Preferences ▸ Shortcuts. App and node bindings stay in the draft until Apply.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use super::shortcut_edit::ShortcutEdit as Edit;
use super::shortcut_response::ShortcutResponse as Response;
use super::shortcut_slots::ShortcutSlots as Slots;
use super::shortcut_tab::ShortcutTab;
use craft_behavior::{ColumnWidth, IconId};
use craft_keymap::{AssignError, Binding, Chord, CommandDef, CommandRef, Key, Overrides, Platform, Policy, Trigger};
use craft_ui::contract::{Bind, Gap, Lazy, Pad, PadEdges, Props as _, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Elide, Icon, Picture, Shade, Text};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::list::ThumbAspect;
use craft_ui::patterns::preferences::{PageSpec, RowKind, RowSpec};
use craft_ui::primitives::{IconSpec, Priority, ThumbPaint, ThumbRequest, Thumbnails};
use craft_ui::runtime::env::Env;
use craft_ui::style::{StyleCx, TypeRole};
use craft_ui::text::TextField;
use egui::Ui;
use materialcraft_engine::node_library::LibraryItem;

use super::preferences_page::{SHORTCUTS, SHORTCUTS_TITLE};
use crate::MaterialCraftApp;
use crate::appearance::dialog;
use crate::commands::{EXPLORER_SCOPE, GRAPH_SCOPE, VIEW2D_SCOPE, VIEW3D_SCOPE};
use crate::gesture::{Gesture, Pointer};
use crate::graph::editor_target::EditorTarget;
use crate::i18n::{tr, trf};
use crate::node_shortcuts::creation;
use crate::state::Prefs;
use crate::thumbs::{LibrarySource, LibraryThumb};

const NODES: &str = "shortcuts.nodes";
/// The side of a row's node picture, in points
const ICON_SIDE: f32 = 22.0;

// Some font stacks lack Mac key symbols. Keep the keymap's names and press count in that case
fn shortcut_label(ctx: &egui::Context, platform: Platform, trigger: &Trigger) -> String {
    let text = trigger.display(platform);
    if let Some(chord) = trigger.chord()
        && platform.is_mac()
        && !text.is_ascii()
        && !ctx.fonts_mut(|fonts| fonts.has_glyphs(&egui::FontId::default(), &text))
    {
        return text.replace(&chord.display(platform), &chord.spoken(platform));
    }

    text
}

/// An empty override unbinds the command. A missing one inherits every default.
fn assigned(overrides: &Overrides, key: &str, defaults: &[Binding], label: impl Fn(&Binding) -> String) -> Vec<String> {
    match overrides.get(key) {
        Some(texts) => texts.iter().filter_map(|text| Binding::parse(text).ok()).map(|b| label(&b)).collect(),
        None => defaults.iter().map(label).collect(),
    }
}

pub(super) fn page() -> PageSpec<'static> {
    PageSpec::new(
        SHORTCUTS,
        tr(SHORTCUTS_TITLE),
        vec![RowSpec::new(NODES, tr("Shortcuts"), RowKind::CustomRows).keywords("shortcut keys commands node creation search")],
    )
}

/// Remove the shortcuts for this graph type while keeping the other two sets.
fn clear_nodes(overrides: &mut Overrides, graph: EditorTarget) -> bool {
    let keys: Vec<String> = overrides.iter().filter(|(key, _)| key.starts_with(graph.node_prefix())).map(|(key, _)| key.to_owned()).collect();
    for key in &keys {
        overrides.remove(key);
    }
    !keys.is_empty()
}

pub(super) fn reset(state: &mut super::preferences_state::State, platform: Platform) {
    let Some(draft) = &mut state.draft else { return };
    state.capturing = None;
    match state.shortcut_tab {
        ShortcutTab::Mouse => {
            draft.prefs.gestures.clear();
            for action in Gesture::NAVIGATION {
                action.reset(&mut draft.prefs, platform);
            }
        }
        ShortcutTab::Application => {
            draft.prefs.pointer_shortcuts.retain(|key, _| creation(key).is_some());
            let keys: Vec<_> = draft.overrides.iter().filter(|(key, _)| creation(key).is_none()).map(|(key, _)| key.to_owned()).collect();
            for key in keys {
                draft.overrides.remove(&key);
            }
            state.capturing = None;
        }
        ShortcutTab::Reference | ShortcutTab::Nodes => {}
    }
}

fn tabs(ui: &mut Ui, state: &mut super::preferences_state::State, rules: &mut [Option<f32>; 3]) {
    let before = (state.shortcut_tab, state.shortcut_graph);
    let categories = crate::toolbar::dialog_tabs::show(ui, "Shortcut categories", &ShortcutTab::ALL, ShortcutTab::label, &mut state.shortcut_tab);
    let graphs = (state.shortcut_tab == ShortcutTab::Nodes)
        .then(|| crate::toolbar::dialog_tabs::show(ui, "Graph type", &EditorTarget::ALL, EditorTarget::graph_name, &mut state.shortcut_graph));
    *rules = [Some(categories.bottom()), graphs.map(|rect| rect.bottom()), None];
    if before != (state.shortcut_tab, state.shortcut_graph) {
        state.capturing = None;
        state.shortcut_search.clear();
        state.shortcut_key_search.clear();
        state.only_assigned = false;
    }
}

/// Keep the controls against the trailing edge. Edit, add/remove and reset have
/// their own columns even when only one button is shown on a particular row.
pub(super) fn grid(tab: ShortcutTab) -> Grid {
    const BUTTON: ColumnWidth = ColumnWidth::Controls(1.0);
    const EDIT: [ColumnWidth; 6] = [ColumnWidth::fill(2.7), ColumnWidth::fill(1.35), ColumnWidth::fill(1.55), BUTTON, BUTTON, BUTTON];
    const MOUSE: [ColumnWidth; 5] = [ColumnWidth::fill(3.6), ColumnWidth::fill(2.0), BUTTON, BUTTON, BUTTON];
    const REFERENCE: [ColumnWidth; 3] = [ColumnWidth::fill(2.2), ColumnWidth::fill(1.0), ColumnWidth::fill(2.2)];
    let columns: &'static [_] = match tab {
        ShortcutTab::Application | ShortcutTab::Nodes => &EDIT,
        ShortcutTab::Mouse => &MOUSE,
        ShortcutTab::Reference => &REFERENCE,
    };
    Grid::new(columns).fill_width().gap(Gap::Item).pad(Pad::Regular).pad_edges(PadEdges::Inline)
}

fn header(ui: &mut Ui, tab: ShortcutTab) {
    grid(tab).show(ui, |ui, _| {
        for name in [if tab == ShortcutTab::Nodes { "NODES" } else { "ACTIONS" }, "CATEGORY", "SHORTCUT"] {
            let _ = Text::new(tr(name)).role(TypeRole::BodyStrong).show(ui);
        }
    });
}

pub(super) fn empty_row(ui: &mut Ui) {
    Row::new().pad(Pad::Regular).pad_edges(PadEdges::Inline).show(ui, |ui, _| {
        let _ = Text::new(tr("No matching shortcuts")).shade(Shade::Muted).show(ui);
    });
}

/// Cache the menu names because the page visits every command on each draw.
fn action_menu(id: &str) -> Option<&'static str> {
    static MENUS: OnceLock<BTreeMap<&str, &str>> = OnceLock::new();
    MENUS.get_or_init(|| crate::menus::CATALOG.iter().filter(|row| row.label != "-").map(|row| (row.id, row.menu)).collect()).get(id).copied()
}

/// Offer keyboard actions and callable menu items. A bare engine id may need parameters.
/// The framework owns Quit, including in a text field.
fn application_action(def: &CommandDef) -> bool {
    let id = def.command.id.as_str();
    if id == "ui.graph.nodeSearch" && def.command.params.get("via").is_some() {
        // Graph preferences own the optional Tab behavior
        return false;
    }

    !def.defaults.is_empty()
        || id == "view2d.sampler"
        || id.starts_with("view2d.channel.")
        || id.starts_with("view3d.tool.")
        || matches!(id, "window.quit" | "edit.pasteWithoutLinks" | "edit.selectNone" | "graph.selectUpstream" | "graph.selectDownstream")
        || id == "graph.align" && def.command.params.get("mode").is_some()
        || (creation(id).is_none() && !matches!(id, "ui.quit" | "ui.view.graph") && action_menu(id).is_some())
}

/// Reference rows for controls with fixed bindings.
fn fixed() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    [("Navigation", "Zoom the graph and the views", "Wheel")].into_iter()
}

fn category(def: &CommandDef) -> &'static str {
    for (scope, name) in [(GRAPH_SCOPE, "Graph"), (VIEW2D_SCOPE, "2D View"), (VIEW3D_SCOPE, "3D View"), (EXPLORER_SCOPE, "Explorer")] {
        if scope.name() == def.scope.as_str() {
            return name;
        }
    }
    if def.command.id == "window.quit" {
        return "File";
    }

    action_menu(&def.command.id).unwrap_or("Application")
}

fn filters(ui: &mut Ui, state: &mut super::preferences_state::State) -> bool {
    let mut clear = false;
    let tab = state.shortcut_tab;
    let graph = state.shortcut_graph;
    const COLUMNS: [ColumnWidth; 4] = [ColumnWidth::fill(2.0), ColumnWidth::fill(1.0), ColumnWidth::Content, ColumnWidth::Content];
    let count = match tab {
        ShortcutTab::Application | ShortcutTab::Mouse => 3,
        ShortcutTab::Nodes => 4,
        ShortcutTab::Reference => 2,
    };
    Grid::new(&COLUMNS[..count]).fill_width().gap(Gap::Item).show(ui, |ui, _| {
        let placeholder = if tab == ShortcutTab::Nodes { "Search nodes or categories" } else { "Search actions or categories" };
        let _ = TextField::search(tr("Search"), Bind::bound(&mut state.shortcut_search)).placeholder(tr(placeholder)).sizing(Sizing::FillWidth).show(ui);
        let _ = TextField::search(tr("Search by shortcut"), Bind::bound(&mut state.shortcut_key_search))
            .placeholder(tr("Search by shortcut"))
            .sizing(Sizing::FillWidth)
            .show(ui);
        if tab != ShortcutTab::Reference {
            crate::toolbar::checkbox::bound(ui, tr("Assigned only"), &mut state.only_assigned);
        }
        if tab == ShortcutTab::Nodes {
            let any = state.draft.as_ref().is_some_and(|draft| {
                draft.overrides.iter().any(|(key, texts)| key.starts_with(graph.node_prefix()) && !texts.is_empty())
                    || draft.prefs.pointer_shortcuts.keys().any(|key| key.starts_with(graph.node_prefix()))
            });
            let label = tr("Remove all node shortcuts for this graph type");
            clear = crate::toolbar::option_button(IconId::new("mc-undo")).label(label).tooltip(label).enabled(any).show(ui).clicked();
        }
    });
    let help = match tab {
        ShortcutTab::Application => "Use + to add an alternative and × to remove it. Select the pencil to edit a shortcut. Esc cancels recording.",
        ShortcutTab::Nodes => match graph {
            EditorTarget::Function => "Function shortcuts also work in processors and parameter graphs that support the node.",
            _ => "Add nodes at the pointer. You can reuse the same shortcut in each graph type.",
        },
        ShortcutTab::Mouse => "Press a mouse button with up to two keys. Backspace clears one shortcut and Esc cancels.",
        ShortcutTab::Reference => "These wheel controls are fixed. Edit mouse buttons and trackpad gestures under Mouse.",
    };
    let _ = Text::new(tr(help)).shade(Shade::Muted).show(ui);
    clear
}

/// Keep the active tab's filters above the scrolling list.
pub(super) fn rows(app: &mut MaterialCraftApp, ui: &mut Ui, page_height: f32, rules: &mut [Option<f32>; 3]) -> bool {
    let env = Env::of(ui);
    let graphite = crate::appearance::is_graphite(&env);
    let mut clear = false;
    let header = dialog::body().show(ui, |ui, _| {
        dialog::fields().fill_width().show(ui, |ui, _| tabs(ui, &mut app.ui.preferences, rules));
        if !graphite {
            dialog::separator(ui);
        }
        dialog::fields().fill_width().show(ui, |ui, _| {
            clear = filters(ui, &mut app.ui.preferences);
        });
        if !graphite {
            dialog::separator(ui);
        }
    });
    let header = header.output.rect;
    rules[2] = Some(header.bottom());

    // If the filters leave less than one row, keep all controls reachable in the outer scroll area
    if page_height < header.height() + StyleCx::of_env(ui.ctx(), &env).control().height {
        return bindings(app, ui, clear);
    }

    // The outer scroll area measures custom rows with unbounded height. Reserve the whole
    // pane once, including the header, so only the list can overflow
    if page_height.is_finite() {
        ui.expand_to_include_y(header.top() + page_height);
    }

    if ui.is_sizing_pass() || craft_ui::runtime::measure::active(ui.ctx()) {
        return false;
    }

    let room = ui.available_rect_before_wrap().with_min_y(header.bottom()).intersect(ui.clip_rect());
    let state = &app.ui.preferences;
    let list = Stack::new().fill().id_salt((state.shortcut_tab, state.shortcut_graph)).scroll(Scroll::vertical()).pad(Pad::Regular).pad_edges(PadEdges::Block);
    list.show_at(ui, room, |ui, _| bindings(app, ui, clear)).inner.unwrap_or_default()
}

/// Only node creation needs the library and thumbnails.
fn bindings(app: &mut MaterialCraftApp, ui: &mut Ui, clear: bool) -> bool {
    let ctx = ui.ctx().clone();
    let platform = craft_ui::runtime::windows::os_of(&ctx);
    let tab = app.ui.preferences.shortcut_tab;
    let catalog = (tab == ShortcutTab::Nodes).then(|| crate::library::entries(app));
    let state = &mut app.ui.preferences;
    let graph = state.shortcut_graph;
    if tab == ShortcutTab::Mouse {
        return super::gesture_rows::rows(ui, state, platform);
    }

    let Some(draft) = state.draft.as_ref() else { return false };
    let overrides = &draft.overrides;
    let (search, key_search) = (state.shortcut_search.to_lowercase(), state.shortcut_key_search.to_lowercase());
    let matches = |label: &str, category: &str| search.is_empty() || label.to_lowercase().contains(&search) || category.to_lowercase().contains(&search);
    let binding_label = |binding: &Binding| shortcut_label(&ctx, platform, &binding.trigger);
    let keys_match = |keys: &str| key_search.is_empty() || keys.to_lowercase().contains(&key_search);
    header(ui, tab);
    let map = craft_ui::runtime::commands::keymap(&ctx);
    let mut found = false;
    let mut started = None;
    let mut pressed = None;
    let row_height = StyleCx::of_env(&ctx, &Env::of(ui)).control().height;
    let mut row = |ui: &mut Ui, command: &CommandRef, label: &str, category: &str, defaults: &[Binding], icon: &mut dyn FnMut(&mut Ui)| {
        if !matches(label, category) && !command.id.to_lowercase().contains(&search) {
            return;
        }

        let key = command.key_text();

        // For saved entries show the active keys, including the fallback for stale overrides
        let mut shortcuts = if let Some(live) = map.as_ref()
            && overrides.get(&key).is_some()
            && overrides.get(&key) == live.overrides().get(&key)
        {
            live.bindings(command).iter().map(binding_label).collect::<Vec<_>>()
        } else {
            assigned(overrides, &key, defaults, binding_label)
        };
        let buttons = draft.prefs.pointer_shortcuts.get(key.as_ref());
        if let Some(buttons) = buttons {
            shortcuts.extend(buttons.iter().map(|button| button.display(platform)));
        }
        if state.only_assigned && shortcuts.is_empty() || !key_search.is_empty() && !shortcuts.iter().any(|text| keys_match(text)) {
            return;
        }

        found = true;
        let waiting = state.capturing.as_ref().filter(|(id, _)| id == key.as_ref()).map(|(_, slot)| *slot);
        let slots =
            Slots { label, keys: &shortcuts, customized: overrides.get(&key).is_some() || buttons.is_some(), waiting, recorded: state.recorded, mouse: false };
        let mut response = Response::default();

        // Keep the scroll extent and keyboard stops without building the whole node library
        for slot in 0..slots.count() {
            Lazy::new((key.as_ref(), slot), row_height).show(ui, |ui| {
                grid(tab).id_salt((key.as_ref(), slot)).show(ui, |ui, _| {
                    Row::new().show(ui, |ui, _| {
                        if slot == 0 {
                            icon(ui);
                            let _ = Text::new(label.to_owned()).elide(Elide::End).tooltip(label.to_owned()).show(ui);
                        }
                    });
                    let _ = Text::new(if slot == 0 { category.to_owned() } else { String::new() }).elide(Elide::End).shade(Shade::Muted).show(ui);
                    slots.draw(ui, slot, &mut response);
                });
            });
        }
        if let Some(slot) = response.start {
            started = Some((key.to_string(), slot));
        }
        if let Some((slot, edit)) = response.edit {
            pressed = Some((command.clone(), slot, edit));
        }
    };

    if tab == ShortcutTab::Application {
        let quit = map.as_ref().and_then(|map| map.bindable(&CommandRef::new("window.quit")));
        for def in app.catalog.defs().iter().chain(quit).filter(|def| application_action(def)) {
            let label = match def.command.id.as_str() {
                "ui.newGraph" => "New graph",
                "ui.newFunctionGraph" => "New function graph",
                "file.newPackage" => "New empty package",
                _ => &def.label,
            };
            row(ui, &def.command, tr(label), tr(category(def)), &def.defaults, &mut |_| {});
        }
    } else if let Some(catalog) = catalog {
        let store = app.thumbs.library_thumbs(&ctx);
        let source = app.thumbs.library_source(&app.session.library);
        let request = ThumbRequest::for_cell(ICON_SIDE, ctx.pixels_per_point());
        for entry in catalog.iter().filter(|entry| graph.binds(entry)) {
            let command = CommandRef::new(format!("{}{}", graph.node_prefix(), entry.id));
            let category = match &entry.item {
                LibraryItem::Pattern { .. } => "FX-Map nodes",
                _ => entry.category.rsplit('/').next().unwrap_or(&entry.category).trim(),
            };
            row(ui, &command, tr(&entry.label), tr(category), &[], &mut |ui| picture(ui, &store, &source, &request, entry));
        }
    } else {
        for (group, action, keys) in fixed() {
            let (group, action, keys) = (tr(group), tr(action), tr(keys));
            if matches(action, group) && keys_match(keys) {
                found = true;
                grid(tab).show(ui, |ui, _| {
                    let _ = Text::new(action).show(ui);
                    let _ = Text::new(group).shade(Shade::Muted).show(ui);
                    let _ = Text::new(keys).show(ui);
                });
            }
        }
    }
    if !found {
        empty_row(ui);
    }

    let mut changed = false;
    if let Some((command, slot, edit)) = pressed {
        changed |= take_chord(app, &ctx, &command, slot, edit);
    }
    if started.is_some() {
        app.ui.preferences.capturing = started;
        app.ui.preferences.recorded = None;
    }
    if clear && let Some(draft) = app.ui.preferences.draft.as_mut() {
        let before = draft.prefs.pointer_shortcuts.len();
        draft.prefs.pointer_shortcuts.retain(|key, _| !key.starts_with(graph.node_prefix()));
        changed |= clear_nodes(&mut draft.overrides, graph) || before != draft.prefs.pointer_shortcuts.len();
    }
    changed
}

/// Share the library and editor icons for entries without a rendered thumbnail.
fn picture(ui: &mut Ui, store: &Thumbnails<LibraryThumb>, source: &LibrarySource, request: &ThumbRequest, entry: &materialcraft_engine::LibraryEntry) {
    let state = match &entry.item {
        LibraryItem::Node { def } if def != "dot" => Some(store.state(ui.ctx(), source, &LibraryThumb::Node(def.clone()), request, Priority::VISIBLE)),
        _ => None,
    };
    match state.filter(|state| state.shown().is_some()) {
        Some(state) => {
            let _ = Picture::painter("", ThumbAspect::SQUARE, |cx, rect| {
                store.paint(cx, rect, &state, &ThumbPaint::default());
            })
            .show(ui);
        }
        None => {
            let icon = match &entry.item {
                LibraryItem::Pattern { kind } => crate::pattern::kind::icon(*kind),
                LibraryItem::Operation { operation } => IconId::new(crate::function::library::operation_icon(operation)),
                _ => crate::library::entry_icon(entry),
            };
            let _ = Icon::new(IconSpec::svg(icon)).show(ui);
        }
    }
}

/// Replace just the recorded slot. Pointer alternatives follow the command's keyboard keys.
fn take_chord(app: &mut MaterialCraftApp, ctx: &egui::Context, command: &CommandRef, slot: usize, edit: Edit) -> bool {
    if edit == Edit::TooMany {
        app.ui.preferences.recorded = Some(edit);
        return false;
    }
    app.ui.preferences.capturing = None;
    app.ui.preferences.recorded = None;
    let chord = match edit {
        Edit::Key(key) if key == Chord::plain(Key::Escape) => return false,
        Edit::Key(key) if key != Chord::plain(Key::Backspace) && key != Chord::plain(Key::Delete) => Some(key),
        _ => None,
    };
    let node = creation(&command.id).is_some();
    let Some(draft) = app.ui.preferences.draft.as_ref() else { return false };
    let Some(live) = craft_ui::runtime::commands::keymap(ctx) else { return false };
    let mut keymap = craft_keymap::Keymap::clone(&live).with_overrides(draft.merged_overrides(&app.ui.shortcut_overrides));
    if node
        && let Some(chord) = chord
        && let Some(holder) = keymap.holders(&chord).into_iter().find(|holder| {
            creation(&holder.id).is_none() && keymap.bindable(holder).is_some_and(|def| def.scope.is_app() || def.scope.as_str() == GRAPH_SCOPE.name())
        })
    {
        taken(app, &keymap, &holder, shortcut_label(ctx, keymap.platform(), &chord.into()));
        return false;
    }

    let id = command.key();
    let policy = if node { Policy::Steal } else { Policy::Refuse };
    if let Edit::Pointer(input) = edit
        && let Some(message) = pointer_conflict(&keymap, &draft.prefs, command, input, policy)
    {
        app.toast(message, true);
        return false;
    }
    let mut keys = keymap.bindings(command);
    let mut pointers = draft.prefs.pointer_shortcuts.get(&id).cloned().unwrap_or_default();
    // ui.set can change the applied keys while the draft still shows the old alternatives.
    // Locate a displayed key by its binding and keep pointer slots relative to the pointer list
    let slot = if edit != Edit::Reset && draft.overrides.get(&id) != keymap.overrides().get(&id) {
        let displayed = craft_keymap::Keymap::clone(&live).with_overrides(draft.overrides.clone()).bindings(command);
        if let Some(key) = displayed.get(slot) {
            let Some(index) = keys.iter().position(|binding| binding == key) else {
                app.toast(tr("This shortcut changed while Preferences was open").to_owned(), true);
                return false;
            };
            index
        } else {
            keys.len() + (slot - displayed.len())
        }
    } else {
        slot
    };
    let pointer_slot = slot.saturating_sub(keys.len());
    if slot < keys.len() {
        keys.remove(slot);
    } else if pointer_slot < pointers.len() {
        pointers.remove(pointer_slot);
    }
    if edit == Edit::Reset {
        keys = keymap.default_bindings(command);
        pointers.clear();
    } else if let Some(key) = chord {
        if !keys.iter().any(|binding| binding.trigger.chord() == Some(key)) {
            keys.insert(slot.min(keys.len()), Binding::new(key));
        }
    } else if let Edit::Pointer(input) = edit
        && !pointers.contains(&input)
    {
        pointers.insert(pointer_slot.min(pointers.len()), input);
    }
    let reset = edit == Edit::Reset || node && keys.is_empty();
    // A global or shared graph binding would hide a node key on at least one canvas
    if !node && keymap.bindable(command).is_some_and(|def| def.scope.is_app() || def.scope.as_str() == GRAPH_SCOPE.name()) {
        for key in &keys {
            let Some(chord) = key.trigger.chord() else { continue };
            if let Some(holder) = keymap.holders(&chord).into_iter().find(|holder| creation(&holder.id).is_some()) {
                taken(app, &keymap, &holder, shortcut_label(ctx, keymap.platform(), &key.trigger));
                return false;
            }
        }
    }
    // An intervening ui.set is committed state. Carry only this edit (including displaced
    // node bindings) into the draft so Apply can still identify independent changes
    let before = (draft.base_overrides != app.ui.shortcut_overrides).then(|| keymap.overrides().clone());
    if let Err(error) = keymap.set_bindings(command, keys, policy) {
        if let AssignError::Taken(holders) = &error
            && let Some(holder) = holders.first()
        {
            taken(app, &keymap, &holder.command, shortcut_label(ctx, keymap.platform(), &holder.binding.trigger));
        } else {
            app.toast(tr(&error.to_string()).to_owned(), true);
        }
        return false;
    }
    if reset {
        keymap.reset(command);
    }
    let Some(draft) = app.ui.preferences.draft.as_mut() else { return false };
    if let Edit::Pointer(input) = edit
        && let Some((graph, _)) = creation(&command.id)
    {
        draft.prefs.pointer_shortcuts.retain(|other, bindings| {
            if other.starts_with(graph.node_prefix()) {
                bindings.retain(|binding| !binding.matches(input, keymap.platform()));
            }
            !bindings.is_empty()
        });
    }
    if pointers.is_empty() {
        draft.prefs.pointer_shortcuts.remove(&id);
    } else {
        draft.prefs.pointer_shortcuts.insert(id, pointers);
    }
    draft.overrides = match before {
        Some(before) => super::preferences_state::merge_shortcuts(&before, keymap.overrides(), &draft.overrides),
        None => keymap.overrides().clone(),
    };
    true
}

fn taken(app: &mut MaterialCraftApp, keymap: &craft_keymap::Keymap, holder: &CommandRef, text: String) {
    app.toast(conflict_message(keymap, holder, text), true);
}

fn conflict_message(keymap: &craft_keymap::Keymap, holder: &CommandRef, text: String) -> String {
    let name = keymap.bindable(holder).map_or_else(|| holder.id.clone(), |def| tr(&def.label).to_owned());
    trf("{text} is already the shortcut of {command}", &[("text", &text), ("command", &name)])
}

fn gesture_conflict_message(holder: Gesture, input: Pointer, platform: Platform) -> String {
    trf("{text} is already the shortcut of {command}", &[("text", &input.display(platform)), ("command", &tr(holder.label()))])
}

/// Different editor types can share node shortcuts. A common graph or application command
/// would shadow the same input on any of those canvases
fn pointer_conflict(map: &craft_keymap::Keymap, prefs: &Prefs, command: &CommandRef, input: Pointer, policy: Policy) -> Option<String> {
    let def = map.bindable(command)?;
    let platform = map.platform();
    if def.scope.as_str() != EXPLORER_SCOPE.name()
        && let Some(action) = Gesture::NAVIGATION.into_iter().find(|action| action.matches(prefs, platform, input))
    {
        return Some(gesture_conflict_message(action, input, platform));
    }
    let node = creation(&command.id).is_some();
    let id = command.key_text();
    for (other, buttons) in &prefs.pointer_shortcuts {
        if other == id.as_ref() || !buttons.iter().any(|button| button.matches(input, platform)) {
            continue;
        }
        let Some(holder) = CommandRef::parse_key(other) else { continue };
        let Some(owner) = map.bindable(&holder) else { continue };
        let other_node = creation(&holder.id).is_some();
        if node && other_node && policy == Policy::Steal {
            continue;
        }
        if def.scope.is_app()
            || owner.scope.is_app()
            || def.scope == owner.scope
            || node && owner.scope.as_str() == GRAPH_SCOPE.name()
            || other_node && def.scope.as_str() == GRAPH_SCOPE.name()
        {
            return Some(conflict_message(map, &holder, input.display(platform)));
        }
    }
    None
}

/// Check new pointer assignments against the other writer's edits before committing either store
pub(super) fn checked_prefs(draft: &super::preferences_state::Draft, committed: &Prefs, ctx: &egui::Context) -> Result<Prefs, String> {
    let merged = draft.merged_prefs(committed);
    let base = &draft.base_prefs;
    let changed = |prefs: &Prefs| prefs.pointer_shortcuts != base.pointer_shortcuts || prefs.gestures != base.gestures;
    if !changed(&draft.prefs) || !changed(committed) {
        return Ok(merged);
    }

    let map = craft_ui::runtime::commands::keymap(ctx).ok_or_else(|| tr("Shortcuts are unavailable").to_owned())?;
    if let Some((holder, input)) = Gesture::merge_conflict(base, &draft.prefs, &merged, map.platform()) {
        return Err(gesture_conflict_message(holder, input, map.platform()));
    }

    for (id, buttons) in &merged.pointer_shortcuts {
        let Some(command) = CommandRef::parse_key(id) else { continue };
        for &button in buttons {
            let input = Pointer { mods: button.mods.effective(map.platform()), ..button };
            let assigned = |prefs: &Prefs| prefs.pointer_shortcuts.get(id).is_some_and(|keys| keys.iter().any(|key| key.matches(input, map.platform())));
            if assigned(base) {
                continue;
            }
            // Report the committed holder regardless of the alphabetical order of the two commands
            if assigned(&draft.prefs) {
                if let Some(message) = pointer_conflict(&map, &merged, &command, input, Policy::Refuse) {
                    return Err(message);
                }
            } else if map.bindable(&command).is_some_and(|def| def.scope.as_str() != EXPLORER_SCOPE.name())
                && Gesture::NAVIGATION
                    .into_iter()
                    .any(|action| action.matches(&draft.prefs, map.platform(), input) && !action.matches(base, map.platform(), input))
            {
                return Err(conflict_message(&map, &command, input.display(map.platform())));
            }
        }
    }
    Ok(merged)
}

/// A command may acquire a key after the user recorded it. Check only collisions between
/// independent edits so unrelated saved bindings never prevent applying Preferences
pub(super) fn checked_overrides(draft: &super::preferences_state::Draft, committed: &Overrides, ctx: &egui::Context) -> Result<Overrides, String> {
    let merged = draft.merged_overrides(committed);
    if draft.overrides == draft.base_overrides || *committed == draft.base_overrides {
        return Ok(merged);
    }

    let live = craft_ui::runtime::commands::keymap(ctx).ok_or_else(|| tr("Shortcuts are unavailable").to_owned())?;
    let map = craft_keymap::Keymap::clone(&live).with_overrides(merged.clone());
    let independent = |edit: &CommandRef, other: &CommandRef| {
        let (a, b) = (edit.key_text(), other.key_text());
        draft.overrides.get(&a) != draft.base_overrides.get(&a) && merged.get(&b) != draft.overrides.get(&b)
    };
    for conflict in map.conflicts() {
        if conflict.in_defaults || conflict.kind != craft_keymap::ConflictKind::Clash {
            continue;
        }
        let (a, b) = (&conflict.a.0, &conflict.b.0);
        let holder = if independent(a, b) {
            b
        } else if independent(b, a) {
            a
        } else {
            continue;
        };
        return Err(conflict_message(&map, holder, shortcut_label(ctx, map.platform(), &conflict.chord)));
    }

    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_keymap::{Keymap, Scopes};

    #[test]
    fn application_shortcuts_can_bind_the_color_sampler() {
        let platform = Platform::current();
        let catalog = crate::commands::catalog(platform, &[], 0);
        let mut keymap = Keymap::new(catalog.defs().to_vec(), Scopes::new(), platform);
        let sampler = CommandRef::new("view2d.sampler");
        let binding = Binding::parse("Ctrl+Shift+K").unwrap();

        assert!(keymap.bindable(&sampler).is_some_and(application_action));
        keymap.assign(&sampler, binding.clone(), Policy::Refuse).unwrap();

        assert_eq!(keymap.bindings(&sampler), [binding]);
    }
}

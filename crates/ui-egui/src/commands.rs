//! MaterialCraft's commands as the framework runs them: the one place that builds `CommandDef`s, and the one path
//! that runs a command by reference.

use std::collections::BTreeSet;

use craft_keymap::{Binding, CommandDef, CommandKind, CommandRef, CommandScope, Platform, Scope};
use craft_menu::Node;
#[cfg(not(target_arch = "wasm32"))]
use craft_menu::{Item, MenuBar};
use craft_tracked::Tracked;
use craft_ui::runtime::commands::{AppCatalog, CommandDefError, CommandSet as _, CommandState, CommandStates, FirePhase, FireSource, Fired};
use materialcraft_engine::LibraryEntry;
use serde_json::{Value, json};

use crate::MaterialCraftApp;
use crate::graph::editor_target::EditorTarget;
use crate::i18n::tr;
use crate::menus::{self, CATALOG, TOP};
use crate::node_shortcuts::NODE_ADD;
use crate::shell::modality::Modality;

/// The scope of the graph editor's keys: node creation, shown while the graph canvas has the keys.
pub(crate) const GRAPH_SCOPE: CommandScope = CommandScope::new("materialcraft.graph");

/// The scope of the 2D view's keys.
pub(crate) const VIEW2D_SCOPE: CommandScope = CommandScope::new("materialcraft.view2d");

/// The scope of the 3D view's keys.
pub(crate) const VIEW3D_SCOPE: CommandScope = CommandScope::new("materialcraft.view3d");

/// A key of the graph canvases, in [`GRAPH_SCOPE`]: the defaults `catalog` gives and `node_shortcuts::migrate`
/// keeps a saved node key off.
pub(crate) struct GraphKey {
    /// The command id.
    pub(crate) id: &'static str,
    /// The `via` parameter that tells this binding's command apart from another binding of the same id.
    pub(crate) via: Option<&'static str>,
    /// The name the shortcuts list shows.
    pub(crate) label: &'static str,
    /// The default chord, as a shortcut text.
    pub(crate) chord: &'static str,
}

impl GraphKey {
    /// The command this key runs, with its `via` parameter.
    fn command(&self) -> CommandRef {
        match self.via {
            Some(via) => CommandRef::with_params(self.id, json!({ "via": via })),
            None => CommandRef::new(self.id),
        }
    }
}

/// The graph canvases' own keys. Tab is a second key of the node search, enabled only while the preference asks for it,
/// so with the preference off Tab moves the focus.
pub(crate) const GRAPH_DEFAULTS: &[GraphKey] = &[
    GraphKey { id: "graph.wire.swap", via: None, label: "Swap links", chord: "X" },
    GraphKey { id: "ui.graph.frame", via: None, label: "Frame graph", chord: "F" },
    GraphKey { id: "ui.graph.nodeSearch", via: None, label: "Open node search", chord: "Space" },
    GraphKey { id: "ui.graph.nodeSearch", via: Some("tab"), label: "Open node search (Tab)", chord: "Tab" },
];

/// The modes of `graph.align`, as the graph toolbar offers them, with their icons.
const ALIGN: &[(&str, &str, &str)] = &[
    ("left", "Align left", "align_edge_left"),
    ("top", "Align top", "align_edge_top"),
    ("hcenter", "Align centers horizontally", "align_edge_hcenter"),
    ("vcenter", "Align centers vertically", "align_edge_vcenter"),
    ("hdistribute", "Distribute horizontally", "columns"),
    ("vdistribute", "Distribute vertically", "rows"),
];

/// UI actions only menus show; graph-w8 routes them.
const MENU_ONLY: &[(&str, &str)] = &[
    ("ui.graph.copyInfo", "Copy node info"),
    ("ui.graph.view2d", "View in 2D view"),
    ("ui.function.copyInfo", "Copy node info"),
    ("ui.function.openReference", "Open reference"),
    ("ui.function.setOutput", "Set as output"),
    ("ui.function.add", "Add node"),
    ("ui.function.annotate", "Add annotation"),
    ("ui.pattern.add", "Add node"),
    ("ui.pattern.setRoot", "Set as root"),
];

/// The Explorer's own row commands, which run on the row their `explorer` parameter names.
const EXPLORER_ONLY: &[(&str, &str)] = &[
    (menus::EXPLORER_COMPUTE, "Compute outputs"),
    (menus::EXPLORER_SHOW_IN_FOLDER, "Show in folder..."),
    (menus::EXPLORER_OPEN_DEPENDENCIES, "Open dependencies"),
    (menus::EXPLORER_VIEW_OUTPUTS, "View outputs in 3D view"),
    (menus::EXPLORER_EXPORT_OUTPUTS, "Export outputs..."),
    (menus::EXPLORER_EXPORT_MATERIAL, "Export material..."),
    (menus::EXPLORER_UNAVAILABLE, "Not available yet"),
];

/// Annotation commands the toolbar and menus run with the parameters of the moment, with their icons; the bare id
/// answers every one.
const ANNOTATIONS: &[(&str, &str, &str)] = &[
    ("graph.frame.add", "Add frame around the selection", "rect_dashed"),
    ("graph.comment.add", "Add comment", "note"),
    ("graph.pin.add", "Add navigation pin", "map-pin"),
];

/// The view keys: (scope, command id, label, chord).
const VIEW_KEYS: &[(CommandScope, &str, &str, &str)] = &[
    (VIEW2D_SCOPE, "view2d.fit", "Fit", "F"),
    (VIEW2D_SCOPE, "view2d.tiled", "Tiled view", "Space"),
    (VIEW2D_SCOPE, "view2d.channel.rgba", "RGBA", "C"),
    (VIEW2D_SCOPE, "view2d.channel.r", "Red", "R"),
    (VIEW2D_SCOPE, "view2d.channel.g", "Green", "G"),
    (VIEW2D_SCOPE, "view2d.channel.b", "Blue", "B"),
    (VIEW2D_SCOPE, "view2d.channel.a", "Alpha", "A"),
    (VIEW3D_SCOPE, "view3d.frame", "Frame", "F"),
    (VIEW3D_SCOPE, "view3d.resetCamera", "Reset Position", "R"),
    (VIEW3D_SCOPE, "view3d.resetSelected", "Reset Selected", "Shift+R"),
    (VIEW3D_SCOPE, "view3d.saveRender", "Save Render...", "Alt+S"),
    (VIEW3D_SCOPE, "view3d.copyRender", "Copy Render to Clipboard", "Alt+C"),
    (VIEW3D_SCOPE, "view3d.tool.camera", "Camera tool", "C"),
    (VIEW3D_SCOPE, "view3d.tool.light", "Light tool", "L"),
];

/// The toolbar's commands and the icon each shows.
const ICONS: &[(&str, &str)] = &[
    ("ui.newGraph", "new_file"),
    // The catalogue's `open` is an external-link arrow; File > Open shows a folder.
    ("file.open", "folder_open"),
    ("file.save", "save"),
    ("edit.undo", "undo"),
    ("edit.redo", "redo"),
    // No catalog meaning is an export glyph; the external-link box is the nearest.
    ("ui.export", "open"),
    ("ui.graph.snapToGrid", "grid_small"),
];

/// The scope a [`CommandScope`] names; its names are constants that [`Scope::new`] accepts.
fn scope(of: CommandScope) -> Scope {
    of.scope().unwrap_or_else(Scope::app)
}

/// A def of `command` in `home`, bound to the shortcut text `chord` when there is one.
fn def(command: CommandRef, label: &str, home: &Scope, chord: Option<&str>) -> CommandDef {
    let def = CommandDef::new(command, label, home.clone());
    match chord.and_then(menus::parse_shortcut) {
        Some(chord) => def.with_default(Binding::new(chord)),
        None => def,
    }
}

/// The kind of a menu bar row.
fn kind(id: &str) -> CommandKind {
    if matches!(id, "ui.view.graph" | "ui.graph.snapToGrid" | "ui.cook.suspend" | "ui.view.toolbar") || crate::docking::view_panel(id).is_some() {
        CommandKind::Toggle
    } else {
        CommandKind::Command
    }
}

/// The graph toolbar's quick nodes: atomic node definitions with their icons and Function operations, each once.
fn quick_nodes() -> Vec<(&'static str, &'static str, Option<&'static str>)> {
    // The catalog and the graph toolbar read one list.
    let atomic = crate::graph::toolbar::ATOMIC_QUICK.iter().flat_map(|group| group.iter().copied()).map(|(def, icon): (&'static str, &'static str)| {
        let label: &'static str = materialcraft_engine::nodes::find(def).map_or(def, |definition| definition.label);
        (def, label, Some(icon))
    });
    let function = crate::function::library::QUICK.iter().flat_map(|group| group.iter().copied()).map(|(operation, face)| {
        let label: &'static str = materialcraft_engine::nodes::function::definition(operation).map_or(operation, |definition| definition.label);
        let icon = match face {
            crate::function::library::QuickFace::Icon(icon) => Some(icon),
            crate::function::library::QuickFace::Text(_) => None,
        };
        (operation, label, icon)
    });
    let pattern =
        materialcraft_engine::core::PatternNodeKind::ALL.into_iter().map(|kind| (kind.native_id(), kind.label(), Some(crate::pattern::kind::icon_name(kind))));
    let mut seen = BTreeSet::new();
    atomic.chain(function).chain(pattern).filter(|(def, _, _)| seen.insert(*def)).collect()
}

/// Every command of the app, including `node.add.<entry id>` per node entry of `entries` (the session's resolved
/// library entries, the list Preferences binds shortcuts on): the menu catalog's rows
/// first, so the catalog wins a chord an engine command shares, then the graph and view keys, the engine commands, the
/// Recent packages rows and the node keys. `generation` is the session's `library_generation()`, so the catalog's
/// moves when the library's node entries change and the board rebuilds its keymap then.
pub(crate) fn catalog(platform: Platform, entries: &[LibraryEntry], generation: u64) -> AppCatalog {
    // The defaults are one table on every platform (`Ctrl` in a shortcut text is Command on macOS through the
    // keymap's effective modifiers), so `platform` chooses nothing here; the board builds the keymap per platform.
    let _ = platform;
    let (app, graph) = (Scope::app(), scope(GRAPH_SCOPE));
    let mut defs: Vec<CommandDef> = Vec::new();

    for row in CATALOG.iter().filter(|row| row.label != "-") {
        // Ctrl+Q stays the framework's Quit (`window.quit`), which runs from text fields, dialogs and floating panels'
        // windows and asks the main window to close, as main's runtime quit did; File > Exit is the same close.
        let chord = if row.id == "ui.quit" { None } else { row.shortcut };
        let mut row_def = def(CommandRef::new(row.id), row.label, &app, chord).with_kind(kind(row.id));
        if let Some((_, icon)) = ICONS.iter().find(|(id, _)| *id == row.id) {
            row_def = row_def.with_icon(*icon);
        }
        defs.push(row_def);
    }
    for key in GRAPH_DEFAULTS {
        defs.push(def(key.command(), key.label, &graph, Some(key.chord)));
    }
    // The toolbar above the canvases shows the align and quick-node commands, so they are app commands, as the
    // annotation commands beside them are: a toolbar outside every graph-scope instance resolves no graph command.
    for (mode, label, icon) in ALIGN {
        defs.push(def(CommandRef::with_params("graph.align", json!({ "mode": mode })), label, &app, None).with_icon(*icon));
    }
    for (node, label, icon) in quick_nodes() {
        let quick = def(CommandRef::with_params("ui.graph.quickAdd", json!({ "def": node })), label, &app, None);
        defs.push(match icon {
            Some(icon) => quick.with_icon(icon),
            None => quick,
        });
    }
    for (id, label) in MENU_ONLY {
        defs.push(def(CommandRef::new(*id), label, &graph, None));
    }
    for (id, label, icon) in ANNOTATIONS {
        defs.push(def(CommandRef::new(*id), label, &app, None).with_icon(*icon));
    }
    for (id, label) in EXPLORER_ONLY {
        defs.push(def(CommandRef::new(*id), label, &app, None));
    }
    for (home, id, label, chord) in VIEW_KEYS {
        defs.push(def(CommandRef::new(*id), label, &scope(*home), Some(chord)));
    }
    for spec in materialcraft_engine::command_specs() {
        defs.push(def(CommandRef::new(spec.id), spec.label, &app, spec.shortcut));
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        defs.push(def(CommandRef::new("ui.openRecent"), "Open recent package", &app, None));
        defs.push(def(CommandRef::new("ui.clearRecent"), "Clear recent packages", &app, None));
    }
    for entry in entries.iter().filter(|entry| crate::node_shortcuts::bindable(entry)) {
        defs.push(def(CommandRef::new(format!("{NODE_ADD}{}", entry.id)), &entry.label, &graph, None));
    }

    // An id the menu catalog lists keeps the menu's row; the engine's spec of it is not a second def
    let mut keys = BTreeSet::new();
    defs.retain(|def| keys.insert(def.command.key()));

    // The canvases' Hand takes a focused canvas's Space first; production binds Space to the node search and the 2D
    // tiling and has no Space pan
    let delete = menus::shortcut_of("edit.delete").and_then(menus::parse_shortcut).map(Binding::new);
    built(defs, generation)
        .replace_defaults(craft_ui::canvas::MomentaryCommands::Hand.id(), Vec::new())
        // The shared Delete command also binds Backspace. MaterialCraft reserves it for Delete and relink.
        .replace_defaults("edit.delete", delete.into_iter().collect())
}

/// The catalog of `defs`, leaving out a def the board refuses (reported to the log), so the rest still run.
fn built(mut defs: Vec<CommandDef>, generation: u64) -> AppCatalog {
    loop {
        match AppCatalog::new(defs.clone(), generation) {
            Ok(catalog) => return catalog,
            Err(error) => {
                log::error!("a command was left out of the catalog: {error}");
                let before = defs.len();
                if let CommandDefError::Duplicate { command, .. } | CommandDefError::NotApp { command, .. } = &error {
                    defs.retain(|def| def.command.id != *command && def.command.key() != *command);
                }
                // An error that names no def of the list leaves an empty catalog, which has nothing to refuse
                if defs.len() == before {
                    defs.clear();
                }
            }
        }
    }
}

/// What the states of one frame read once for every command.
struct Now {
    editor: EditorTarget,
    graph: bool,
    selected: usize,
    available: Vec<&'static str>,
    /// Whether the pointer is over the open graph editor's canvas: Tab opens the node search only there, and walks
    /// the focus on elsewhere, as main's canvas did.
    over_canvas: bool,
}

impl Now {
    fn of(app: &MaterialCraftApp, ctx: &egui::Context) -> Now {
        let selected = if let Some(editor) = &app.function_editor {
            editor.selection.len()
        } else if crate::pattern::active(app) {
            app.pattern_editor.as_ref().map_or(0, |editor| editor.selection.len())
        } else {
            app.session.selection.len()
        };
        let over_canvas = crate::graph::pointer_over_canvas(app, ctx);
        Now {
            editor: EditorTarget::resolve(app),
            graph: app.session.graph().is_ok(),
            selected,
            available: crate::function::library::available_operations(app),
            over_canvas,
        }
    }
}

/// Whether `command` can run now, before the modality.
fn enabled(app: &MaterialCraftApp, now: &Now, command: &CommandRef) -> bool {
    let id = command.id.as_str();
    if id.starts_with(NODE_ADD) {
        return now.editor == EditorTarget::Material && now.graph;
    }

    if id.starts_with("view2d.") || id.starts_with("view3d.") {
        return true;
    }

    if let Some(target) = crate::explorer::row_target(&command.params) {
        return explorer_enabled(app, &target, id);
    }

    // The Explorer's own commands run only on the row their menu names
    if id.starts_with("ui.explorer.") {
        return false;
    }

    let param = |name: &str| command.params.get(name).and_then(Value::as_str);
    match id {
        "ui.graph.nodeSearch" if param("via").is_some() => {
            now.over_canvas && app.ui.prefs.tab_opens_node_search && menus::enabled_with(app, id, &command.params)
        }
        "graph.align" if param("mode").is_some() => now.selected > 1,
        "ui.graph.quickAdd" => {
            let Some(node) = param("def") else { return false };
            match now.editor {
                EditorTarget::Function => now.available.contains(&node),
                EditorTarget::Material => now.graph && crate::graph::toolbar::ATOMIC_QUICK.iter().any(|group| group.iter().any(|(def, _)| *def == node)),
                EditorTarget::Pattern => materialcraft_engine::core::PatternNodeKind::ALL.iter().any(|kind| kind.native_id() == node),
            }
        }
        _ => menus::enabled_with(app, id, &command.params),
    }
}

/// Whether the row `id` of `target`'s Explorer menu can run now: paste needs the Explorer clipboard, reload and
/// show-in-folder a package file on disk, open-dependencies a linked package file, and the output rows a material
/// graph (for a package, one of its graphs).
fn explorer_enabled(app: &MaterialCraftApp, target: &crate::explorer::ExplorerTarget, id: &str) -> bool {
    let session = &app.session;
    let package = session.package(target.document()).ok();
    match id {
        menus::EXPLORER_UNAVAILABLE => false,
        "explorer.paste" => package.is_some() && session.explorer_clipboard.is_some(),
        "file.reload" | menus::EXPLORER_SHOW_IN_FOLDER => {
            session.open_packages().into_iter().any(|(document, _, path, _)| document == target.document() && path.is_some())
        }
        menus::EXPLORER_OPEN_DEPENDENCIES => package.is_some_and(|package| package.dependencies.keys().any(|path| crate::explorer::is_package_file(path))),
        menus::EXPLORER_COMPUTE | menus::EXPLORER_VIEW_OUTPUTS | menus::EXPLORER_EXPORT_OUTPUTS | menus::EXPLORER_EXPORT_MATERIAL => {
            package.is_some_and(|package| match target {
                crate::explorer::ExplorerTarget::Graph { index, .. } => package.graphs.get(*index).is_some_and(|graph| graph.function.is_none()),
                _ => package.graphs.iter().any(|graph| graph.function.is_none()),
            })
        }
        _ => true,
    }
}

/// The checked state of a toggle or radio command of the menu bar.
fn checked(app: &MaterialCraftApp, id: &str) -> Option<bool> {
    match id {
        "ui.view.graph" => Some(true),
        "ui.graph.snapToGrid" => Some(app.ui.prefs.snap_to_grid),
        "ui.cook.suspend" => Some(app.cooker.suspended),
        "ui.view.toolbar" => Some(app.ui.prefs.show_toolbar),
        id => crate::docking::view_panel(id).map(|panel| app.ui.dock.is_open(panel)),
    }
}

/// Which commands are enabled, checked and shown, for this frame: the catalog's, and the rows of the Explorer menu of
/// the selected row (a right-click selects the row its menu opens on). `into` is rebuilt only when a state differs, so
/// its revision moves only on a change and the rows of a row no longer selected go then.
pub(crate) fn states(app: &MaterialCraftApp, ctx: &egui::Context, into: &mut Tracked<CommandStates>) {
    let modality = Modality::capture(app, ctx);
    let now = Now::of(app, ctx);
    let explorer = app.ui.explorer.selected.as_ref().map_or_else(Vec::new, |target| crate::explorer::row_commands(app, target));
    let wanted: Vec<(CommandRef, CommandState)> = app
        .catalog
        .defs()
        .iter()
        .map(|def| &def.command)
        .chain(&explorer)
        .map(|command| {
            let state = CommandState::new().enabled(modality.allows(&command.id) && enabled(app, &now, command));
            let state = match checked(app, &command.id) {
                Some(checked) => state.checked(checked),
                None => state,
            };
            (command.clone(), state)
        })
        .collect();
    if wanted.iter().any(|(command, state)| into.get(command) != Some(state)) {
        into.edit(|states| {
            *states = CommandStates::new();
            for (command, state) in wanted {
                states.set(command, state);
            }
        });
    }
}

/// Whether `id` acts once per key press: a held key adds no second node and opens no second search.
fn press_only(id: &str) -> bool {
    id.starts_with(NODE_ADD) || id == "ui.graph.nodeSearch"
}

/// Runs the commands that fired since the last frame. The runtime hands each fire over once, in the frame whose
/// input fired it, so a second pass of that frame runs none again. A key's release runs nothing; a held key repeats
/// every command but those that add or open something at the pointer. Ctrl+E does nothing by key where the menu row
/// still edits (a Function or FX-Map editor, a linked graph instance).
pub(crate) fn run_fired(app: &mut MaterialCraftApp, ctx: &egui::Context, fired: &[Fired]) {
    for fire in fired {
        let id = fire.command.id.as_str();
        let runs = match fire.phase {
            FirePhase::Press => true,
            FirePhase::Repeat => !press_only(id),
            FirePhase::Release => false,
        };
        if !runs || (fire.source == FireSource::Key && !crate::graph::editor_actions::shortcut_enabled(app, id)) {
            continue;
        }
        run(app, ctx, &fire.command);
    }
}

/// Runs one command by reference, unless a dialog or prompt blocks it: a node key adds its entry at the pointer, a
/// view command goes to its view, and every other id to the app's UI actions or the engine command of that id.
pub(crate) fn run(app: &mut MaterialCraftApp, ctx: &egui::Context, command: &CommandRef) {
    // The framework's own Select All (its edit library's Cmd+A, fired where a focused canvas lists no edits) is the
    // app's edit.selectAll; its other edit ids are the app's already.
    let id = match command.id.as_str() {
        "edit.select_all" => "edit.selectAll",
        id => id,
    };
    if !Modality::capture(app, ctx).allows(id) {
        return;
    }

    if let Some(entry) = id.strip_prefix(NODE_ADD) {
        add_at_pointer(app, ctx, entry);
        return;
    }

    if id.starts_with("view2d.") && crate::view2d::fired(app, id) {
        return;
    }

    if id.starts_with("view3d.") && crate::view3d::fired(app, ctx, id) {
        return;
    }

    menus::dispatch(app, ctx, id, &command.params);
}

/// Adds the library entry `entry` under the pointer in the material graph. The pointer is its latest position at the
/// fire; with none (it left the window, or a touch ended in the browser) or outside the graph canvas, nothing is
/// added.
fn add_at_pointer(app: &mut MaterialCraftApp, ctx: &egui::Context, entry: &str) {
    let Some(pointer) = ctx.input(|input| input.pointer.latest_pos()) else { return };
    if EditorTarget::resolve(app) != EditorTarget::Material || !app.graph.view.contains(pointer) {
        return;
    }

    let at = app.ui.graph_camera.view(app.graph.view).to_doc(pointer);
    // The node's title row sits under the pointer, centred across the card
    let at = [at.x as f32 - crate::graph::NODE_W * 0.5, at.y as f32 - 20.0];
    app.run("library.add", json!({"entry": entry, "at": at, "snapToGrid": app.ui.prefs.snap_to_grid}));
}

/// The inputs to the menu hierarchy. Individual command states live on the command board.
pub(crate) struct MenuInputs {
    language: craft_i18n::Lang,
    recent_paths: Vec<String>,
    open_recent: bool,
}

/// Rebuild the translated hierarchy when its inputs change. Command shortcuts, enablement and checks stay live.
pub(crate) fn menu_bar(app: &mut MaterialCraftApp, modality: Modality) {
    let language = crate::i18n::lang();
    let recent_paths: &[String] = if cfg!(target_arch = "wasm32") { &[] } else { &app.ui.recent };
    let open_recent = !recent_paths.is_empty() && modality.allows("ui.openRecent");
    if app.menu_inputs.as_ref().is_some_and(|old| old.language == language && old.open_recent == open_recent && old.recent_paths == recent_paths) {
        return;
    }
    app.menu_inputs = Some(MenuInputs { language, recent_paths: recent_paths.to_vec(), open_recent });
    let rows: Vec<craft_menu::Row> = CATALOG.iter().filter(|row| menus::menu_visible(app, row)).map(crate::menu_item::Row::to_craft).collect();
    let tops: Vec<&str> = TOP.iter().map(|top| tr(top)).collect();
    let mut wanted = craft_menu::from_items(&tops, &rows);
    // File > Exit runs the framework's Quit, which holds Ctrl+Q, so the row shows the chord as 0.4.1's did; the
    // control channel's `ui.quit` closes the window the same way.
    for menu in &mut wanted.menus {
        quit_row(&mut menu.children);
    }
    #[cfg(not(target_arch = "wasm32"))]
    recent(app, open_recent, &mut wanted);

    if *app.menu != wanted {
        app.menu.edit(|held| *held = wanted);
    }
}

/// Points the `ui.quit` row among `nodes` at the framework's Quit command.
fn quit_row(nodes: &mut [Node]) {
    for node in nodes {
        match node {
            Node::Item(item) if item.command.id == "ui.quit" => item.command = craft_ui::runtime::commands::QuitCommand::Quit.into(),
            Node::Submenu { children, .. } => quit_row(children),
            _ => {}
        }
    }
}

/// The Recent packages submenu after File > Open: a row per recent path, then Clear recent packages.
#[cfg(not(target_arch = "wasm32"))]
fn recent(app: &MaterialCraftApp, open_recent: bool, bar: &mut MenuBar) {
    let Some(file) = bar.menus.iter_mut().find(|menu| menu.title == tr("File")) else { return };
    let Some(open) = file.children.iter().position(|node| matches!(node, Node::Item(item) if item.command.id == "file.open")) else { return };

    let mut rows: Vec<Node> =
        app.ui.recent.iter().map(|path| Node::Item(Item::new(CommandRef::with_params("ui.openRecent", json!({ "path": path })), path.clone()))).collect();
    rows.push(Node::Separator);
    rows.push(Node::Item(Item::new("ui.clearRecent", tr("Clear recent packages")).english("Clear recent packages")));
    let submenu = Node::submenu(tr("Recent packages"), rows).english("Recent packages").enabled(open_recent);
    file.children.insert(open + 1, submenu);
}

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_engine::NodeLibrary;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn recent_menu_tracks_order_replacement_and_modality() {
        fn recent_rows(app: &MaterialCraftApp) -> (Vec<String>, bool) {
            app.menu
                .menus
                .iter()
                .flat_map(|menu| &menu.children)
                .find_map(|node| match node {
                    Node::Submenu { english: Some(name), children, enabled, .. } if name == "Recent packages" => {
                        let paths = children
                            .iter()
                            .filter_map(|node| match node {
                                Node::Item(item) if item.command.id == "ui.openRecent" => Some(item.label.clone()),
                                _ => None,
                            })
                            .collect();
                        Some((paths, *enabled))
                    }
                    _ => None,
                })
                .unwrap()
        }
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.ui.recent = vec!["A.sbs".into(), "B.sbs".into()];
        menu_bar(&mut app, Modality::Free);
        assert_eq!(recent_rows(&app), (app.ui.recent.clone(), true));
        app.ui.recent = vec!["B.sbs".into(), "C.sbs".into()];
        menu_bar(&mut app, Modality::Free);
        assert_eq!(recent_rows(&app), (app.ui.recent.clone(), true));
        menu_bar(&mut app, Modality::Blocked(crate::shell::modality::Blocker::Dialog));
        assert_eq!(recent_rows(&app), (app.ui.recent.clone(), false));
        app.ui.recent.clear();
        menu_bar(&mut app, Modality::Free);
        assert_eq!(recent_rows(&app), (Vec::new(), false));
    }

    fn node_adds(catalog: &AppCatalog) -> BTreeSet<String> {
        catalog.defs().iter().filter_map(|def| def.command.id.strip_prefix(NODE_ADD).map(str::to_owned)).collect()
    }

    #[test]
    fn node_add_commands_follow_the_library() {
        let plain = NodeLibrary::default();

        // A package graph the Library files under the atomic nodes adds a node entry
        let mut package = materialcraft_engine::sample_session().pkg.clone();
        for graph in &mut package.graphs {
            graph.attributes.category = "Atomic nodes".into();
        }
        let mut grown = NodeLibrary::default();
        grown.packages.insert("sbs://extra.sbs".into(), std::sync::Arc::new(package));

        let entries = |library: &NodeLibrary| library.entries(&library.packages);
        let (before, after) = (catalog(Platform::Linux, &entries(&plain), 1), catalog(Platform::Linux, &entries(&grown), 2));
        for (library, catalog) in [(&plain, &before), (&grown, &after)] {
            let entries = library.entries(&library.packages);
            let bindable: BTreeSet<String> = entries.iter().filter(|entry| crate::node_shortcuts::bindable(entry)).map(|entry| entry.id.clone()).collect();
            assert_eq!(node_adds(catalog), bindable, "one node.add per node entry and none for the other entries");
            assert!(entries.iter().any(|entry| !crate::node_shortcuts::bindable(entry)), "the library also has entries that are not nodes");
        }

        assert!(node_adds(&after).is_superset(&node_adds(&before)) && node_adds(&after).len() > node_adds(&before).len(), "the package adds a node entry");
    }

    /// A graph only the open package's `sbs://` dependencies hold is an atomic node Preferences can bind, so the
    /// app's catalog has its `node.add` command too.
    #[test]
    fn node_add_commands_cover_the_open_packages_dependencies() {
        let mut package = materialcraft_engine::sample_session().pkg.clone();
        for graph in &mut package.graphs {
            graph.attributes.category = "Atomic nodes".into();
        }
        let mut session = materialcraft_engine::new_session();
        let plain: BTreeSet<String> = session.library_entries().iter().map(|entry| entry.id.clone()).collect();
        session.pkg.dependencies.insert("sbs://extra.sbs".into(), std::sync::Arc::new(package));
        let added: BTreeSet<String> = session
            .library_entries()
            .iter()
            .filter(|entry| crate::node_shortcuts::bindable(entry) && !plain.contains(&entry.id))
            .map(|entry| entry.id.clone())
            .collect();
        assert!(!added.is_empty(), "the dependency adds a bindable entry");

        let app = MaterialCraftApp::headless(session, crate::UiState::default());
        assert!(added.is_subset(&node_adds(&app.catalog)), "each entry Preferences can bind has its node.add command");
    }
}

//! MaterialCraft's commands as the framework runs them: the one place that builds `CommandDef`s, and the one path
//! that runs a command by reference.

use std::collections::BTreeSet;

use craft_imaging::ui::raw_develop::RawDevelopCommands;
use craft_keymap::{Binding, CommandDef, CommandKind, CommandRef, CommandScope, Platform, Scope};
use craft_menu::Node;
#[cfg(not(target_arch = "wasm32"))]
use craft_menu::{Item, MenuBar};
use craft_tracked::Tracked;
use craft_ui::runtime::commands::{AppCatalog, CommandDefError, CommandSet as _, CommandState, CommandStates, FirePhase, FireSource, Fired, QuitCommand};
use materialcraft_engine::LibraryEntry;
use serde_json::{Value, json};

use crate::MaterialCraftApp;
use crate::graph::editor_target::EditorTarget;
use crate::i18n::tr;
use crate::menus::{self, CATALOG, TOP};
use crate::node_shortcuts::creation;
use crate::shell::modality::Modality;

/// Commands shared by all three graph editors.
pub(crate) const GRAPH_SCOPE: CommandScope = CommandScope::new("materialcraft.graph");

pub(crate) const EXPLORER_SCOPE: CommandScope = CommandScope::new("materialcraft.explorer");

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
    /// The name shown on the Shortcuts page in Preferences.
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
    GraphKey { id: "ui.graph.find", via: None, label: "Find nodes", chord: "Ctrl+F" },
    GraphKey { id: "ui.graph.resetZoom", via: None, label: "Reset graph zoom", chord: "Z" },
    GraphKey { id: "graph.align", via: Some("horizontal"), label: "Align in a row", chord: "H" },
    GraphKey { id: "graph.align", via: Some("vertical"), label: "Align in a column", chord: "V" },
    GraphKey { id: "graph.align", via: Some("grid"), label: "Snap selected nodes to grid", chord: "S" },
    GraphKey { id: "graph.wire.swap", via: None, label: "Swap links", chord: "X" },
    GraphKey { id: "ui.graph.frame", via: None, label: "Frame graph", chord: "F" },
    GraphKey { id: "ui.graph.nodeSearch", via: None, label: "Open node search", chord: "Space" },
    GraphKey { id: "ui.graph.nodeSearch", via: Some("tab"), label: "Open node search (Tab)", chord: "Tab" },
];

/// The modes of `graph.align`, as the graph toolbar offers them, with their icons.
const ALIGN: &[(&str, &str, &str)] = &[
    ("left", "Align left", "mc-align-left"),
    ("hcenter", "Align center", "mc-align-center"),
    ("right", "Align right", "mc-align-right"),
    ("top", "Align top", "mc-align-top"),
    ("vcenter", "Align middle", "mc-align-middle"),
    ("bottom", "Align bottom", "mc-align-bottom"),
    ("hdistribute", "Distribute horizontally", "mc-distribute-horizontal"),
    ("vdistribute", "Distribute vertically", "mc-distribute-vertical"),
];

/// UI actions only menus show; graph-w8 routes them.
const MENU_ONLY: &[(&str, &str)] = &[
    ("ui.graph.openTab", "Open in new tab"),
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
    (menus::EXPLORER_COMPUTE, "Compute Outputs"),
    (menus::EXPLORER_SHOW_IN_FOLDER, "Show in folder..."),
    (menus::EXPLORER_OPEN_DEPENDENCIES, "Open dependencies"),
    (menus::EXPLORER_VIEW_OUTPUTS, "View Outputs In 3D View"),
    (menus::EXPLORER_EXPORT_OUTPUTS, "Export outputs..."),
    (menus::EXPLORER_EXPORT_MATERIAL, "Export material..."),
    (menus::EXPLORER_EXPORT_MATERIALX, "Export as MaterialX..."),
];

/// Annotation commands the toolbar and menus run with the parameters of the moment, with their icons; the bare id
/// answers every one.
const ANNOTATIONS: &[(&str, &str, &str)] = &[
    ("graph.frame.add", "Add frame around the selection", "mc-frame"),
    ("graph.comment.add", "Add comment", "mc-comment"),
    ("graph.pin.add", "Add navigation pin", "mc-pin"),
];

/// An annotation command can be nested inside a function or pattern editor action.
pub(crate) fn annotation_icon(id: &str) -> Option<craft_behavior::IconId> {
    ANNOTATIONS.iter().find(|(command, ..)| *command == id).map(|(_, _, icon)| craft_behavior::IconId::new(icon))
}

/// The view keys: (scope, command id, label, chord).
const VIEW_KEYS: &[(CommandScope, &str, &str, Option<&str>)] = &[
    (VIEW2D_SCOPE, "view2d.actualPixels", "Actual pixels", Some("Z")),
    (VIEW2D_SCOPE, "view2d.fit", "Fit", Some("F")),
    (VIEW2D_SCOPE, "view2d.tiled", "Tiled view", Some("Space")),
    (VIEW2D_SCOPE, "view2d.sampler", "Color sampler", None),
    (VIEW2D_SCOPE, "view2d.channel.rgba", "RGBA", None),
    (VIEW2D_SCOPE, "view2d.channel.r", "Red", None),
    (VIEW2D_SCOPE, "view2d.channel.g", "Green", None),
    (VIEW2D_SCOPE, "view2d.channel.b", "Blue", None),
    (VIEW2D_SCOPE, "view2d.channel.a", "Alpha", None),
    (VIEW3D_SCOPE, "view3d.frame", "Frame", Some("F")),
    (VIEW3D_SCOPE, "view3d.resetCamera", "Reset Position", Some("R")),
    (VIEW3D_SCOPE, "view3d.resetSelected", "Reset Selected", Some("Shift+R")),
    (VIEW3D_SCOPE, "view3d.saveRender", "Save Render...", Some("Alt+S")),
    (VIEW3D_SCOPE, "view3d.copyRender", "Copy Render to Clipboard", Some("Alt+C")),
    (VIEW3D_SCOPE, "view3d.tool.select", "Selection tool", Some("V")),
    (VIEW3D_SCOPE, "view3d.tool.camera", "Camera tool", None),
    (VIEW3D_SCOPE, "view3d.tool.light", "Light tool", None),
];

/// The icons shared by command rows and toolbar buttons.
const ICONS: &[(&str, &str)] = &[
    ("ui.newGraph", "mc-new"),
    ("ui.newFunctionGraph", "mc-new-function"),
    ("file.newPackage", "mc-new-package"),
    ("file.saveAll", "mc-save"),
    // The catalogue's `open` is an external-link arrow; File > Open shows a folder.
    ("file.open", "mc-folder"),
    ("file.save", "mc-save"),
    ("edit.undo", "mc-undo"),
    ("edit.redo", "mc-redo"),
    // Export renders the current graph outputs.
    ("ui.export", "mc-camera"),
    ("ui.graph.snapToGrid", "mc-grid"),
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
    if matches!(id, "ui.maximizePanel" | "ui.view.graph" | "ui.graph.snapToGrid" | "ui.cook.suspend") || crate::docking::view_panel(id).is_some() {
        CommandKind::Toggle
    } else {
        CommandKind::Command
    }
}

/// Each quick-add command registered for material, Function, and FX-Map editors.
fn quick_nodes() -> Vec<(&'static str, &'static str, &'static str)> {
    // Share definition ids with the toolbar
    let quick = crate::graph::toolbar::ATOMIC_QUICK.iter().flat_map(|group| group.iter().copied());
    let atomic = quick.chain(std::iter::once(crate::graph::toolbar::DOT)).map(|(def, icon): (&'static str, &'static str)| {
        let label: &'static str = materialcraft_engine::nodes::find(def).map_or(def, |definition| definition.label);
        (def, label, icon)
    });
    let function = crate::function::library::QUICK_COMMANDS.iter().map(|&operation| {
        let label = materialcraft_engine::nodes::function::definition(operation).map_or(operation, |definition| definition.label);
        (operation, label, crate::function::library::operation_icon(operation))
    });
    let pattern =
        materialcraft_engine::core::PatternNodeKind::ALL.into_iter().map(|kind| (kind.native_id(), kind.label(), crate::pattern::kind::icon_name(kind)));
    let mut seen = BTreeSet::new();
    atomic.chain(function).chain(pattern).filter(|(def, _, _)| seen.insert(*def)).collect()
}

/// Every command of the app, including `node.add.<entry id>` per node entry of `entries` (the session's resolved
/// library entries, the list Preferences binds shortcuts on): the menu catalog's rows
/// first, so the catalog wins a chord an engine command shares, then the graph and view keys, the engine commands, the
/// Recent packages rows and the node keys. `generation` is the session's `library_generation()`, so the catalog's
/// moves when the library's node entries change and the board rebuilds its keymap then.
pub(crate) fn catalog(platform: Platform, entries: &[LibraryEntry], generation: u64) -> AppCatalog {
    let (app, graph) = (Scope::app(), scope(GRAPH_SCOPE));
    let mut defs: Vec<CommandDef> = Vec::new();

    for row in CATALOG.iter().filter(|row| row.label != "-") {
        let mut row_def = def(CommandRef::new(row.id), row.label, &app, row.shortcut).with_kind(kind(row.id));
        if let Some((_, icon)) = ICONS.iter().find(|(id, _)| *id == row.id) {
            row_def = row_def.with_icon(*icon);
        }
        defs.push(row_def);
    }

    for key in GRAPH_DEFAULTS {
        defs.push(def(key.command(), key.label, &graph, Some(key.chord)));
    }

    let explorer = scope(EXPLORER_SCOPE);
    for (id, label, chord) in [
        ("ui.explorer.openRow", "Open a graph", "Enter"),
        ("ui.explorer.renameRow", "Rename a graph or folder", "F2"),
        ("ui.explorer.removeRow", "Remove a graph or folder", "Delete"),
        ("ui.explorer.close", "Close graph tab or package", if platform == Platform::Mac { "Ctrl+W" } else { "Ctrl+F4" }),
        ("ui.explorer.reload", "Reload package", "Ctrl+R"),
    ] {
        defs.push(def(CommandRef::new(id), label, &explorer, Some(chord)));
    }

    // The toolbar lies outside each canvas and needs app-scoped commands
    for (mode, label, icon) in ALIGN {
        defs.push(def(CommandRef::with_params("graph.align", json!({ "mode": mode })), label, &app, None).with_icon(*icon));
    }

    for (node, label, icon) in quick_nodes() {
        let quick = def(CommandRef::with_params("ui.graph.quickAdd", json!({ "def": node })), label, &app, None);
        defs.push(quick.with_icon(icon));
    }

    for (id, label) in MENU_ONLY {
        defs.push(def(CommandRef::new(*id), label, &graph, None));
    }

    for (id, label, icon) in ANNOTATIONS {
        defs.push(def(CommandRef::new(*id), label, &app, None).with_icon(*icon));
    }
    defs.push(def(CommandRef::new("ui.graph.exportView"), "Export the full graph view at 1:1 resolution", &app, None).with_icon("camera"));

    // Ctrl+B belongs to Export outputs, so Reexport starts unbound
    defs.push(def(CommandRef::new("ui.graph.reexport"), "Reexport outputs", &app, None));
    for (id, label) in EXPLORER_ONLY {
        defs.push(def(CommandRef::new(*id), label, &app, None));
    }

    for (home, id, label, chord) in VIEW_KEYS {
        defs.push(def(CommandRef::new(*id), label, &scope(*home), *chord));
    }

    for spec in materialcraft_engine::command_specs() {
        // Clearing a dialog shortcut must not expose the raw engine command
        let shortcut = if matches!(spec.id, "file.new" | "file.export") { None } else { spec.shortcut };
        defs.push(def(CommandRef::new(spec.id), spec.label, &app, shortcut));
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        defs.push(def(CommandRef::new("ui.openRecent"), "Open recent package", &app, None));
        defs.push(def(CommandRef::new("ui.clearRecent"), "Clear recent packages", &app, None));
    }

    for editor in EditorTarget::ALL {
        let nodes = scope(editor.node_scope());
        for entry in entries.iter().filter(|entry| editor.binds(entry)) {
            let command = CommandRef::new(format!("{}{}", editor.node_prefix(), entry.id));
            defs.push(def(command, &entry.label, &nodes, None));
        }
    }

    // An id the menu catalog lists keeps the menu's row; the engine's spec of it is not a second def
    let mut keys = BTreeSet::new();
    defs.retain(|def| keys.insert(def.command.key()));

    // Reserve Space for node search and 2D tiling instead of panning
    let delete = menus::shortcut_of("edit.delete").and_then(menus::parse_shortcut).map(Binding::new);
    let redo = menus::shortcut_of("edit.redo").and_then(menus::parse_shortcut).map(Binding::new);
    built(defs, generation)
        .replace_defaults("window.quit", Vec::new())
        .replace_defaults("edit.cut", Vec::new())
        // Clearing a MaterialCraft edit shortcut must also free it in the linked command sets
        .replace_defaults("edit.select_all", Vec::new())
        .replace_defaults(RawDevelopCommands::SelectAll.id(), Vec::new())
        .replace_defaults(RawDevelopCommands::CopySettings.id(), Vec::new())
        .replace_defaults(RawDevelopCommands::PasteSettings.id(), Vec::new())
        .replace_defaults("edit.redo", redo.into_iter().collect())
        .replace_defaults(craft_ui::canvas::MomentaryCommands::Hand.id(), Vec::new())
        // Backspace is reserved for Delete and relink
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
    /// For the checks that cache by frame, such as whether a package is read-only.
    ctx: egui::Context,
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
            ctx: ctx.clone(),
        }
    }
}

/// Keep mouse alternatives in the same scopes, with the same enabled checks as keyboard commands.
pub(crate) fn pointer_shortcut(
    app: &mut MaterialCraftApp,
    ctx: &egui::Context,
    panel: crate::docking::Panel,
    pos: egui::Pos2,
    input: crate::gesture::Pointer,
    platform: Platform,
) -> bool {
    use crate::docking::Panel;
    use crate::gesture::{Button, Pointer};

    // Older profiles could assign the selection click to a command
    if input == Pointer::plain(Button::Left) {
        return false;
    }

    for (id, alternatives) in &app.ui.prefs.pointer_shortcuts {
        if !alternatives.iter().any(|key| key.matches(input, platform)) {
            continue;
        }
        if id == "window.quit" {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return true;
        }
        let Some(command) = CommandRef::parse_key(id) else { continue };
        let Some(def) = app.catalog.defs().iter().find(|def| def.command == command) else { continue };
        let scope = match panel {
            Panel::Graph => GRAPH_SCOPE,
            Panel::View2d => VIEW2D_SCOPE,
            Panel::View3d => VIEW3D_SCOPE,
            Panel::Explorer => EXPLORER_SCOPE,
            _ => continue,
        };
        if (def.scope.is_app() || def.scope.as_str() == scope.name() || panel == Panel::Graph && creation(&command.id).is_some())
            && enabled(app, &Now::of(app, ctx), &command)
        {
            if let Some((editor, entry)) = creation(&command.id) {
                return add_at(app, pos, editor, entry);
            }
            run(app, ctx, &command);
            return true;
        }
    }
    false
}

/// Whether `command` can run now, before the modality.
fn enabled(app: &MaterialCraftApp, now: &Now, command: &CommandRef) -> bool {
    let id = command.id.as_str();
    if let Some((target, _)) = creation(id) {
        return now.editor == target && now.graph;
    }

    if id.starts_with("view2d.") || id.starts_with("view3d.") {
        return true;
    }

    if let Some(target) = crate::explorer::row_target(&command.params) {
        return explorer_enabled(app, now, &target, id);
    }

    if crate::explorer::package_shortcut(id).is_some() {
        return app.ui.explorer.selected.is_some() || app.session.has_package();
    }

    if crate::explorer::row_shortcut(app, id).is_some() {
        return true;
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
        "graph.align" if param("via") == Some("grid") => now.selected > 0,
        "graph.align" => now.selected > 1,
        "ui.graph.quickAdd" => {
            let Some(node) = param("def") else { return false };
            match now.editor {
                EditorTarget::Function => now.available.contains(&node),
                EditorTarget::Material => now.graph && crate::graph::toolbar::is_quick(node),
                EditorTarget::Pattern => materialcraft_engine::core::PatternNodeKind::ALL.iter().any(|kind| kind.native_id() == node),
            }
        }
        _ => menus::enabled_with(app, id, &command.params),
    }
}

/// Whether the row `id` of `target`'s Explorer menu can run now: paste needs the Explorer clipboard, reload and
/// show-in-folder a package file on disk, open-dependencies a linked package file, and the output rows a material
/// graph (for a package, one of its graphs).
fn explorer_enabled(app: &MaterialCraftApp, now: &Now, target: &crate::explorer::ExplorerTarget, id: &str) -> bool {
    if crate::explorer::unavailable_reason(app, &now.ctx, target, id).is_some() {
        return false;
    }

    let session = &app.session;
    let package = session.package(target.document()).ok();
    match id {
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
        "ui.maximizePanel" => Some(app.ui.dock.is_maximized()),
        "ui.view.graph" => Some(app.ui.dock.is_open(crate::docking::Panel::Graph)),
        "ui.graph.snapToGrid" => Some(app.ui.prefs.snap_to_grid),
        "ui.cook.suspend" => Some(app.cooker.suspended),
        id => crate::docking::view_panel(id).map(|panel| app.ui.dock.is_open(panel)),
    }
}

/// Which commands are enabled, checked and shown, for this frame: the catalog's, and the rows of the Explorer menu of
/// the selected row (a right-click selects the row its menu opens on). `into` is rebuilt only when a state differs, so
/// its revision moves only on a change and the rows of a row no longer selected go then.
pub(crate) fn states(app: &MaterialCraftApp, ctx: &egui::Context, into: &mut Tracked<CommandStates>) {
    let modality = Modality::capture(app, ctx);
    let now = Now::of(app, ctx);
    let mut explorer = app.ui.explorer.selected.as_ref().map_or_else(Vec::new, |target| crate::explorer::row_commands(app, target));

    // The catalog covers active Save and the package menu supplies its own targeted Save
    if !matches!(app.ui.explorer.selected, Some(crate::explorer::ExplorerTarget::Package { .. }))
        && let Some((_, save)) = crate::explorer::inactive_package_save(app)
    {
        explorer.push(save);
    }

    let wanted: Vec<(&CommandRef, CommandState)> = app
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
            (command, state)
        })
        .collect();

    if wanted.iter().any(|(command, state)| into.get(command) != Some(state)) {
        into.edit(|states| {
            *states = CommandStates::new();
            for (command, state) in wanted {
                states.set(command.clone(), state);
            }
        });
    }
}

/// Whether `id` acts once per key press: a held key adds no second node and opens no second search.
fn press_only(id: &str) -> bool {
    creation(id).is_some()
        || matches!(
            id,
            "ui.graph.nodeSearch" | "ui.maximizePanel" | "ui.cook.suspend" | "ui.clearCache" | "graph.node.disable" | "view2d.tiled" | "view2d.sampler"
        )
        || id.starts_with("ui.explorer.")
}

/// Runs the commands that fired since the last frame. The runtime hands each fire over once, in the frame whose
/// input fired it, so a second pass of that frame runs none again. A key's release runs nothing; a held key repeats
/// every command but those that add or open something at the pointer. Ctrl+E does nothing by key where the menu row
/// still edits (a linked graph instance with that preference off).
pub(crate) fn run_fired(app: &mut MaterialCraftApp, ctx: &egui::Context, fired: &[Fired]) {
    for fire in fired {
        // The runtime already requested a window close, so skip engine dispatch
        if QuitCommand::from_ref(&fire.command).is_some() {
            continue;
        }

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

    if let Some((editor, entry)) = creation(id) {
        if let Some(pos) = ctx.input(|input| input.pointer.latest_pos()) {
            add_at(app, pos, editor, entry);
        }
        return;
    }

    if id.starts_with("view2d.") && crate::view2d::fired(app, id) {
        return;
    }

    if id.starts_with("view3d.") && crate::view3d::fired(app, ctx, id) {
        return;
    }

    if let Some(action) = crate::explorer::package_shortcut(id) {
        crate::explorer::run_package_shortcut(app, action);
        return;
    }

    if let Some((target, action)) = crate::explorer::row_shortcut(app, id) {
        crate::explorer::fired(app, ctx, target, action, &command.params);
        return;
    }

    menus::dispatch(app, ctx, id, &command.params);
}

/// A shortcut uses the active canvas transform and the same target checks as dropping a library item.
fn add_at(app: &mut MaterialCraftApp, pointer: egui::Pos2, editor: EditorTarget, id: &str) -> bool {
    use materialcraft_engine::{LibraryCanvas, LibraryItem};

    let view = crate::annotation::camera(app);
    if !view.rect.contains(pointer) || editor != EditorTarget::resolve(app) {
        return false;
    }

    let entries = crate::library::entries(app);
    let Some(entry) = entries.iter().find(|entry| entry.id == id && editor.binds(entry)) else { return false };
    let target = crate::library::LibraryTarget::of(app);
    if !target.takes(entry) {
        app.toast(tr("This function can't use this node"), true);
        return true;
    }

    // Center the node title under the pointer, just like the node search
    let at = view.to_doc(pointer);
    let at = [at.x as f32 - crate::graph::NODE_W * 0.5, at.y as f32 - 20.0];
    if entry.canvas == LibraryCanvas::Any {
        crate::library::add_graph_item(app, entry, at);
    } else if let LibraryItem::Pattern { kind } = entry.item {
        crate::pattern::library::add_at(app, kind, at);
    } else if let Some(payload) = crate::library::function_payload(&target, entry) {
        if let Some(mut function) = app.function_editor.take() {
            crate::function::library::insert(app, &mut function, &payload, at);
            app.function_editor = Some(function);
        }
    } else {
        app.run("library.add", json!({"entry": id, "at": at, "snapToGrid": app.ui.prefs.snap_to_grid}));
    }
    true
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
    let rows: Vec<craft_menu::Row> = menus::BAR.iter().filter(|row| menus::menu_visible(app, row)).map(crate::menu_item::Row::to_craft).collect();
    let tops: Vec<&str> = TOP.iter().map(|top| tr(top)).collect();
    let mut wanted = craft_menu::from_items(&tops, &rows);
    // The Exit row and its user binding both go through the framework's close request.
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
            Node::Item(item) if item.command.id == "ui.quit" => item.command = QuitCommand::Quit.into(),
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

    #[test]
    fn sampler_shortcut_toggles_once_per_press() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let ctx = egui::Context::default();
        let fire = |phase| Fired::new(CommandRef::new("view2d.sampler"), FireSource::Key, phase, 0.0);

        for paused in [false, true, false] {
            run_fired(&mut app, &ctx, &[fire(FirePhase::Press), fire(FirePhase::Repeat), fire(FirePhase::Release)]);

            assert!(app.session.view2d.information);
            assert_eq!(app.view2d.sampler_paused, paused);
        }
    }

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
        catalog.defs().iter().filter_map(|def| def.command.id.strip_prefix(crate::node_shortcuts::NODE_ADD).map(str::to_owned)).collect()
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
            let bindable: BTreeSet<String> = entries.iter().filter(|entry| EditorTarget::Material.binds(entry)).map(|entry| entry.id.clone()).collect();
            assert_eq!(node_adds(catalog), bindable, "one node.add per node entry and none for the other entries");
            assert!(entries.iter().any(|entry| !EditorTarget::Material.binds(entry)), "the library also has entries that are not nodes");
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
            .filter(|entry| EditorTarget::Material.binds(entry) && !plain.contains(&entry.id))
            .map(|entry| entry.id.clone())
            .collect();
        assert!(!added.is_empty(), "the dependency adds a bindable entry");

        let app = MaterialCraftApp::headless(session, crate::UiState::default());
        assert!(added.is_subset(&node_adds(&app.catalog)), "each entry Preferences can bind has its node.add command");
    }
}

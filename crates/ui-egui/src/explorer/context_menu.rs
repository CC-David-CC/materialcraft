use super::ExplorerTarget;
use crate::i18n::tr;
use crate::menus::{self, Row};
use craft_keymap::CommandRef;
use craft_menu::{Item, Node};
use craft_ui::contract::ShowContainer as _;
use craft_ui::menu::Menu;
use serde_json::{Value, json};

#[cfg(test)]
#[path = "context_menu.test.rs"]
mod tests;

/// The parameter an Explorer row's command carries its right-clicked item in.
const TARGET: &str = "explorer";

/// The parameter a graph row's command carries the graph's path in: the command runs a frame after the click, when
/// another edit may have moved the graph to another index.
const GRAPH: &str = "graphPath";

/// Rows the browser can't offer: it has no folders to show or package files to open
fn hidden(command: &str) -> bool {
    cfg!(target_arch = "wasm32") && matches!(command, menus::EXPLORER_SHOW_IN_FOLDER | menus::EXPLORER_OPEN_DEPENDENCIES)
}

/// A row of a resource folder's own menu.
const fn folder_row(label: &'static str, id: &'static str, shortcut: &'static str) -> Row {
    Row { menu: "explorer.folder", sub: None, label, id, shortcut: Some(shortcut) }
}

/// The separator row.
const SEPARATOR: Row = Row { menu: "explorer.folder", sub: None, label: "-", id: "", shortcut: None };

/// The rows the menu of `target` lists, in order (a separator is the label `"-"`), without those the platform hides.
/// `show`, `commands` and `offers` read exactly these, so they cannot drift.
fn listed(target: &ExplorerTarget) -> Vec<Row> {
    let mut rows = match target {
        ExplorerTarget::Package { .. } => menus::EXPLORER_PACKAGE.to_vec(),
        // Resource folders hold folders and resources, not graphs
        ExplorerTarget::Folder { .. } if target.is_resources() => {
            let mut rows: Vec<Row> = menus::EXPLORER_NEW.iter().filter(|row| row.id == "folder.create").copied().collect();
            rows.extend_from_slice(menus::EXPLORER_IMPORT);
            if !target.is_resources_root() {
                rows.extend([SEPARATOR, folder_row("Rename", "folder.rename", "F2"), folder_row("Remove", "folder.remove", "Delete")]);
            }
            rows
        }
        ExplorerTarget::Folder { .. } => {
            let mut rows = menus::EXPLORER_NEW.to_vec();
            rows.push(SEPARATOR);
            rows.extend_from_slice(menus::EXPLORER_FOLDER);
            rows
        }
        ExplorerTarget::Graph { .. } => menus::EXPLORER_GRAPH.to_vec(),
        ExplorerTarget::Resource { .. } => menus::EXPLORER_RESOURCE.to_vec(),
        ExplorerTarget::Node { .. } => Vec::new(),
    };
    rows.retain(|row| !hidden(row.id));
    rows
}

/// The command a row of `target`'s menu fires: its id with the target. A row MaterialCraft does not offer yet keeps
/// its label as well, which tells such rows apart.
fn command(target: &ExplorerTarget, row: &Row, path: Option<&str>) -> CommandRef {
    let mut params = json!({});
    params[TARGET] = json!(target);
    if let Some(path) = path {
        params[GRAPH] = json!(path);
    }

    if row.id == menus::EXPLORER_UNAVAILABLE {
        params["row"] = json!(row.label);
    }

    CommandRef::with_params(row.id, params)
}

/// Build only the Save row when the toolbar targets another package.
pub(super) fn package_save(document: u64) -> Option<CommandRef> {
    let row = menus::EXPLORER_PACKAGE.iter().find(|row| row.id == "file.save")?;
    Some(command(&ExplorerTarget::Package { document }, row, None))
}

/// The command row of one table row, or a separator.
fn node(map: Option<&craft_keymap::Keymap>, target: &ExplorerTarget, row: &Row, path: Option<&str>, bundled: bool) -> Node {
    if row.label == "-" {
        return Node::Separator;
    }

    let mut item = Item::new(command(target, row, path), tr(row.label)).english(row.label);

    if row.id == menus::EXPLORER_UNAVAILABLE {
        let reason = tr("Not available yet");
        item = item.enabled(false);
        item = if row.sub == Some("Link") { item.disabled_reason(reason) } else { item.tooltip(reason) };
    }
    if bundled && super::requires_writable_package(row.id) {
        item = item.disabled_reason(tr(super::read_only_package::READ_ONLY_HINT));
    }

    let shortcut = match row.id {
        "graph.open" => Some("ui.explorer.openRow"),
        "graph.rename" | "folder.rename" => Some("ui.explorer.renameRow"),
        "graph.delete" | "folder.remove" => Some("ui.explorer.removeRow"),
        "file.reload" => Some("ui.explorer.reload"),
        "package.close" => Some("ui.explorer.close"),
        _ => None,
    };
    let chord = match (map, shortcut) {
        (Some(map), Some(id)) => map.bindings(&CommandRef::new(id)).iter().find_map(|binding| binding.trigger.chord()),
        _ => row.shortcut.and_then(menus::parse_shortcut),
    };
    if let Some(chord) = chord {
        item = item.shortcut(chord);
    }

    Node::Item(item)
}

/// The menu of `target` as command rows; consecutive rows that share a submenu become that submenu, whose rows show no
/// shortcut.
fn nodes(map: Option<&craft_keymap::Keymap>, target: &ExplorerTarget, path: Option<&str>, bundled: bool) -> Vec<Node> {
    let rows = listed(target);
    let mut nodes = Vec::new();
    let mut at = 0;
    while at < rows.len() {
        let row = rows[at];
        let Some(label) = row.sub else {
            nodes.push(node(map, target, &row, path, bundled));
            at += 1;
            continue;
        };

        let end = rows[at..].iter().position(|entry| entry.sub != Some(label)).map_or(rows.len(), |len| at + len);
        let children = rows[at..end].iter().map(|entry| node(map, target, &Row { shortcut: None, ..*entry }, path, bundled)).collect();

        // Bundled-package users can open Import and Link to read why their actions are disabled
        nodes.push(Node::submenu(tr(label), children).english(label).open_with_disabled_children(bundled && matches!(label, "Import" | "Link")));
        at = end;
    }
    nodes
}

/// The name of the menu for the access tree: the kind of row it hangs from.
fn kind(target: &ExplorerTarget) -> &'static str {
    match target {
        ExplorerTarget::Package { .. } => "Package menu",
        ExplorerTarget::Folder { .. } => "Folder menu",
        ExplorerTarget::Graph { .. } => "Graph menu",
        ExplorerTarget::Node { .. } => "Node menu",
        ExplorerTarget::Resource { .. } => "Resource menu",
    }
}

/// Shows the context menu of a package, folder, graph or resource, hung from the `List`'s response. Its rows fire their
/// commands with the target; `menus::dispatch` runs them. A node has no menu.
/// `bundled` is set when the package is one of MaterialCraft's own library packages.
pub(super) fn show(ui: &mut egui::Ui, opener: &egui::Response, target: &ExplorerTarget, path: Option<&str>, bundled: bool) {
    let map = craft_ui::runtime::commands::keymap(ui.ctx());
    let rows = nodes(map.as_deref(), target, path, bundled);
    if !rows.is_empty() {
        let _ = Menu::context(tr(kind(target)), opener).show(ui, |ui, _| craft_menu::context::rows(ui, &rows));
    }
}

/// Every command the menu of `target` fires, for the command states.
pub(crate) fn commands(target: &ExplorerTarget, path: Option<&str>) -> Vec<CommandRef> {
    listed(target).iter().filter(|row| row.label != "-").map(|row| command(target, row, path)).collect()
}

/// The right-clicked item an Explorer row's command `params` carry.
pub(crate) fn target(params: &Value) -> Option<ExplorerTarget> {
    serde_json::from_value(params.get(TARGET)?.clone()).ok()
}

/// The path of the graph a graph row's command `params` carry.
pub(super) fn graph_path(params: &Value) -> Option<&str> {
    params.get(GRAPH)?.as_str()
}

/// True when the target's row menu lists the command and the platform does not hide it, built from the same rows as `show`.
pub(super) fn offers(target: &ExplorerTarget, command: &str) -> bool {
    command != menus::EXPLORER_UNAVAILABLE && listed(target).iter().any(|row| row.label != "-" && row.id == command)
}

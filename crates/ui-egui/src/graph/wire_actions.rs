use super::{WireRef, editor_target::EditorTarget};
use crate::{MaterialCraftApp, i18n::tr};
use craft_behavior::Selection;
use craft_keymap::CommandRef;
use craft_menu::{Item, Node};
use craft_ui::{contract::ShowContainer as _, menu::Menu};
use egui::Pos2;
use serde_json::{Value, json};

/// Resolve live Function or FX-Map links in pick order. Index only the selection,
/// so looking up a few wires does not allocate an entry for every graph edge.
pub(crate) fn selected_links(ids: &[u64], mut wires: impl Iterator<Item = WireRef>) -> Vec<WireRef> {
    if let [id] = ids {
        return wires.find(|wire| super::wire_id(wire) == *id).into_iter().collect();
    }

    let mut picked: std::collections::HashMap<_, _> = ids.iter().map(|id| (*id, None)).collect();
    for wire in wires {
        if let Some(hit) = picked.get_mut(&super::wire_id(&wire)) {
            *hit = Some(wire);
        }
    }
    ids.iter().filter_map(|id| picked.remove(id).flatten()).collect()
}

/// Runs an edit against the selected links and clears their selection after deletion.
pub(crate) fn edit(
    app: &mut MaterialCraftApp,
    refs: &[WireRef],
    selection: &mut Selection<u64>,
    target: Option<materialcraft_engine::SelectionTarget>,
    command: &str,
) -> bool {
    if refs.is_empty() || (command == "graph.wire.swap" && !can_swap(app, refs, target.as_ref())) {
        return false;
    }
    if app.run(command, parameters(app, refs, target.as_ref())).is_some() && command == "graph.wire.delete" {
        *selection = Selection::default();
    }
    true
}

fn wire_list(wires: &[WireRef]) -> Value {
    Value::Array(wires.iter().map(|(to, port)| json!({"to": to.0, "toPort": port})).collect())
}

/// Deletes the nodes and explicit links in one undoable selection edit.
pub(crate) fn delete_selection(app: &mut MaterialCraftApp, command: &str, mut parameters: Value, wires: &[WireRef]) -> bool {
    parameters["wires"] = wire_list(wires);
    app.run(command, parameters).is_some()
}

fn parameters(app: &MaterialCraftApp, wires: &[WireRef], target: Option<&materialcraft_engine::SelectionTarget>) -> Value {
    let mut parameters = json!({"graph": app.session.graph, "wires": wire_list(wires)});
    match target {
        Some(materialcraft_engine::SelectionTarget::Function(target)) => parameters["function"] = json!(target),
        Some(materialcraft_engine::SelectionTarget::Pattern(owner)) => parameters["pattern"] = json!(owner.0),
        None => {}
    }
    parameters
}

fn can_swap(app: &MaterialCraftApp, wires: &[WireRef], target: Option<&materialcraft_engine::SelectionTarget>) -> bool {
    wires.len() == 2 && materialcraft_engine::wire_swap::available(&app.session, &parameters(app, wires, target))
}

/// Reports whether a wire command can run for the current selection.
pub(crate) fn enabled(
    app: &MaterialCraftApp,
    command: &str,
    refs: impl FnOnce() -> Vec<WireRef>,
    target: Option<&materialcraft_engine::SelectionTarget>,
) -> Option<bool> {
    match command {
        "graph.wire.swap" => Some(can_swap(app, &refs(), target)),
        "graph.wire.delete" => Some(!refs().is_empty()),
        "edit.deleteRelink" if matches!(target, Some(materialcraft_engine::SelectionTarget::Pattern(_))) => None,
        "edit.delete" | "edit.deleteRelink" => (!refs().is_empty()).then_some(true),
        _ => None,
    }
}

fn invoke_selected(app: &mut MaterialCraftApp, command: &str) -> bool {
    match EditorTarget::resolve(app) {
        EditorTarget::Function => {
            let Some(mut editor) = app.function_editor.take() else { return false };
            let refs = editor.selected_wire_refs(app);
            let target = editor.command_target().map(materialcraft_engine::SelectionTarget::Function);
            let mut selection = std::mem::take(&mut editor.selected_wires);
            let handled = edit(app, &refs, &mut selection, target, command);
            editor.selected_wires = selection;
            app.function_editor = Some(editor);
            handled
        }
        EditorTarget::Pattern => {
            let Some(mut editor) = app.pattern_editor.take() else { return false };
            let refs = editor.selected_wire_refs(app);
            let target = Some(materialcraft_engine::SelectionTarget::Pattern(editor.node));
            let mut selection = std::mem::take(&mut editor.selected_wires);
            let handled = edit(app, &refs, &mut selection, target, command);
            editor.selected_wires = selection;
            app.pattern_editor = Some(editor);
            handled
        }
        EditorTarget::Material => {
            let refs = app.graph.selected_wire_refs();
            let mut selection = std::mem::take(&mut app.graph.selected_wires);
            let handled = edit(app, &refs, &mut selection, None, command);
            app.graph.selected_wires = selection;
            handled
        }
    }
}

/// Deletes the selected links in the active graph editor.
pub fn delete_selected_wires(app: &mut MaterialCraftApp) -> bool {
    invoke_selected(app, "graph.wire.delete")
}

/// Swaps the sources of the selected links in the active graph editor.
pub fn swap_selected_wires(app: &mut MaterialCraftApp) -> bool {
    invoke_selected(app, "graph.wire.swap")
}

/// The drawing editor supplies its live selection, including while borrowed out of the app.
pub(crate) fn swap_row(app: &MaterialCraftApp, selected: &[WireRef], target: Option<&materialcraft_engine::SelectionTarget>) -> Option<Node> {
    can_swap(app, selected, target).then(|| Item::new(CommandRef::new("graph.wire.swap"), tr("Swap links")).into())
}

/// Shows the context menu for a link, with actions routed through the command board. The selected links are the active
/// editor's own, so the Delete row's label and count follow the graph the link is in.
pub(crate) fn wire_menu(
    app: &MaterialCraftApp,
    ui: &mut egui::Ui,
    opener: &egui::Response,
    wire: &WireRef,
    at: Pos2,
    selected: &[WireRef],
    target: Option<&materialcraft_engine::SelectionTarget>,
) {
    let delete_label = if selected.len() >= 2 { tr("Delete selected links") } else { tr("Delete link") };
    let mut rows = Vec::new();
    // Only the material graph takes a reroute dot; the other editors refuse `graph.*` commands they do not list.
    if target.is_none() {
        rows.push(
            Item::new(CommandRef::with_params("graph.wire.insertDot", json!({"to": wire.0.0, "toPort": wire.1, "at": [at.x, at.y]})), tr("Insert reroute dot"))
                .into(),
        );
    }
    if let Some(row) = swap_row(app, selected, target) {
        rows.push(row);
    }
    rows.push(Item::new(CommandRef::new("graph.wire.delete"), delete_label).into());
    Menu::context(tr("Link"), opener).show(ui, |ui, _| {
        craft_menu::context::rows(ui, &rows);
    });
}

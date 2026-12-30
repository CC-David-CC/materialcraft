use super::PatternEditor;
use crate::MaterialCraftApp;

pub(crate) fn active(app: &MaterialCraftApp) -> bool {
    app.pattern_editor.as_ref().is_some_and(|editor| {
        editor.graph == app.session.graph && app.session.graph().is_ok_and(|graph| graph.node(editor.node).is_ok_and(|node| node.def == "fx_map"))
    })
}

pub(crate) fn enabled(app: &MaterialCraftApp, command: &str) -> Option<bool> {
    if !active(app) {
        return None;
    }

    if let Some(enabled) = editor_enabled(app, app.pattern_editor.as_ref()?, command) {
        return Some(enabled);
    }
    match command {
        "ui.graph.snapToGrid"
        | "graph.cook"
        | "graph.align"
        | "edit.finish"
        | "graph.frame.add"
        | "graph.comment.add"
        | "graph.pin.add"
        | "ui.graph.nextPin"
        | "ui.graph.previousPin"
        // The canvas keys (Space, Tab, F) run here as in the material graph
        | "ui.graph.find" | "ui.graph.resetZoom" | "ui.graph.nodeSearch"
        | "ui.graph.frame"
        // The toolbar's FX-Map node buttons (`graph::actions` adds the node)
        | "ui.graph.quickAdd" => None,
        command
            if command.starts_with("graph.")
                || command.starts_with("ui.graph.")
                || command.starts_with("edit.") && !matches!(command, "edit.undo" | "edit.redo") =>
        {
            Some(false)
        }
        _ => None,
    }
}

pub(crate) fn invoke(app: &mut MaterialCraftApp, command: &str) -> bool {
    let Some(allowed) = enabled(app, command) else { return false };

    if !allowed {
        return true;
    }

    let Some(mut editor) = app.pattern_editor.take() else { return true };

    invoke_editor(app, &mut editor, command);
    app.pattern_editor = Some(editor);
    true
}

pub(super) fn invoke_editor(app: &mut MaterialCraftApp, editor: &mut PatternEditor, command: &str) {
    if app.session.annotation_selection.is_some() && matches!(command, "edit.delete" | "edit.deleteRelink") {
        app.run(command, serde_json::json!({}));
        return;
    }
    if editor_enabled(app, editor, command) != Some(true) {
        return;
    }
    let wires = editor.selected_wire_refs(app);
    if matches!(command, "edit.delete" | "edit.deleteRelink") && !wires.is_empty() {
        if crate::graph::wire_actions::delete_selection(app, command, editor.selection_parameters(command), &wires) {
            editor.selection.clear();
            editor.selected_wires = Default::default();
        }
        return;
    }
    if command.starts_with("graph.wire.") {
        let target = Some(materialcraft_engine::SelectionTarget::Pattern(editor.node));
        crate::graph::wire_actions::edit(app, &wires, &mut editor.selected_wires, target, command);
        return;
    }

    let parameters = editor.selection_parameters(command);
    crate::graph::selection_commands::invoke(app, &mut editor.selection, command, parameters);
    if matches!(command, "edit.selectAll" | "edit.selectNone" | "edit.paste" | "edit.pasteWithoutLinks" | "edit.duplicate" | "edit.duplicateWithoutLinks") {
        editor.selected_wires = craft_behavior::Selection::default();
    }
}

/// Runs the FX-Map editor's menu action `ui.pattern.add` with its `params`: `{kind, at}` adds a node of the kind
/// whose native id is `kind` at the graph point `at` and selects it; `{entry, at}` adds that library item (a comment,
/// frame or pin) there and leaves no node selected. A wire row also passes its graph, owner and connection port.
/// `ui.pattern.setRoot` with `{id}` makes that node the root. Returns
/// whether it ran.
pub(crate) fn invoke_ui(app: &mut MaterialCraftApp, command: &str, params: &serde_json::Value) -> bool {
    if !matches!(command, "ui.pattern.add" | "ui.pattern.setRoot") || !active(app) {
        return false;
    }

    let connect = match params.get("connect") {
        Some(port) => {
            let Some(editor) = &app.pattern_editor else { return false };
            if params["graph"].as_u64() != Some(editor.graph as u64) || params["pattern"].as_u64() != Some(editor.node.0) {
                return false;
            }

            let Ok(port) = serde_json::from_value(port.clone()) else { return false };
            Some(port)
        }
        None => None,
    };

    let Some(mut editor) = app.pattern_editor.take() else { return false };
    if command == "ui.pattern.setRoot" {
        let id = params.get("id").and_then(serde_json::Value::as_u64).and_then(|id| u32::try_from(id).ok());
        if let Some(id) = id {
            editor.edit(app, materialcraft_engine::PatternEdit::Root { id }, false);
        }

        app.pattern_editor = Some(editor);
        return id.is_some();
    }

    let point = |at: &serde_json::Value| Some([at.get(0)?.as_f64()? as f32, at.get(1)?.as_f64()? as f32]);
    let at = params.get("at").and_then(point).unwrap_or([editor.menu_at.x, editor.menu_at.y]);
    let kind = params
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .and_then(|id| materialcraft_engine::core::PatternNodeKind::ALL.into_iter().find(|kind| kind.native_id() == id));
    let ran = if let Some(kind) = kind {
        let snap = app.ui.prefs.snap_to_grid;
        editor.edit(app, materialcraft_engine::PatternEdit::Add { kind, at, snap, connect }, false)
    } else if let Some(entry) = params.get("entry").and_then(serde_json::Value::as_str) {
        app.run("library.add", serde_json::json!({"entry": entry, "at": at}));
        editor.selection.clear();
        true
    } else {
        false
    };

    app.pattern_editor = Some(editor);
    ran
}

pub(super) fn editor_enabled(app: &MaterialCraftApp, editor: &PatternEditor, command: &str) -> Option<bool> {
    if app.session.annotation_selection.is_some() && matches!(command, "edit.delete" | "edit.deleteRelink") {
        return Some(true);
    }
    let target = materialcraft_engine::SelectionTarget::Pattern(editor.node);
    if let Some(enabled) = crate::graph::wire_actions::enabled(app, command, || editor.selected_wire_refs(app), Some(&target)) {
        return Some(enabled && editor.current(app).is_some());
    }
    materialcraft_engine::selection_commands::enabled_for(
        &app.session,
        &materialcraft_engine::SelectionTarget::Pattern(editor.node),
        &editor.selection,
        command,
    )
    .map(|enabled| enabled && editor.current(app).is_some())
}

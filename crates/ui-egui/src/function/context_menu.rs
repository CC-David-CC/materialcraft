use super::FunctionEditor;
use crate::{
    MaterialCraftApp,
    graph::{add_node_menu, edit_menu, wire_actions},
    i18n::tr,
};
use craft_ui::contract::ShowContainer as _;
use egui::Ui;
use materialcraft_engine::SelectionTarget;
use serde_json::json;

/// The canvas menu, held open from the right click that opened it (`FunctionEditor::open_menu`) until a row runs or
/// it is dismissed: the node's rows, or the empty canvas's.
pub(super) fn show(app: &mut MaterialCraftApp, editor: &mut FunctionEditor, ui: &mut Ui, graph: &craft_ui::graph::NodeGraphResponse<()>) {
    let Some(anchor) = editor.menu_anchor else { return };

    let mut rows = match editor.menu_node {
        Some(id) => node_actions(app, editor, id),
        None => background_actions(app, editor),
    };

    if let Some(keymap) = craft_ui::runtime::commands::keymap(ui.ctx()) {
        // Shortcuts use the current editor while menu items can specify a paste point
        for row in &mut rows {
            if let craft_menu::Node::Item(item) = row {
                // Focused Select All also dispatches edit.selectAll
                let focused = match item.command.id.as_str() {
                    "edit.selectAll" => "edit.select_all",
                    id => id,
                };
                item.shortcut = keymap.shown_chord(&item.command).or_else(|| keymap.shown_chord(&craft_keymap::CommandRef::new(focused)));
            }
        }
    }

    let opener = &graph.collection.response;
    let point = ui.ctx().layer_transform_from_global(opener.layer_id).unwrap_or_default() * anchor;
    let menu = craft_ui::menu::Menu::context(tr("Function graph"), opener).anchor(craft_ui::contract::overlay::Anchor::Point(point));
    let mut open = true;
    let _ = menu.open(craft_ui::contract::Bind::bound(&mut open)).show(ui, |ui, _| add_node_menu::show(ui, &rows));
    if !open {
        editor.menu_anchor = None;
    }
}

/// The Add Comment and Add Frame rows at the menu's point.
fn annotations(editor: &FunctionEditor) -> [craft_menu::Node; 2] {
    let at = editor.menu_at;
    [
        edit_menu::row("ui.function.annotate", "Add Comment", json!({"command":"graph.comment.add", "params":{"at":[at.x, at.y]}})),
        edit_menu::row("ui.function.annotate", "Add Frame", json!({"command":"graph.frame.add", "params":{"rect":[at.x, at.y, 400, 260]}})),
    ]
}

fn node_actions(app: &MaterialCraftApp, editor: &FunctionEditor, node: u32) -> Vec<craft_menu::Node> {
    let mut rows = Vec::from(annotations(editor));
    rows.push(edit_menu::row("ui.function.copyInfo", "Copy info to clipboard", json!({"id":node})));
    if editor.current(app).and_then(|g| g.node(node)).is_some_and(|n| n.instance.is_some()) {
        rows.push(edit_menu::row("ui.function.openReference", "Open reference", json!({"id":node})));
    }
    if let (Some(graph), Some(target)) = (editor.current(app), editor.command_target())
        && graph.node(node).is_some_and(|n| materialcraft_engine::nodes::function::can_be_output(&n.op))
    {
        let enabled = editor.selection.len() == 1
            && graph.output != Some(node)
            && app.session.graph().ok().is_some_and(|doc| materialcraft_engine::function_output::validate(doc, &target, graph, node).is_ok());
        let row = edit_menu::row("ui.function.setOutput", "Set as output node", json!({"id":node}));
        rows.push(if enabled { row } else { row.enabled(false) });
    }
    let command = "graph.createFromSelection";
    let label = format!("{} ({})", tr("Create graph from selection"), editor.selection.len());
    let extract = craft_menu::Item::new(craft_keymap::CommandRef::new(command), label);
    rows.push(craft_menu::Node::Item(extract).enabled(super::actions::editor_enabled(app, editor, command).unwrap_or(false)));
    rows.extend(edit_menu::selected_rows());
    if let Some(target) = editor.command_target()
        && let Some(row) = wire_actions::swap_row(app, &editor.selected_wire_refs(app), Some(&SelectionTarget::Function(target)))
    {
        rows.push(row);
    }
    rows
}

fn background_actions(app: &MaterialCraftApp, editor: &FunctionEditor) -> Vec<craft_menu::Node> {
    let Some(target) = editor.command_target() else { return Vec::new() };
    let at = editor.menu_at;
    let entries = target.available_operations(&app.session).filter(|op| op.id != "passthrough").map(|op| (op.id, op.label, ""));
    let nodes = add_node_menu::rows("ui.function.add", entries, |id| json!({"operation":id, "at":[at.x, at.y], "snap":app.ui.prefs.snap_to_grid}));
    // The operations sit in an Add node submenu, as in the other graphs: listed inline they pushed every other row far
    // below the window.
    let mut rows = vec![craft_menu::Node::submenu(tr("Add Node"), nodes)];
    rows.extend(annotations(editor));
    rows.push(edit_menu::row("ui.function.annotate", "Add Navigation pin", json!({"command":"graph.pin.add", "params":{"at":[at.x, at.y]}})));
    rows.push(edit_menu::row("ui.function.add", "Add Dot Node", json!({"operation":"passthrough", "at":[at.x, at.y], "snap":app.ui.prefs.snap_to_grid})));
    rows.push(edit_menu::row("file.save", "Save package", json!({})));
    rows.extend(edit_menu::selection_rows(editor.selection_parameters("edit.selectAll")));
    if let Some(row) = wire_actions::swap_row(app, &editor.selected_wire_refs(app), Some(&SelectionTarget::Function(target))) {
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable as _};

    #[test]
    fn a_function_menu_laid_out_after_the_camera_moves_keeps_the_requested_point() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.ui.windows.home = false;
        app.ui.prefs.snap_to_grid = false;
        app.run("file.new", json!({"kind":"function"})).unwrap();
        let mut harness = Harness::builder().with_size(egui::vec2(1600.0, 960.0)).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
            app
        });
        harness.run_steps(4);

        // Replay a request after the pointer event has expired, with the camera now at its target zoom
        let editor = harness.state_mut().function_editor.as_mut().unwrap();
        let shown = editor.view;
        let at = shown.rect.left_top().lerp(shown.rect.center(), 0.3);
        editor.open_menu(&shown, at, None);
        editor.view.zoom *= 0.5;
        harness.run_steps(3);

        let add = harness.get_by_role_and_label(Role::MenuItem, "Add Node").rect();

        assert!(add.left_top().distance(at) < add.height(), "Add Node at {add:?} should stay by {at:?}");
        harness.get_by_role_and_label(Role::MenuItem, "Add Dot Node").click();
        harness.run_steps(3);
        let graph = harness.state().session.graph().unwrap().function.as_ref().unwrap();
        let dot = graph.nodes.iter().find(|node| node.op == "passthrough").unwrap();
        let original = shown.to_screen(craft_behavior::kurbo::Point::new(f64::from(dot.pos[0]), f64::from(dot.pos[1])));

        assert!(original.distance(at) < 1.0, "add the Dot at the graph point originally requested");
    }
}

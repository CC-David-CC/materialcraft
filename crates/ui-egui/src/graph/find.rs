//! Navigate between matches when the Function or FX-Map finder is submitted.

use crate::{MaterialCraftApp, i18n::tr};
use serde_json::json;

pub(super) fn submit(app: &mut MaterialCraftApp, ctx: &egui::Context) {
    super::graph_filter::update(app);
    if !app.graph.filter.active() {
        return;
    }

    if select_next(app) {
        super::actions::invoke(app, ctx, "ui.graph.frame", &json!({}));
    } else {
        app.toast(tr("No matching nodes"), false);
    }

    app.graph.focus_search = true;
}

/// Start after the selection and wrap, stopping at the first match.
fn next<T, Id: Copy + Eq>(nodes: &[T], current: Option<&Id>, id: impl Fn(&T) -> Id, matches: impl Fn(&T) -> bool) -> Option<Id> {
    let start = current.and_then(|key| nodes.iter().position(|node| id(node) == *key)).map_or(0, |index| index + 1);
    nodes[start..].iter().chain(&nodes[..start]).find(|node| matches(node)).map(id)
}

fn select_next(app: &mut MaterialCraftApp) -> bool {
    let Some(matches) = app.graph.filter.matches() else { return false };
    let found = |id: u32| matches.contains(&materialcraft_engine::core::NodeId(u64::from(id)));
    if let Some(editor) = &app.function_editor {
        let Some(graph) = editor.current(app) else { return false };
        let Some(id) = next(&graph.nodes, editor.selection.last(), |n| n.id, |n| found(n.id)) else {
            return false;
        };

        // The standalone canvas restores its selection from the session on each frame
        if editor.target == crate::function::FunctionTarget::Graph && app.run("graph.select", json!({"ids": [id]})).is_none() {
            return false;
        }

        if let Some(editor) = &mut app.function_editor {
            editor.selection = vec![id];
            editor.inspected_node = Some(id);
            editor.selected_wires = Default::default();
        }
    } else if let Some(editor) = &app.pattern_editor {
        let Some(graph) = editor.current(app) else { return false };
        let Some(id) = next(&graph.nodes, editor.selection.last(), |n| n.id, |n| found(n.id)) else {
            return false;
        };

        if let Some(editor) = &mut app.pattern_editor {
            editor.selection = vec![id];
            editor.inspected_node = Some(id);
            editor.selected_wires = Default::default();
        }
    } else {
        return false;
    }

    app.run("graph.annotation.select", json!({}));
    app.replace_inspection(true);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::function::{
        FunctionEditor,
        library::{self, FunctionLibraryDrag},
    };

    #[test]
    fn find_updates_the_standalone_function_selection() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::state::UiState::default());
        app.run("file.new", json!({"kind": "function"})).unwrap();
        app.function_editor = Some(FunctionEditor::standalone(app.session.graph));
        library::add(&mut app, &FunctionLibraryDrag::Operation("add".into()));
        let id = app.function_editor.as_ref().unwrap().selection[0];
        library::add(&mut app, &FunctionLibraryDrag::Operation("const_float1".into()));
        app.graph.filter.text = "add".into();
        super::super::graph_filter::update(&mut app);
        assert!(select_next(&mut app));
        assert_eq!(app.session.selection, [materialcraft_engine::core::NodeId(u64::from(id))]);
    }
}

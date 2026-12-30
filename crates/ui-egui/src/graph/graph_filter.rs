//! The active canvas's search: while row 1's search field holds text, or its Node type filter a type, the nodes that
//! match keep their look and the others fade. The view and the selection stay as they are.

use super::graph_filter_query::GraphFilterQuery;
use crate::MaterialCraftApp;
use materialcraft_engine::{GraphTarget, NodeSearch, SelectionTarget, core::NodeId};
use std::collections::HashSet;

/// The search field's text and Node type filter, and the nodes they match.
#[derive(Debug, Default)]
pub(crate) struct GraphFilter {
    pub text: String,
    /// The definition the Node type filter keeps.
    pub kind: Option<String>,
    /// Reuse matching ids until the query, graph or revision changes.
    found: Option<(GraphFilterQuery, HashSet<NodeId>)>,
}

impl GraphFilter {
    /// Whether the field or the filter asks for anything.
    pub(super) fn active(&self) -> bool {
        self.kind.is_some() || !self.text.trim().is_empty()
    }

    /// The nodes the last `update` matched, or nothing while no search is on.
    pub(crate) fn matches(&self) -> Option<&HashSet<NodeId>> {
        self.found.as_ref().map(|(_, ids)| ids)
    }
}

pub(super) fn target(app: &MaterialCraftApp) -> Option<SelectionTarget> {
    if let Some(editor) = &app.function_editor {
        return editor.command_target().map(SelectionTarget::Function);
    }

    app.pattern_editor.as_ref().map(|editor| SelectionTarget::Pattern(editor.node))
}

/// Brings the matches up to date with the field, the filter and the open graph.
pub(super) fn update(app: &mut MaterialCraftApp) {
    if !app.graph.filter.active() {
        app.graph.filter.found = None;
        return;
    }

    let open = GraphTarget::active(&app.session);
    let editor = target(app);
    if app.graph.filter.found.as_ref().is_some_and(|(held, _)| held.graph != open || held.editor != editor) {
        // A previous graph’s type may be absent from this menu
        app.graph.filter.kind = None;
        if !app.graph.filter.active() {
            app.graph.filter.found = None;
            return;
        }
    }

    let query = GraphFilterQuery {
        search: NodeSearch::finder(&app.graph.filter.text, app.ui.prefs.search_recursive, app.ui.prefs.search_fuzzy),
        kind: app.graph.filter.kind.clone(),
        graph: open,
        editor,
        revision: app.session.revision(),
    };

    if app.graph.filter.found.as_ref().is_some_and(|(held, _)| *held == query) {
        return;
    }

    let kind_matches = |kind: &str| query.kind.as_deref().is_none_or(|wanted| kind == wanted);
    let ids = if let Some(editor) = &app.function_editor {
        editor
            .current(app)
            .into_iter()
            .flat_map(|graph| &graph.nodes)
            .filter(|node| kind_matches(&node.op) && (query.search.matches_function_node(node) || query.search.matches_text(function_type_label(node))))
            .map(|node| NodeId(u64::from(node.id)))
            .collect()
    } else if let Some(editor) = &app.pattern_editor {
        editor
            .current(app)
            .into_iter()
            .flat_map(|graph| &graph.nodes)
            .filter(|node| {
                kind_matches(node.kind.native_id())
                    && (query.search.matches_pattern_node(node) || query.search.matches_text(crate::i18n::tr(node.kind.label())))
            })
            .map(|node| NodeId(u64::from(node.id)))
            .collect()
    } else if let Ok(graph) = app.session.graph() {
        let found = query.search.matches(&app.session.pkg, graph);
        graph
            .nodes
            .iter()
            .filter(|node| NodeSearch::matches_material_type(node, query.kind.as_deref()))
            // Output identifiers are visible on cards but absent from engine search
            .filter(|node| found.contains(&node.id) || query.search.matches_text(&super::node_label(node)))
            .map(|node| node.id)
            .collect()
    } else {
        HashSet::new()
    };

    app.graph.filter.found = Some((query, ids));
}

/// Instances share a type even when their cards show different graph names.
pub(super) fn function_type_label(node: &materialcraft_engine::core::FunctionNode) -> &str {
    if node.instance.is_some() {
        return crate::i18n::tr("Function instance");
    }

    materialcraft_engine::nodes::function::definition(&node.op).map_or(node.op.as_str(), |def| crate::i18n::tr(def.label))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_search_rechecks_same_ids_when_switching_between_processor_owners() {
        use crate::function::{FunctionEditor, FunctionTarget, library};
        use serde_json::json;

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let mut editor_for = |definition: &str, operation: &str| {
            let owner = NodeId(app.run("graph.node.add", json!({"def": definition})).unwrap()["id"].as_u64().unwrap());
            app.function_editor = Some(FunctionEditor::new(app.session.graph, owner, FunctionTarget::Parameter("function".into())));
            library::add(&mut app, &library::FunctionLibraryDrag::Operation(operation.into()));
            app.function_editor.take().unwrap()
        };

        let pixel = editor_for("pixel_processor", "add");
        let value = editor_for("value_processor", "abs");
        app.function_editor = Some(pixel);
        app.graph.filter.text = "add".into();
        app.graph.filter.kind = Some("add".into());
        update(&mut app);
        assert!(!app.graph.filter.matches().unwrap().is_empty());

        app.function_editor = Some(value);
        update(&mut app);
        assert!(app.graph.filter.matches().unwrap().is_empty());
        assert!(app.graph.filter.kind.is_none());
    }

    #[test]
    fn search_rechecks_reused_node_ids_after_a_package_replacement() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let id = app.session.graph_mut().unwrap().add_node("blur", [0.0; 2]);
        app.graph.filter.text = "blur".into();
        update(&mut app);
        assert!(app.graph.filter.matches().unwrap().contains(&id));

        let mut replacement = materialcraft_engine::new_session();
        assert_eq!(replacement.graph_mut().unwrap().add_node("uniform", [0.0; 2]), id);
        materialcraft_engine::file_cmds::replace_package(&mut app.session, replacement.pkg, None);
        update(&mut app);

        assert!(app.graph.filter.matches().unwrap().is_empty());
    }
}

use crate::{
    MaterialCraftApp,
    docking::Panel,
    function::{FunctionEditor, FunctionTarget},
};
use serde_json::json;

use super::graph_parent::GraphParent;

pub(crate) fn can_return(app: &MaterialCraftApp) -> bool {
    app.function_editor.as_ref().is_some_and(|editor| editor.target != FunctionTarget::Graph) || crate::pattern::active(app) || !app.graph_parents.is_empty()
}

pub(crate) fn parent(app: &mut MaterialCraftApp) {
    if app.function_editor.as_ref().is_some_and(|editor| editor.target != FunctionTarget::Graph) {
        app.function_editor = None;
    } else if crate::pattern::active(app) {
        app.pattern_editor = None;
    } else if let Some(parent) = app.graph_parents.pop() {
        // An internal return crosses the same graph.open boundary as opening a different root
        let header_path = std::mem::take(&mut app.graph.header_path);
        let opened = open_document_graph(app, parent.document, parent.graph);
        app.graph.header_path = header_path;
        if !opened {
            return;
        }

        app.session.selection = parent
            .selection
            .into_iter()
            .filter(|id| {
                app.session.graph().is_ok_and(|graph| {
                    if let Some(function) = &graph.function {
                        u32::try_from(id.0).ok().is_some_and(|id| function.node(id).is_some())
                    } else {
                        graph.node(*id).is_ok()
                    }
                })
            })
            .collect();
        app.function_editor = parent.function;
        app.pattern_editor = parent.pattern;
        app.ui.graph_camera = parent.camera;
        app.graph.framed_graph = Some(parent.graph);
        app.ui.frame_all = false;
    }

    app.ui.dock.focus(Panel::Graph);
}

pub(crate) fn open_function(app: &mut MaterialCraftApp, node: materialcraft_engine::core::NodeId, target: FunctionTarget) {
    if !matches!(target, FunctionTarget::Pattern { .. }) {
        app.pattern_editor = None;
    }
    app.function_editor = Some(FunctionEditor::new(app.session.graph, node, target));
    app.ui.dock.focus(Panel::Graph);
}

/// An inspector may be showing another graph or package. Bind the canvas to that host before any edits.
pub(crate) fn open_graph_base(app: &mut MaterialCraftApp, host: materialcraft_engine::GraphTarget, parameter: materialcraft_engine::core::BaseParameter) {
    let target = materialcraft_engine::FunctionGraphTarget::GraphBase { parameter };
    if let Err(error) = host.get(&app.session).and_then(|graph| target.in_graph(graph)) {
        app.toast(error.to_string(), true);
        return;
    }

    crate::edit_commit::flush_pending_text(app);
    if host != materialcraft_engine::GraphTarget::active(&app.session) && app.run("graph.open", json!({"document":host.document,"graph":host.graph})).is_none()
    {
        return;
    }
    if host != materialcraft_engine::GraphTarget::active(&app.session) || target.current(&app.session).is_err() {
        app.toast(crate::i18n::tr("The owning graph is no longer available").to_owned(), true);
        return;
    }

    crate::view3d::uninspect(app);
    app.begin_inspection();
    app.pattern_editor = None;
    app.function_editor = Some(FunctionEditor::graph_base(host.graph, parameter));
    super::view_tabs::reveal(app);
}

pub(crate) fn open_instance(app: &mut MaterialCraftApp, node: materialcraft_engine::core::NodeId, graph: usize) {
    let parent = GraphParent::capture(app, node);
    if open_graph(app, graph) {
        app.graph_parents.push(parent);
        app.ui.dock.focus(Panel::Graph);
    }
}

pub(crate) fn open_external_instance(app: &mut MaterialCraftApp, node: materialcraft_engine::core::NodeId, result: &serde_json::Value, graph: usize) {
    let parent = GraphParent::capture(app, node);
    let parents = std::mem::take(&mut app.graph_parents);
    let opened = if let Some(document) = result.get("document").and_then(serde_json::Value::as_u64) {
        open_document_graph(app, document, graph)
    } else if let Some(path) = result.get("path").and_then(serde_json::Value::as_str) {
        super::view_tabs::navigate(app, "file.open", json!({"path": path})).is_some() && open_graph(app, graph)
    } else {
        false
    };

    app.graph_parents = parents;
    if opened {
        app.graph_parents.push(parent);
    } else {
        app.function_editor = parent.function;
        app.pattern_editor = parent.pattern;
    }
}

fn open_document_graph(app: &mut MaterialCraftApp, document: u64, graph: usize) -> bool {
    let parents = std::mem::take(&mut app.graph_parents);
    let opened = (document == app.session.document_id || super::view_tabs::navigate(app, "package.activate", json!({"document": document})).is_some())
        && open_graph(app, graph);
    app.graph_parents = parents;
    opened
}

fn open_graph(app: &mut MaterialCraftApp, index: usize) -> bool {
    let parents = std::mem::take(&mut app.graph_parents);
    let material = app.session.material_preview.clone();
    let opened = super::view_tabs::navigate(app, "graph.open", json!({"graph": index})).is_some();
    app.graph_parents = parents;
    app.session.material_preview = material;
    opened
}

/// Returns `steps` levels up.
pub(crate) fn back(app: &mut MaterialCraftApp, steps: usize) {
    for _ in 0..steps {
        if !can_return(app) {
            break;
        }
        parent(app);
    }
}

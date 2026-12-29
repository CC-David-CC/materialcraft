use super::{graph_header_segment::GraphHeaderSegment, graph_parent::GraphParent};
use crate::{MaterialCraftApp, docking::Panel, function::FunctionEditor, pattern::PatternEditor, state::GraphCamera};
use craft_behavior::Selection;
use materialcraft_engine::{AnnotationSelection, AnnotationTarget, GraphTab, GraphTarget, Session, core::NodeId};
use std::collections::HashMap;

#[derive(Clone)]
pub(crate) struct SavedGraphView {
    pub(super) graph: GraphTarget,
    pub(super) graphs: Vec<GraphTab>,
    pub(super) parents: Vec<GraphParent>,
    pub(super) function: Option<FunctionEditor>,
    pub(super) pattern: Option<PatternEditor>,
    path: Vec<GraphHeaderSegment>,
    visited: Vec<Vec<GraphHeaderSegment>>,
    camera: GraphCamera,
    camera_rect: egui::Rect,
    frame_all: bool,
    pending_views: Vec<craft_ui::canvas::ViewRequest>,
    selection: Vec<NodeId>,
    inspected: Option<NodeId>,
    wires: Selection<u64>,
    annotation: Option<AnnotationSelection>,
    annotation_target: AnnotationTarget,
    filter: (String, Option<String>),
}

pub(super) fn root(graph: GraphTarget, parents: &[GraphParent]) -> GraphTarget {
    parents.first().map_or(graph, |p| GraphTarget { document: p.document, graph: p.graph })
}

impl SavedGraphView {
    pub(super) fn capture(app: &MaterialCraftApp) -> Self {
        let graph = GraphTarget::active(&app.session);
        let mut targets = vec![graph];
        targets.extend(app.graph_parents.iter().map(|p| GraphTarget { document: p.document, graph: p.graph }));
        targets.extend(app.graph.header_path.iter().chain(app.graph.visited_paths.iter().flatten()).map(|s| s.graph));
        targets.sort_by_key(|t| (t.document, t.graph));
        targets.dedup();
        let graphs = targets.into_iter().filter_map(|t| GraphTab::new(t, t.package(&app.session).ok()?)).collect();
        Self {
            graph,
            graphs,
            parents: app.graph_parents.clone(),
            function: app.function_editor.clone(),
            pattern: app.pattern_editor.clone(),
            path: app.graph.header_path.clone(),
            visited: app.graph.visited_paths.clone(),
            camera: super::view_export::saved_camera(app),
            camera_rect: app.graph.camera_rect,
            frame_all: app.ui.frame_all,
            pending_views: app.graph.pending_views.clone(),
            selection: app.session.selection.clone(),
            inspected: app.graph.inspected_node,
            wires: app.graph.selected_wires.clone(),
            annotation: app.session.annotation_selection,
            annotation_target: app.graph.annotation_target.clone(),
            filter: (app.graph.filter.text.clone(), app.graph.filter.kind.clone()),
        }
    }

    pub(super) fn refresh(&mut self, session: &Session, reload: Option<u64>) -> bool {
        let mut remap = HashMap::new();
        self.graphs.retain_mut(|graph| {
            let old = graph.target;
            if reload == Some(old.document) {
                graph.package_replaced();
            }

            let Some(updated) = old.package(session).ok().and_then(|p| graph.clone().follow(p)) else { return false };
            remap.insert(old, updated.target);
            *graph = updated;
            true
        });

        let Some(&graph) = remap.get(&self.graph) else { return false };
        self.graph = graph;

        // Graph paths survive a reload, but node, wire and annotation IDs are package-local
        if reload == Some(graph.document) {
            self.selection.clear();
            self.inspected = None;
            self.wires = Default::default();
            self.annotation = None;
            self.annotation_target = Default::default();
            self.function = None;
            self.pattern = None;
            self.pending_views.clear();
        }

        // Discard navigation through instance IDs that a new package can reuse
        if let Some(document) = reload {
            if self.path.iter().any(|segment| segment.graph.document == document) {
                self.path.clear();
            }

            self.visited.retain(|route| route.iter().all(|segment| segment.graph.document != document));
            if self.parents.iter().any(|parent| parent.document == document) {
                self.parents.clear();
                self.path.clear();
            }
        }

        let update_editors = |index, function: &mut Option<FunctionEditor>, pattern: &mut Option<PatternEditor>| {
            if let Some(editor) = function {
                editor.graph = index;
            }

            if let Some(editor) = pattern {
                editor.graph = index;
            }
        };

        update_editors(graph.graph, &mut self.function, &mut self.pattern);
        for parent in &mut self.parents {
            let Some(updated) = remap.get(&GraphTarget { document: parent.document, graph: parent.graph }) else { return false };
            parent.graph = updated.graph;
            update_editors(parent.graph, &mut parent.function, &mut parent.pattern);
        }

        let update_path = |route: &mut Vec<GraphHeaderSegment>| {
            route.truncate(route.iter().take_while(|segment| remap.contains_key(&segment.graph)).count());
            for segment in route {
                segment.graph = remap[&segment.graph];
            }
        };

        update_path(&mut self.path);
        for route in &mut self.visited {
            update_path(route);
        }

        self.visited.retain(|route| route.len() > 1);
        true
    }

    pub(super) fn restore(self, app: &mut MaterialCraftApp) {
        app.graph_parents = self.parents;
        app.function_editor = self.function;
        app.pattern_editor = self.pattern;
        app.graph.header_path = self.path;
        app.graph.visited_paths = self.visited;
        app.graph.header_revision = None;

        app.ui.graph_camera = self.camera;
        app.graph.camera_rect = self.camera_rect;
        app.graph.framed_graph = Some(self.graph.graph);
        app.ui.frame_all = self.frame_all;
        app.graph.pending_views = self.pending_views;

        let live = |id: &NodeId| has_node(&app.session, *id);

        let mut selection = self.selection;
        selection.retain(live);
        app.graph.inspected_node = self.inspected.filter(live);
        app.session.selection = selection;
        app.graph.selected_wires = self.wires;
        app.graph.annotation_target = self.annotation_target.clone();
        app.session.annotation_target = self.annotation_target;
        app.session.annotation_selection =
            self.annotation.filter(|picked| app.session.annotation_target.items(&app.session).is_ok_and(|items| picked.exists(&items)));

        app.graph.filter = Default::default();
        (app.graph.filter.text, app.graph.filter.kind) = self.filter;
        app.graph.cancel_drag();
        app.inspected_graph = None;
        app.inspected_folder = None;
        app.inspected_resource = None;
        crate::properties::clear_breadcrumb(app);
        app.reconcile_editors();
        retain_editor_nodes(app);

        if !super::view_tabs::is_floating(app, app.view_tabs.active_id()) {
            app.ui.dock.focus(Panel::Graph);
        }
    }
}

fn has_node(session: &Session, id: NodeId) -> bool {
    session.graph().is_ok_and(|graph| {
        graph.function.as_ref().map_or_else(|| graph.node(id).is_ok(), |function| u32::try_from(id.0).ok().is_some_and(|id| function.node(id).is_some()))
    })
}

/// Keep selection and inspection on live nodes when a graph changes outside its canvas.
pub(crate) fn retain_editor_nodes(app: &mut MaterialCraftApp) {
    app.graph.inspected_node = app.graph.inspected_node.filter(|id| has_node(&app.session, *id));

    if let Some(editor) = &mut app.function_editor
        && let Some(graph) = editor.command_target().and_then(|target| target.current(&app.session).ok())
    {
        editor.selection.retain(|id| graph.node(*id).is_some());
        editor.inspected_node = editor.inspected_node.filter(|id| graph.node(*id).is_some());
    }

    if let Some(editor) = &mut app.pattern_editor
        && let Some(graph) = app.session.graph().ok().and_then(|g| crate::properties::pattern_graph(g, editor.node))
    {
        editor.selection.retain(|id| graph.nodes.iter().any(|node| node.id == *id));
        editor.inspected_node = editor.inspected_node.filter(|id| graph.nodes.iter().any(|node| node.id == *id));
    }
}

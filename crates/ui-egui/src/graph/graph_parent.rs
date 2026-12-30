use materialcraft_engine::core::NodeId;

#[derive(Clone)]
pub(crate) struct GraphParent {
    /// The instance in this editor through which the child graph was opened.
    pub instance: NodeId,
    pub document: u64,
    pub graph: usize,
    pub selection: Vec<NodeId>,
    pub function: Option<crate::function::FunctionEditor>,
    pub pattern: Option<crate::pattern::PatternEditor>,
    pub camera: crate::state::GraphCamera,
}

impl GraphParent {
    pub(super) fn capture(app: &mut crate::MaterialCraftApp, instance: NodeId) -> Self {
        Self {
            instance,
            document: app.session.document_id,
            graph: app.session.graph,
            selection: app.session.selection.clone(),
            camera: app.ui.graph_camera,
            function: app.function_editor.take(),
            pattern: app.pattern_editor.take(),
        }
    }
}

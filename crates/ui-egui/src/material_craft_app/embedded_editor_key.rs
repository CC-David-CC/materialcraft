use crate::function;

/// Which embedded editor a selection in `MaterialCraftApp::seen_editor` belongs to.
#[derive(Clone, PartialEq)]
pub(super) enum EmbeddedEditorKey {
    Pattern(materialcraft_engine::core::NodeId, usize),
    Function(Option<materialcraft_engine::core::NodeId>, usize, function::FunctionTarget),
}

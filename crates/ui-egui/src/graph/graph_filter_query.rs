use materialcraft_engine::{GraphTarget, NodeSearch, SelectionTarget};

/// What the matches were worked out for: the query, the graph and its revision.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct GraphFilterQuery {
    pub(super) search: NodeSearch,
    pub(super) kind: Option<String>,
    pub(super) graph: GraphTarget,
    pub(super) editor: Option<SelectionTarget>,
    pub(super) revision: u64,
}

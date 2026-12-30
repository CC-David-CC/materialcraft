use materialcraft_engine::core::NodeId;

/// A layer: a node's first output image, under the node's name.
#[derive(Clone)]
pub(super) struct PsdLayer {
    pub(super) row_key: u64,
    pub(super) node: NodeId,
    pub(super) name: String,
}

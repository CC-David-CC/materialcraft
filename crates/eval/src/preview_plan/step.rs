use materialcraft_core::NodeId;

#[derive(Debug)]
pub(super) struct Step {
    pub(super) position: usize,
    pub(super) parents: Vec<NodeId>,
}

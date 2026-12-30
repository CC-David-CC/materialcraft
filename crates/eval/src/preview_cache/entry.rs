use materialcraft_core::NodeId;

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub(super) owners: Vec<(NodeId, usize)>,
    pub(super) bytes: u64,
    pub(super) score: f64,
    pub(super) regular: bool,
    pub(super) compaction_failed: bool,
}

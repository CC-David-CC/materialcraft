use materialcraft_engine::eval::NodeOutput;
use std::sync::Arc;

pub(super) struct RenderedNode {
    pub(super) cook: u64,
    pub(super) port: usize,
    pub(super) outputs: Arc<Vec<NodeOutput>>,
}

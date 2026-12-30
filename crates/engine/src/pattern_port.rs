use serde::{Deserialize, Serialize};

/// The existing end of a wire that will connect to a new FX-Map node.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(tag = "direction", rename_all = "camelCase")]
pub enum PatternPort {
    Input { node: u32 },
    Output { node: u32, slot: usize },
}

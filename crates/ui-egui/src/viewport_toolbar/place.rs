use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(super) enum Place {
    Left,
    Right,
    Top,
    Bottom,
    /// Top-left corner in points from the panel's top-left corner.
    Floating([f32; 2]),
}

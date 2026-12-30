use super::Gesture;
use crate::gesture::Button;
use egui::{Pos2, Rect};

/// Consume both button events so releasing the modifier early cannot open the context menu.
pub(crate) struct Drag {
    pub(super) last: Pos2,
    pub(super) area: Rect,
    pub(super) gesture: Gesture,
    pub(super) button: Button,
}

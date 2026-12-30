use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Button {
    Left,
    Right,
    Middle,
    Scroll,
    Pinch,
}

impl Button {
    pub(crate) fn from_egui(button: egui::PointerButton) -> Option<Self> {
        match button {
            egui::PointerButton::Primary => Some(Self::Left),
            egui::PointerButton::Secondary => Some(Self::Right),
            egui::PointerButton::Middle => Some(Self::Middle),
            _ => None,
        }
    }
}

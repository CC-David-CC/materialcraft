use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum QuickGroup {
    Nodes,
    Parent,
    Align,
}

impl QuickGroup {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Nodes => "Move quick nodes",
            Self::Parent => "Move Parent Size toolbar",
            Self::Align => "Move Stack and alignment toolbar",
        }
    }
}

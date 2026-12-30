use super::Panel;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PanelTitleTarget {
    Graph(usize),
    Properties,
    Panel(Panel),
}

impl PanelTitleTarget {
    pub(super) fn panel(self) -> Panel {
        match self {
            Self::Graph(_) => Panel::Graph,
            Self::Properties => Panel::Properties,
            Self::Panel(panel) => panel,
        }
    }
}

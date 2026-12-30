#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum ShortcutTab {
    #[default]
    Application,
    Nodes,
    Mouse,
    Reference,
}

impl ShortcutTab {
    pub(super) const ALL: [Self; 4] = [Self::Application, Self::Nodes, Self::Mouse, Self::Reference];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Application => "Application shortcuts",
            Self::Nodes => "Node creation shortcuts",
            Self::Mouse => "Mouse",
            Self::Reference => "Reference",
        }
    }
}

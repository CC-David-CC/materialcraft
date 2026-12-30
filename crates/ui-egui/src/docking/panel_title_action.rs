#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelTitleAction {
    Pin,
    Undock,
    Maximize,
    Close,
}

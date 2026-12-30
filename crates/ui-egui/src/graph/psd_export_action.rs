/// What the panel's controls asked for this pass.
pub(super) enum PsdExportAction {
    AddGroup,
    AddSelection,
    RemoveSelection,
    RemoveAll,
    Browse,
    Export,
}

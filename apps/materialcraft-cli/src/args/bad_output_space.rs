#[derive(Debug, PartialEq, thiserror::Error)]
#[error("expected an output identifier followed by =srgb, =linear or =raw")]
pub(super) struct BadOutputSpace;

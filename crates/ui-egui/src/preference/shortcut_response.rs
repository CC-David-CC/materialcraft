use super::shortcut_edit::ShortcutEdit;

#[derive(Default)]
pub(super) struct ShortcutResponse {
    pub start: Option<usize>,
    pub edit: Option<(usize, ShortcutEdit)>,
}

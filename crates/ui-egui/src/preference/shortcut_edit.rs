use crate::gesture::Pointer;
use craft_keymap::Chord;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ShortcutEdit {
    Key(Chord),
    Pointer(Pointer),
    Clear,
    Reset,
    TooMany,
}

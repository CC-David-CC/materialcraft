use super::Handle;

pub(super) enum Action {
    Move,
    Resize(Handle),
    Sweep,
}

use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MemoryCheck {
    /// Nothing is waiting for a reading for this view.
    Idle,
    /// Still waiting; look again after this long.
    Wait(Duration),
    /// The reading arrived: draw the same view on the device again.
    Retry,
}

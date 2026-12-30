#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RenderError {
    Timeout,
    Unsupported,
    /// A large map set needs a VRAM reading that has not arrived yet; the same view may fit once it has.
    MemoryPending,
}

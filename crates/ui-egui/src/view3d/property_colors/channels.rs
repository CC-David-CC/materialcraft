#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Channels {
    /// A physically RGB light keeps its swatch opacity as a separate view setting.
    Swatch,
    Rgba,
    Rgb,
    Gray,
}

/// One texel of a device image as the Information panel asks for it
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TexelRead {
    /// The stored red, green, blue and alpha; a gray image repeats its value with opaque alpha
    Ready([f32; 4]),
    /// The device is reading it; the window wakes when it arrives
    Pending,
    /// The device could not read it, so the panel needs the host pixels
    Unavailable,
}

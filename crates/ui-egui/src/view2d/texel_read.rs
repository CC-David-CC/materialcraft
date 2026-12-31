/// One texel of a device image as the Information panel asks for it
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TexelRead {
    /// The displayed pixel and its stored RGBA, kept together as the pointer moves
    Ready([u32; 2], [f32; 4]),
    /// The device is reading it; the window wakes when it arrives
    Pending,
    /// The device could not read it, so the panel needs the host pixels
    Unavailable,
}

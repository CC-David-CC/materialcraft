/// The picture an [`ImageDisplay`](super::ImageDisplay) holds after a draw.
pub struct DisplayedPicture<'a> {
    pub view: &'a wgpu::TextureView,
    /// Texels of the picture
    pub size: [u32; 2],
    /// Source pixels per texel along each axis, after the device's texture limit
    pub factor: u32,
    /// The texture behind `view` is new, so a window that samples it must bind it again
    pub reallocated: bool,
}

/// The path tracer's running sum per pixel and the frame size and sample count it represents.
pub(super) struct PathAccumulation {
    pub(super) buffer: wgpu::Buffer,
    pub(super) size: [u32; 2],
    pub(super) samples: u32,
}

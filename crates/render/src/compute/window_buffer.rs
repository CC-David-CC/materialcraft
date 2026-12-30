/// Geometry is independent of pixel values, format and the length of the other axis.
pub(super) struct WindowBuffer {
    pub length: u32,
    pub reach: f32,
    pub tile: bool,
    pub uv_slope: Option<f32>,
    pub buffer: wgpu::Buffer,
}

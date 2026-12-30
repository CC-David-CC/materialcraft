use craft_texture::Image;

pub(super) enum BlurSource<'a> {
    Host(&'a Image),
    Device(&'a wgpu::Buffer),
    Resident {
        buffer: &'a wgpu::Buffer,
        // Only a fresh upload or unpacked plane can become an axis destination
        private: bool,
        uv_slope: Option<f32>,
    },
}

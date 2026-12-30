use super::{buffer, map_readback};
use craft_gpu_device::DeviceHealth;
use craft_texture::Image;
use materialcraft_nodes::atomic::MaterialPlane;
use wgpu::BufferUsages as Usage;

/// Packed RGBA8 is only suitable for display. Keep it separate from shader inputs.
pub(super) struct ThumbnailPlane {
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    pub(super) health: DeviceHealth,
    pub(super) pixels: wgpu::Buffer,
    pub(super) side: u32,
}

impl MaterialPlane for ThumbnailPlane {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn bytes(&self) -> u64 {
        self.pixels.size()
    }

    fn download(&self) -> Option<Image> {
        None
    }

    fn thumbnail(&self, side: u32) -> Option<Vec<u8>> {
        if side != self.side || self.health.fault().is_some() {
            return None;
        }

        let mut encoder = self.device.create_command_encoder(&Default::default());
        let readback = buffer(&self.device, "Thumbnail readback", self.bytes(), Usage::COPY_DST | Usage::MAP_READ);
        encoder.copy_buffer_to_buffer(&self.pixels, 0, &readback, 0, self.bytes());
        map_readback(&self.device, &self.queue, &self.health, encoder, &readback, || false, |bytes| Some(bytes.to_vec()))
    }
}

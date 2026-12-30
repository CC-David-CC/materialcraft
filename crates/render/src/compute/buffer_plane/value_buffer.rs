use super::BufferPlane;
use craft_texture::Image;
use materialcraft_nodes::atomic::MaterialPlane;

pub(super) struct ValueBuffer(pub(super) BufferPlane);

impl MaterialPlane for ValueBuffer {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn bytes(&self) -> u64 {
        self.0.bytes()
    }

    fn download(&self) -> Option<Image> {
        None
    }

    fn read_value(&self) -> Option<[f32; 4]> {
        self.0.read(self.0.device.create_command_encoder(&Default::default()), &self.0.buffer, |mapped| {
            bytemuck::try_from_bytes::<[f32; 4]>(mapped).ok().copied()
        })
    }
}

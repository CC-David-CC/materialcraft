use std::sync::{Arc, OnceLock};

use craft_texture::{Image, Kind, Limits};

#[cfg(test)]
use super::READ_BACK;
use super::ReliefRecipe;
use crate::Scene;
use crate::compute::material_device::read_submitted;

/// A relief raised on the device: the buffers the viewport draws it from, and the reduced
/// height it was raised by, from which the host copy is raised on request
pub(crate) struct DeviceRelief {
    pub(in crate::gpu_viewport) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    pub(super) health: crate::DeviceHealth,
    pub(in crate::gpu_viewport) nodes: wgpu::Buffer,
    pub(in crate::gpu_viewport) vertices: wgpu::Buffer,
    pub(in crate::gpu_viewport) triangles: wgpu::Buffer,
    pub(in crate::gpu_viewport) node_count: u32,
    pub(super) height: wgpu::Buffer,
    pub(super) height_size: [u32; 2],
    pub(super) recipe: ReliefRecipe,
    pub(super) host: OnceLock<Option<Arc<Scene>>>,
}

impl DeviceRelief {
    /// The relief raised on the host from the same reduced height, as the host path raises it;
    /// built on the first call
    pub(crate) fn host(&self) -> Option<Arc<Scene>> {
        self.host
            .get_or_init(|| {
                let height = self.read_height()?;
                let ReliefRecipe { base, uses_normal_map, relief, repeats, max_triangles } = &self.recipe;
                base.with_snapshot_height(&height, *uses_normal_map, *relief, *repeats, *max_triangles).map(Arc::new)
            })
            .clone()
    }

    /// [`DeviceRelief::host`] without waiting: `None` until the first call has finished, then what it gave
    pub(crate) fn built_host(&self) -> Option<Option<Arc<Scene>>> {
        self.host.get().cloned()
    }

    fn read_height(&self) -> Option<Image> {
        let bytes = self.height.size();
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Relief height readback"),
            size: bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.height, 0, &readback, 0, bytes);
        let submission = self.queue.submit([encoder.finish()]);

        #[cfg(test)]
        READ_BACK.with(|read| read.set(read.get() + bytes));
        let [width, height] = self.height_size;
        read_submitted(
            &self.device,
            &self.health,
            submission,
            &readback,
            || false,
            |texels| Image::from_data(width, height, Kind::Gray, bytemuck::try_cast_slice::<_, f32>(texels).ok()?.to_vec(), &Limits::default()).ok(),
        )
    }
}

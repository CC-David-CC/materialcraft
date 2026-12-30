use std::sync::{Arc, OnceLock};

use crate::DeviceHealth;

/// A resident plane reduced on its own device to the f32 gray texels a relief samples, kept there
pub(crate) struct DeviceGray {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub health: DeviceHealth,
    /// Holds the reduction; not yet submitted
    pub encoder: wgpu::CommandEncoder,
    pub texels: wgpu::Buffer,
    pub size: [u32; 2],
    /// The device's relief pipelines, compiled once per device
    pub pipelines: Arc<OnceLock<crate::gpu_viewport::relief::ReliefPipelines>>,
}

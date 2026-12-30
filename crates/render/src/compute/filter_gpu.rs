use craft_gpu_device::DeviceHealth;

#[derive(Clone)]
pub(super) struct FilterGpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub health: DeviceHealth,
    pub info: wgpu::AdapterInfo,
}

use super::filter_gpu::FilterGpu;
use craft_texture::{Image, Kind, Limits};

pub(super) struct BlurSubmission {
    pub plane_bytes: u64,
    pub submitted: std::time::Instant,
    pub dispatches: u32,
    pub input_upload_bytes: u64,
    pub reused_input_bytes: u64,
    pub device_copy_bytes: u64,
    pub window_uploads: u32,
    pub index: wgpu::SubmissionIndex,
    pub readback: Option<wgpu::Buffer>,
    pub output: wgpu::Buffer,
}

impl BlurSubmission {
    pub fn finish(self, device: &FilterGpu, width: u32, height: u32, kind: Kind, cancelled: impl Fn() -> bool) -> Option<(Image, wgpu::Buffer, Option<f64>)> {
        if device.health.fault().is_some() {
            return None;
        }

        let readback = self.readback?;
        crate::gpu_wait::map_read(&device.health, &device.device, self.index, &readback, crate::gpu_wait::COOK_WAIT, cancelled)?;
        let mapped = readback.slice(..).get_mapped_range().ok()?;
        let (plane, timestamps) = mapped.split_at(usize::try_from(self.plane_bytes).ok()?);
        let data = bytemuck::try_cast_slice::<_, f32>(plane).ok()?.to_vec();
        let device_ms = match bytemuck::try_cast_slice::<_, u64>(timestamps).ok()? {
            &[begin, end] => end.checked_sub(begin).map(|ticks| ticks as f64 * f64::from(device.queue.get_timestamp_period()) / 1_000_000.0),
            _ => None,
        };
        drop(mapped);
        readback.unmap();

        let image = Image::from_data(width, height, kind, data, &Limits::default()).ok()?.with_integer_sampling(true);
        Some((image, self.output, device_ms))
    }
}

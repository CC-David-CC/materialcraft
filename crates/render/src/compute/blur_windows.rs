use super::window_buffer::WindowBuffer;
use materialcraft_nodes::atomic::{BlurAxis, BlurSample};

/// Keep the most recent sampling table for each axis, independent of image content.
#[derive(Default)]
pub(super) struct BlurWindows {
    axes: [Option<WindowBuffer>; 2],
}

impl BlurWindows {
    pub fn get(&mut self, device: &wgpu::Device, axis: BlurAxis, length: u32, uv_slope: Option<f32>) -> Option<(wgpu::Buffer, bool)> {
        let slot = &mut self.axes[usize::from(!axis.horizontal)];
        if let Some(saved) = slot
            && saved.length == length
            && saved.reach == axis.reach
            && saved.tile == axis.tile
            && saved.uv_slope == uv_slope
        {
            return Some((saved.buffer.clone(), false));
        }

        let mut table = vec![0; length as usize + 1];
        for position in 0..length {
            table[position as usize] = table.len() as u32;
            for tap in axis.normalized_taps(length, position, uv_slope) {
                let (first, second, fraction) = match tap.sample {
                    BlurSample::Texel(index) => (index, index, u32::MAX),
                    BlurSample::Along { first, second, fraction } => (first, second, fraction),
                    BlurSample::Across { index, shift } => (index, shift.to_bits(), u32::MAX - 1),
                };
                table.extend([tap.level, first, second, fraction, tap.weight.to_bits()]);
            }
        }
        table[length as usize] = table.len() as u32;
        let limits = device.limits();
        let bytes = bytemuck::cast_slice(&table);
        if bytes.len() as u64 > super::ordinary_limit(&limits) {
            return None;
        }
        let buffer = super::initialized_buffer(device, "Blur windows", wgpu::BufferUsages::STORAGE, bytes)?;
        *slot = Some(WindowBuffer { length, reach: axis.reach, tile: axis.tile, uv_slope, buffer: buffer.clone() });
        Some((buffer, true))
    }
}

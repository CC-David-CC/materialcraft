//! A larger binding limit permits a pass. Only a live memory check admits its allocations
use super::{blur_device::BlurDevice, preview_memory::PreviewMemory};

/// Ask for at most one full 8K plane of packed RGBA16, without lowering any existing requirement
pub fn configure_material_device(descriptor: &mut wgpu::DeviceDescriptor<'_>, adapter: &wgpu::Adapter) {
    let info = adapter.get_info();
    if info.device_type != wgpu::DeviceType::DiscreteGpu || !PreviewMemory::supported(info.vendor) {
        return;
    }

    const COLOR_BYTES: u64 = 8192 * 8192 * size_of::<[u16; 4]>() as u64;
    let available = adapter.limits();
    let capacity = available.max_storage_buffer_binding_size.min(available.max_buffer_size).min(COLOR_BYTES);
    let request = &mut descriptor.required_limits;

    // Spare allocator blocks count against the same budget as live images. Keep them small
    // on devices that can admit large planes so a finished batch leaves room for the next
    if capacity > ordinary_limit(request) {
        descriptor.memory_hints = wgpu::MemoryHints::MemoryUsage;
    }

    request.max_storage_buffer_binding_size = request.max_storage_buffer_binding_size.max(capacity);
    request.max_buffer_size = request.max_buffer_size.max(capacity);
}

/// Unbudgeted scratch, tables and uploads keep the original binding ceiling
pub(crate) fn ordinary_limit(limits: &wgpu::Limits) -> u64 {
    limits.max_buffer_size.min(limits.max_storage_buffer_binding_size).min(wgpu::Limits::default().max_storage_buffer_binding_size)
}

pub(crate) fn headroom(memory: Option<(u64, u64)>, reserved: Option<u64>) -> u64 {
    // Presentation can supply an external reading with no corresponding allocator snapshot
    available(memory.map(|reading| (reading, 0)), reserved)
}

fn available(sample: Option<((u64, u64), u64)>, reserved: Option<u64>) -> u64 {
    let (Some(((total, free), baseline)), Some(reserved)) = (sample, reserved) else { return 0 };

    // Keep half the adapter for other work and two packed color planes for display and readback
    // Free VRAM reflects the sampled reservations. Charge growth since then without crediting releases
    const DISPLAY_AND_READBACK: u64 = 1 << 30;
    let growth = reserved.saturating_sub(baseline);
    (total / 2).saturating_sub(reserved).min(free.saturating_sub(DISPLAY_AND_READBACK).saturating_sub(growth))
}

impl BlurDevice {
    /// Called under the executor lock, immediately before allocating an oversized working set
    pub(super) fn admits_planes(&self, largest: u64, working_bytes: u64) -> bool {
        let limits = self.opened.device.limits();
        if largest > limits.max_buffer_size.min(limits.max_storage_buffer_binding_size) {
            return false;
        }

        if largest <= ordinary_limit(&limits) {
            return true;
        }

        let Some(shared) = &self.preview_memory else { return false };
        let reserved = || self.opened.device.generate_allocator_report().map(|report| report.total_reserved_bytes);
        let sample = PreviewMemory::sample(shared, &self.opened);
        let Some(current) = reserved() else { return false };
        let needed = working_bytes.max(largest);
        if needed <= available(sample, Some(current)) {
            return true;
        }

        // A completed branch may have released its scratch since the last asynchronous reading
        if sample.is_some_and(|((total, _), _)| needed > (total / 2).saturating_sub(current)) {
            return false;
        }

        needed <= available(PreviewMemory::recheck(shared, &self.opened, current), reserved())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_oversized_pass_charges_only_growth_against_sampled_free_memory() {
        const GIB: u64 = 1 << 30;
        let memory = (12 * GIB, 3 * GIB);
        let sampled = Some((memory, 2 * GIB));
        let idle = available(sampled, Some(2 * GIB));

        assert!(idle > headroom(Some(memory), Some(2 * GIB)));
        assert!(available(sampled, Some(3 * GIB)) < idle);
        assert_eq!(available(sampled, Some(GIB)), idle);
        assert!(available(sampled, Some(6 * GIB)) < GIB);
    }

    #[test]
    fn a_large_job_needs_both_current_free_memory_and_allocator_headroom() {
        const GIB: u64 = 1 << 30;
        let idle = Some((8 * GIB, 7 * GIB));
        let job = GIB;
        let allocated = Some(GIB);

        assert!(headroom(idle, allocated) >= job);
        assert!(headroom(None, allocated) < job);
        assert!(headroom(idle, None) < job);
        assert!(headroom(Some((8 * GIB, 2 * GIB)), allocated) < job);
        assert!(headroom(idle, Some(6 * GIB)) < job);
        assert!(headroom(Some((GIB, 0)), Some(GIB)) < job);
    }
}

use super::{blur_device::BlurDevice, filter_gpu::FilterGpu, slot::Slot};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, LazyLock, Mutex, PoisonError, Weak},
    time::Instant,
};

#[derive(Debug)]
pub(super) enum SetupFailure {
    Retry,
    Unavailable,
}

#[derive(Default)]
pub(super) enum FilterDeviceState {
    #[default]
    Cold,
    WarpSeen,
    Ready(Box<BlurDevice>),
    Draining {
        device: Box<BlurDevice>,
        retry: bool,
    },
    Unavailable,
}

impl FilterDeviceState {
    pub fn cold(&self) -> bool {
        matches!(self, Self::Cold | Self::WarpSeen)
    }

    pub fn reap(&mut self) -> bool {
        let Self::Draining { device, retry } = self else { return true };
        let opened = &device.opened;
        if !opened.health.device_lost() {
            let poll = catch_unwind(AssertUnwindSafe(|| opened.device.poll(wgpu::PollType::Poll)));
            match poll {
                Ok(Ok(status)) if status.is_queue_empty() => {}
                Err(_) => opened.health.record_device_loss("the backend failed while polling the retired queue".into()),
                _ if opened.health.device_lost() => {}
                _ => return false,
            }
        }
        *self = if *retry { Self::Cold } else { Self::Unavailable };
        true
    }

    pub fn acquire(&mut self, force: bool, warp: bool, gpu: Option<&FilterGpu>) -> Option<(&mut BlurDevice, f64)> {
        if gpu.is_some_and(|gpu| !gpu.health.is_ok()) {
            return None;
        }

        self.acquire_with(force, warp && gpu.is_none(), |force| match gpu {
            Some(gpu) => BlurDevice::from_gpu(gpu.clone(), force),
            None => BlurDevice::open(force),
        })
    }

    pub(super) fn acquire_with(
        &mut self,
        force: bool,
        warp: bool,
        open: impl FnOnce(bool) -> Result<BlurDevice, SetupFailure>,
    ) -> Option<(&mut BlurDevice, f64)> {
        if warp && !force && matches!(self, Self::Cold) {
            // A single warp costs less on CPU than opening a compute device
            *self = Self::WarpSeen;
            return None;
        }

        let mut setup_ms = 0.0;
        if self.cold() {
            let start = Instant::now();
            *self = match open(force) {
                Ok(device) => Self::Ready(Box::new(device)),
                Err(SetupFailure::Retry) => Self::Cold,
                Err(SetupFailure::Unavailable) => Self::Unavailable,
            };
            setup_ms = start.elapsed().as_secs_f64() * 1000.0;
        }

        match self {
            Self::Ready(device) => Some((device, setup_ms)),
            _ => None,
        }
    }
}

/// Concurrent sessions of the same admission mode share a device. Healthy devices disappear with
/// their last caller. A stalled queue alone stays owned even if that caller closes its document.
#[derive(Default)]
pub(super) struct DevicePool(Mutex<Devices>);

#[derive(Default)]
struct Devices {
    active: Weak<Slot>,
    draining: Option<Arc<Slot>>,
}

impl DevicePool {
    pub fn for_mode(forced: bool) -> &'static Self {
        static AUTO: LazyLock<DevicePool> = LazyLock::new(DevicePool::default);
        static FORCED: LazyLock<DevicePool> = LazyLock::new(DevicePool::default);
        if forced { &FORCED } else { &AUTO }
    }
    pub fn acquire(&self) -> Arc<Slot> {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.active.upgrade().unwrap_or_else(|| {
            let slot = Arc::<Slot>::default();
            state.active = Arc::downgrade(&slot);
            slot
        })
    }
    pub fn retain(&self, slot: &Arc<Slot>) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).draining = Some(slot.clone());
    }
    pub fn release(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).draining = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_retired_slots_outlive_the_last_document() {
        let pool = DevicePool::default();
        let document = pool.acquire();
        let live = Arc::downgrade(&document);
        assert!(Arc::ptr_eq(&document, &pool.acquire()));
        drop(document);
        assert!(live.upgrade().is_none());
        let worker = pool.acquire();
        let retired = Arc::downgrade(&worker);
        pool.retain(&worker);
        drop(worker);
        let next = pool.acquire();
        assert!(retired.ptr_eq(&Arc::downgrade(&next)));
        pool.release();
        drop(next);
        assert!(retired.upgrade().is_none());
    }
}

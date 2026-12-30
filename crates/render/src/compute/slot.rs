use super::filter_device_state::FilterDeviceState;
use std::{
    sync::{
        Condvar, Mutex, MutexGuard, PoisonError, TryLockError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Default)]
pub(super) struct Slot {
    pub state: Mutex<FilterDeviceState>,
    storage_limit: Mutex<Option<u64>>,
    released: Condvar,
}

impl Slot {
    pub fn set_storage_limit(&self, bytes: u64) {
        let mut limit = self.storage_limit.lock().unwrap_or_else(PoisonError::into_inner);
        *limit = Some(bytes);
        if let Ok(state) = self.state.try_lock() {
            drop(limit);
            self.release(state);
        }
    }

    pub fn wait_for_device(&self, cancel: &AtomicBool) -> Option<MutexGuard<'_, FilterDeviceState>> {
        // Only cancellation needs polling. A completed dispatch wakes one waiting sibling
        const CANCEL_CHECK_INTERVAL: Duration = Duration::from_millis(2);

        // Pair the final availability check with release so a wakeup cannot slip between check and wait
        let mut limit = self.storage_limit.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if cancel.load(Ordering::Relaxed) {
                // Pass on any wakeup consumed by this cancelled job
                self.released.notify_one();
                return None;
            }

            match self.state.try_lock() {
                Ok(state) => return Some(state),
                Err(TryLockError::Poisoned(_)) => return None,
                Err(TryLockError::WouldBlock) => {
                    (limit, _) = self.released.wait_timeout(limit, CANCEL_CHECK_INTERVAL).unwrap_or_else(PoisonError::into_inner);
                }
            }
        }
    }

    pub fn with_state<T>(&self, mut state: MutexGuard<'_, FilterDeviceState>, run: impl FnOnce(&mut FilterDeviceState) -> T) -> T {
        let result = run(&mut state);
        self.release(state);
        result
    }

    fn release(&self, mut state: MutexGuard<'_, FilterDeviceState>) {
        // Release the limit lock before trimming so setters never wait for eviction
        let mut limit = self.storage_limit.lock().unwrap_or_else(PoisonError::into_inner);
        while let (Some(bytes), FilterDeviceState::Ready(device)) = (*limit, &mut *state) {
            drop(limit);
            device.trim_storage(bytes);
            limit = self.storage_limit.lock().unwrap_or_else(PoisonError::into_inner);
            if *limit == Some(bytes) {
                break;
            }
        }

        // A setter either handed us its change above or can now acquire the idle device
        drop(state);
        self.released.notify_one();
    }
}

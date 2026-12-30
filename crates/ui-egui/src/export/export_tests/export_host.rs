use std::sync::atomic::{AtomicBool, Ordering};

/// Drop unstarted workers until the test lets the next attempt run inline.
pub(super) struct ExportHost {
    pub(super) ready: AtomicBool,
}

impl craft_host::Jobs for ExportHost {
    fn spawn(&self, _name: &str, job: Box<dyn FnOnce() + Send>) {
        if self.ready.load(Ordering::Relaxed) {
            job();
        }
    }
}

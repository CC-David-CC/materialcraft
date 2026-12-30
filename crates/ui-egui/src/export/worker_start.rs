use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// The host drops the callback unrun if it cannot start a thread. A delayed start keeps it alive.
pub(super) struct WorkerStart {
    pub(super) job: Option<Box<dyn FnOnce() + Send>>,
    pub(super) refused: Arc<AtomicBool>,
}

impl WorkerStart {
    pub(super) fn run(mut self) {
        if let Some(job) = self.job.take() {
            job();
        }
    }
}

impl Drop for WorkerStart {
    fn drop(&mut self) {
        if self.job.is_some() {
            self.refused.store(true, Ordering::Relaxed);
        }
    }
}

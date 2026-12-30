use std::sync::{Arc, atomic::AtomicBool};

use craft_host::Jobs;

use super::worker_start::WorkerStart;

/// Observe only the export queue's worker starts. The host still schedules every job.
pub(super) struct ExportJobs {
    pub(super) host: Arc<dyn Jobs>,
    pub(super) refused: Arc<AtomicBool>,
}

impl Jobs for ExportJobs {
    fn spawn(&self, name: &str, job: Box<dyn FnOnce() + Send>) {
        let start = WorkerStart { job: Some(job), refused: self.refused.clone() };
        self.host.spawn(name, Box::new(move || start.run()));
    }

    fn runs_inline(&self) -> bool {
        self.host.runs_inline()
    }
}

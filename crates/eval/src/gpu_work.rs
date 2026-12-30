use materialcraft_nodes::atomic::BlurExecution;
use std::collections::BTreeMap;

/// Actual device evaluations and transfers within one cook, including nested instances.
#[derive(Clone, Debug, Default)]
pub struct GpuWork {
    pub operations: BTreeMap<String, usize>,
    /// Fresh host image results, including nested filters but excluding instance wrappers.
    pub host_images: BTreeMap<String, usize>,
    /// Completed kernel dispatches. One Blur operation can execute several kernels.
    pub dispatches: u64,
    pub input_upload_bytes: u64,
    pub reused_input_bytes: u64,
    pub device_copy_bytes: u64,
    pub readback_bytes: u64,
}

impl GpuWork {
    pub(crate) fn record(&mut self, definition: &str, execution: &BlurExecution) {
        *self.operations.entry(definition.to_owned()).or_default() += 1;
        self.record_submission(execution);
    }

    pub(crate) fn record_filters(&mut self, inputs: usize, filters: &[materialcraft_nodes::atomic::GrayFilter], execution: &BlurExecution) {
        // The shared filter plan can skip an unused branch of a Switch
        let mut live = Vec::new();
        if execution.dispatches as usize != filters.len() {
            live.resize(filters.len(), false);
            if let Some(output) = live.last_mut() {
                *output = true;
            }
            for (index, filter) in filters.iter().enumerate().rev() {
                if live[index] {
                    for slot in filter.inputs() {
                        if let Some(source) = slot.checked_sub(inputs).and_then(|index| live.get_mut(index)) {
                            *source = true;
                        }
                    }
                }
            }
        }

        for (index, filter) in filters.iter().enumerate() {
            if live.get(index).copied().unwrap_or(true) {
                *self.operations.entry(filter.definition().into()).or_default() += 1;
            }
        }
        self.record_submission(execution);
    }

    pub(crate) fn record_submission(&mut self, execution: &BlurExecution) {
        self.dispatches = self.dispatches.saturating_add(u64::from(execution.dispatches));
        self.input_upload_bytes = self.input_upload_bytes.saturating_add(execution.input_upload_bytes);
        self.reused_input_bytes = self.reused_input_bytes.saturating_add(execution.reused_input_bytes);
        self.device_copy_bytes = self.device_copy_bytes.saturating_add(execution.device_copy_bytes);
        self.readback_bytes = self.readback_bytes.saturating_add(execution.readback_bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_core::OutputFormat;
    use materialcraft_nodes::atomic::{GrayFilter, WarpSampling};

    #[test]
    fn filter_counts_exclude_a_branch_discarded_by_the_device_plan() {
        let filters = [
            GrayFilter::DirectionalWarp { source: 0, map: 1, sampling: WarpSampling::new(64, 64, 4.0, 0.0, [true; 2], OutputFormat::U16) },
            GrayFilter::Switch { foreground: 0, background: 1, opacity: 0.5, destination: OutputFormat::U16 },
        ];
        let execution = BlurExecution {
            adapter: String::new(),
            dispatches: 1,
            input_upload_bytes: 0,
            reused_input_bytes: 0,
            device_copy_bytes: 0,
            readback_bytes: 0,
            window_uploads: 0,
            setup_ms: 0.0,
            encode_ms: 0.0,
            submit_to_host_ms: 0.0,
            device_pass_ms: None,
        };
        let mut work = GpuWork::default();
        work.record_filters(2, &filters, &execution);
        assert_eq!(work.operations, BTreeMap::from([("blend".into(), 1)]));
        assert_eq!(work.dispatches, 1);
    }
}

use materialcraft_engine::{HistogramChannel, core::BaseParameters};

/// Inspector choices and memoized values that live only while their node exists.
#[derive(Default)]
pub(crate) struct NodeControls {
    pub(crate) linked: Option<bool>,
    pub(crate) base: Option<(BaseParameters, u64)>,
    pub(crate) levels_values: bool,
    pub(crate) histogram_channel: HistogramChannel,
    pub(crate) curve_channel: usize,
    pub(crate) usage_keys: Vec<usize>,
    pub(crate) metadata_keys: Vec<usize>,
    pub(crate) transforms: std::collections::HashMap<egui::Id, [f64; 3]>,
}

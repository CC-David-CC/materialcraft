use crate::NodeOutput;
use materialcraft_core::OutputFormat;
use materialcraft_nodes::atomic::MaterialInput;

pub(super) struct WiredInput<'a> {
    pub(super) image: MaterialInput<'a>,
    pub(super) format: OutputFormat,
    pub(super) base_level: bool,
    pub(super) device_output: Option<&'a NodeOutput>,
}

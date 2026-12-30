use craft_texture::Image;
use materialcraft_core::OutputFormat;
use materialcraft_nodes::atomic::{BlurAxis, BlurExecution, BlurExecutor, MaterialImage};
use std::sync::{
    Weak,
    atomic::{AtomicBool, Ordering},
};

pub(super) struct RebuildProbe {
    pub intermediate: Weak<MaterialImage>,
    pub displayed: Weak<MaterialImage>,
    pub released_before_rebuild: AtomicBool,
}

impl BlurExecutor for RebuildProbe {
    fn accepts_graph(&self, _: u64) -> bool {
        // Sample before allocating the next graph, while the old preview is still displayed
        let released = self.intermediate.upgrade().is_none() && self.displayed.upgrade().is_some();
        self.released_before_rebuild.store(released, Ordering::Relaxed);
        false
    }

    fn execute(&self, _: &Image, _: &[BlurAxis], _: OutputFormat, _: Option<&AtomicBool>) -> Option<(Image, BlurExecution)> {
        None
    }
}

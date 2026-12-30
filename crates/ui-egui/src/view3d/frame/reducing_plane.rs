use std::sync::atomic::{AtomicUsize, Ordering};

use materialcraft_engine::image::Image;
use materialcraft_engine::nodes::atomic::MaterialPlane;

/// A resident height that reduces itself like the device does and counts full-plane reads
pub(super) struct ReducingPlane {
    pub(super) full: Image,
    pub(super) downloads: AtomicUsize,
}

impl MaterialPlane for ReducingPlane {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn download(&self) -> Option<Image> {
        self.downloads.fetch_add(1, Ordering::Relaxed);
        Some(self.full.clone())
    }

    fn reduced_gray(&self, side: u32) -> Option<Image> {
        if self.full.width() <= side && self.full.height() <= side {
            return None;
        }

        Some(self.full.resize(self.full.width().min(side), self.full.height().min(side), true))
    }

    fn bytes(&self) -> u64 {
        u64::from(self.full.width()) * u64::from(self.full.height()) * size_of::<f32>() as u64
    }
}

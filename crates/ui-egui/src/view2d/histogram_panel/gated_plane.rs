use std::sync::{Mutex, PoisonError};

use materialcraft_engine::image::{Image, Kind};
use materialcraft_engine::nodes::atomic::MaterialPlane;

/// A device plane whose readback waits while the test holds `gate`, and gives nothing when `lost`
#[derive(Default)]
pub(super) struct GatedPlane {
    pub(super) gate: Mutex<()>,
    pub(super) lost: bool,
}

impl MaterialPlane for GatedPlane {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn download(&self) -> Option<Image> {
        drop(self.gate.lock().unwrap_or_else(PoisonError::into_inner));
        (!self.lost).then(|| Image::filled(4, 4, Kind::Gray, [0.5; 4]))
    }

    fn bytes(&self) -> u64 {
        64
    }
}

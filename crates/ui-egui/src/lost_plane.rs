use materialcraft_engine::image::Image;
use materialcraft_engine::nodes::atomic::MaterialPlane;

/// A device plane the device can no longer read back
pub(crate) struct LostPlane;

impl MaterialPlane for LostPlane {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn download(&self) -> Option<Image> {
        None
    }

    fn bytes(&self) -> u64 {
        0
    }
}

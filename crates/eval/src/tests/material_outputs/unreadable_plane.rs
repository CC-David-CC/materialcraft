use craft_texture::Image;
use materialcraft_nodes::atomic::MaterialPlane;
use std::any::Any;

pub(super) struct UnreadablePlane;

impl MaterialPlane for UnreadablePlane {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn download(&self) -> Option<Image> {
        None
    }

    fn bytes(&self) -> u64 {
        0
    }
}

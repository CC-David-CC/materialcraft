use craft_texture::Image;
use materialcraft_nodes::atomic::MaterialPlane;

pub(super) struct RetiredPlane;

impl MaterialPlane for RetiredPlane {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn download(&self) -> Option<Image> {
        panic!("retiring an old preview must not read it back")
    }

    fn bytes(&self) -> u64 {
        4
    }
}

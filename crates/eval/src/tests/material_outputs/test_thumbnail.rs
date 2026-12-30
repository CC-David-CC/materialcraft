use craft_texture::Image;
use materialcraft_nodes::atomic::MaterialPlane;
use std::any::Any;

pub(super) struct TestThumbnail {
    pub(super) side: u32,
    pub(super) rgba: Vec<u8>,
}

impl MaterialPlane for TestThumbnail {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn download(&self) -> Option<Image> {
        None
    }

    fn thumbnail(&self, side: u32) -> Option<Vec<u8>> {
        (side == self.side).then(|| self.rgba.clone())
    }

    fn bytes(&self) -> u64 {
        self.rgba.len() as u64
    }
}

use craft_texture::Image;
use materialcraft_nodes::atomic::MaterialPlane;

pub(super) struct HostThumbnail(pub(super) Vec<u8>);

impl MaterialPlane for HostThumbnail {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn thumbnail(&self, side: u32) -> Option<Vec<u8>> {
        (side == super::NODE_FACE_SIDE).then(|| self.0.clone())
    }

    // The card has no GPU allocation and cannot supply the original pixels
    fn bytes(&self) -> u64 {
        0
    }

    fn download(&self) -> Option<Image> {
        None
    }
}

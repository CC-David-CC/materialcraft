use super::PreviewSource;
use craft_texture::Image;
use materialcraft_core::NodeId;
use materialcraft_nodes::atomic::{MaterialImage, MaterialPlane};
use std::sync::{Arc, OnceLock};

#[derive(Clone)]
pub(super) struct NodePicture {
    pub(super) icon: Arc<dyn MaterialPlane>,
    pub(super) source: Arc<PreviewSource>,
    pub(super) id: NodeId,
    pub(super) port: usize,
    pub(super) key: u64,
    pub(super) mean: Arc<OnceLock<[f32; 4]>>,
}

impl NodePicture {
    pub(super) fn image(self, original: &MaterialImage) -> Arc<MaterialImage> {
        Arc::new(MaterialImage::new(original.size, original.kind, original.format, Arc::new(self), || None))
    }
}

impl MaterialPlane for NodePicture {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn thumbnail(&self, side: u32) -> Option<Vec<u8>> {
        self.icon.thumbnail(side)
    }

    fn bytes(&self) -> u64 {
        self.icon.bytes()
    }

    fn download(&self) -> Option<Image> {
        let result = self.source.replay(vec![self.id], None);
        let node = result.nodes.get(&self.id)?;
        if node.key != self.key {
            return None;
        }

        result.image(self.id, self.port).cloned()
    }
}

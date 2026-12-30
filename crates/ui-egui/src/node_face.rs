use std::sync::Arc;

use craft_ui::primitives::{LoadedPicture, Revision, ThumbRender, ThumbRequest, ThumbSource};
use egui::ColorImage;
use materialcraft_engine::eval::{NODE_FACE_SIDE, NodeOutput};
use materialcraft_engine::image::Image;

use super::{NodeThumb, node_thumbnail};

/// A cooked node output. Large reductions use the thumbnail store’s existing job queue.
pub struct NodeFace<'a, T = Image> {
    /// The cooked output.
    pub image: &'a T,
}

impl ThumbSource<NodeThumb> for NodeFace<'_> {
    fn revision(&self, _key: &NodeThumb, _request: &ThumbRequest) -> Revision {
        Revision::new(0)
    }

    fn render(&self, _key: &NodeThumb, request: &ThumbRequest) -> ThumbRender {
        let side = request.side.clamp(1, NODE_FACE_SIDE);
        if self.image.width().max(self.image.height()) <= side {
            return ThumbRender::Ready(node_thumbnail::native_size(self.image));
        }

        let image = self.image.clone();
        ThumbRender::Later(Box::new(move |cancel| {
            let picture = node_thumbnail::render(&image, side, &|| cancel.is_cancelled());
            Ok(picture.map_or(LoadedPicture::Blank, LoadedPicture::Image))
        }))
    }
}

impl ThumbSource<NodeThumb> for NodeFace<'_, NodeOutput> {
    fn revision(&self, _key: &NodeThumb, _request: &ThumbRequest) -> Revision {
        Revision::new(0)
    }

    fn render(&self, key: &NodeThumb, request: &ThumbRequest) -> ThumbRender {
        let NodeOutput::Device(output) = self.image else {
            return self.image.ready_image().map_or(ThumbRender::Blank, |image| NodeFace { image }.render(key, request));
        };

        let output = Arc::clone(output);
        let side = request.side.clamp(1, NODE_FACE_SIDE);
        ThumbRender::Later(Box::new(move |cancel| {
            if cancel.is_cancelled() {
                return Ok(LoadedPicture::Blank);
            }

            let image = if let Some(bytes) = output.plane.thumbnail(side) {
                Some(ColorImage::from_rgba_unmultiplied(output.size.map(|n| n.min(side) as usize), &bytes))
            } else {
                output.host().and_then(|host| node_thumbnail::render(host, side, &|| cancel.is_cancelled()))
            };
            Ok(image.map_or(LoadedPicture::Blank, LoadedPicture::Image))
        }))
    }
}

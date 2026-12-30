use super::{CardThumb, NodeFace, NodeThumb};
use craft_ui::primitives::{Priority, Revision, TextureState, ThumbRender, ThumbRequest, ThumbSource, Thumbnails};
use materialcraft_engine::eval::NODE_FACE_SIDE;

pub(crate) struct CardPicture<'a, T> {
    pub(crate) image: &'a T,
    pub(crate) cook: u64,
}

impl<T> CardPicture<'_, T>
where
    Self: ThumbSource<CardThumb>,
{
    pub(super) fn state(&self, ctx: &egui::Context, store: &Thumbnails<CardThumb>, key: &CardThumb) -> TextureState {
        store.state(ctx, self, key, &ThumbRequest::for_cell(NODE_FACE_SIDE as f32, 1.0), Priority::VISIBLE)
    }
}

impl<'a, T> ThumbSource<CardThumb> for CardPicture<'a, T>
where
    NodeFace<'a, T>: ThumbSource<NodeThumb>,
{
    fn revision(&self, _key: &CardThumb, _request: &ThumbRequest) -> Revision {
        Revision::new(self.cook)
    }

    fn render(&self, key: &CardThumb, request: &ThumbRequest) -> ThumbRender {
        NodeFace { image: self.image }.render(&NodeThumb { cook: self.cook, port: key.port }, request)
    }
}

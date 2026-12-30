//! Package image thumbnails shared by Explorer and the project catalog.
use craft_ui::primitives::{
    ContentPainterCx, LoadFailure, LoadedPicture, Priority, Revision, ThumbPaint, ThumbRender, ThumbRequest, ThumbSource, ThumbnailOptions, Thumbnails,
};
use materialcraft_engine::{
    core::{Package, ResourceBytes},
    formats::{self, ResourceKind},
};

pub(crate) struct GraphIcon(ResourceBytes);

impl GraphIcon {
    pub(crate) fn from_package(package: &Package, name: &str) -> Option<Self> {
        if name.is_empty() {
            return None;
        }
        let resource = package.resource(name)?;
        if resource.bytes.is_empty() || !matches!(formats::resource_kind(&resource.file), ResourceKind::Bitmap | ResourceKind::Svg) {
            return None;
        }
        Some(Self(resource.bytes.clone()))
    }

    fn thumbnails(ctx: &egui::Context) -> Thumbnails<u64> {
        let options = ThumbnailOptions::new().max_side(128);
        #[cfg(not(target_arch = "wasm32"))]
        let options = options.lanes(1).jobs(craft_host::default_jobs());
        Thumbnails::in_context(ctx, "materialcraft-graph-icons", options)
    }

    pub(crate) fn paint(self, cx: &ContentPainterCx<'_>, rect: egui::Rect) {
        let _ = Self::thumbnails(cx.painter.ctx()).paint_cell(cx, rect, &self, &self.0.content_hash(), None);
    }

    pub(crate) fn paint_tile(self, cx: &ContentPainterCx<'_>, rect: egui::Rect) {
        let ctx = cx.painter.ctx();
        let thumbnails = Self::thumbnails(ctx);
        let request = ThumbRequest::for_cell(rect.size().max_elem(), ctx.pixels_per_point());
        let state = thumbnails.state(ctx, &self, &self.0.content_hash(), &request, Priority::VISIBLE);
        if let Some(texture) = state.shown() {
            crate::library::asset_picture(cx, rect, texture, None);
        } else {
            thumbnails.paint(cx, rect, &state, &ThumbPaint::default());
        }
    }
}

impl ThumbSource<u64> for GraphIcon {
    fn revision(&self, key: &u64, _request: &ThumbRequest) -> Revision {
        Revision::new(*key)
    }

    fn render(&self, _: &u64, request: &ThumbRequest) -> ThumbRender {
        let bytes = self.0.clone();
        let side = request.side;
        ThumbRender::Later(Box::new(move |cancel| {
            if cancel.is_cancelled() {
                return Err(LoadFailure::Missing);
            }
            let image = formats::decode(bytes.as_slice(), false).map_err(|_| LoadFailure::Missing)?;
            let largest = image.width().max(image.height()).max(1);
            let [width, height] = [image.width(), image.height()].map(|n| (n * side.min(largest) / largest).max(1));
            let rgba = crate::graph_pixels::rgba8(&image.resize(width, height, true), image.is_gray());
            Ok(LoadedPicture::Image(egui::ColorImage::from_rgba_unmultiplied([width as usize, height as usize], &rgba)))
        }))
    }
}

use std::sync::Arc;

use materialcraft_engine::image::{Image, Kind};
use materialcraft_engine::nodes::atomic::MaterialImage;

/// Where the pixels of the shown image are: on the host, or still on the device the window draws with
#[derive(Clone)]
pub(super) enum ShownImage {
    Host(Image),
    /// Drawn and inspected on the device; read back only when a tool needs the host pixels
    Device(Arc<MaterialImage>),
}

impl ShownImage {
    /// Width and height of the stored pixels
    pub(super) fn size(&self) -> [u32; 2] {
        match self {
            ShownImage::Host(image) => [image.width(), image.height()],
            ShownImage::Device(image) => image.size,
        }
    }

    pub(super) fn is_gray(&self) -> bool {
        match self {
            ShownImage::Host(image) => image.is_gray(),
            ShownImage::Device(image) => image.kind == Kind::Gray,
        }
    }

    /// The host pixels, read back from the device now for an explicit request such as Save
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn materialized(&self) -> Option<Image> {
        match self {
            ShownImage::Host(image) => Some(image.clone()),
            ShownImage::Device(image) => image.host().cloned(),
        }
    }

    /// A device image whose readback finished without pixels: the device cannot read it back
    pub(super) fn unreadable(&self) -> bool {
        matches!(self, ShownImage::Device(image) if !image.host_pending() && image.ready_host().is_none())
    }

    /// The host pixels when they are already on the host; a device image asks for them and wakes the window
    pub(super) fn host_or_request(&self, ctx: &egui::Context) -> Option<&Image> {
        match self {
            ShownImage::Host(image) => Some(image),
            ShownImage::Device(image) => {
                if image.host_pending() {
                    let (ctx, viewport) = (ctx.clone(), ctx.viewport_id());
                    image.request_host(move || ctx.request_repaint_of(viewport));
                }
                image.ready_host()
            }
        }
    }
}

use std::sync::{Arc, OnceLock, Weak};

use materialcraft_engine::eval::NODE_FACE_SIDE;
use materialcraft_engine::image::Image;
use materialcraft_engine::nodes::atomic::MaterialImage;

use crate::MaterialCraftApp;

/// Only the retained thumbnail is readable without a new cook while rendering is suspended.
pub(super) struct SuspendedPreview {
    pub(super) source: Weak<MaterialImage>,
    pub(super) pixels: Arc<OnceLock<Option<Image>>>,
}

impl SuspendedPreview {
    pub(super) fn request(app: &mut MaterialCraftApp, ctx: &egui::Context, image: Arc<MaterialImage>) {
        let source = Arc::downgrade(&image);
        if app.view2d.suspended_preview.as_ref().is_some_and(|held| held.source.ptr_eq(&source)) {
            return;
        }

        let preview = Self { source, pixels: Arc::default() };
        let pixels = preview.pixels.clone();
        let (ctx, viewport) = (ctx.clone(), ctx.viewport_id());
        let worker = std::thread::Builder::new().name("material-thumbnail-view".into()).spawn(move || {
            let [w, h] = image.size.map(|side| side.min(NODE_FACE_SIDE));
            pixels.get_or_init(|| {
                const RGBA_CHANNELS: u32 = 4;
                let bytes = image.plane.thumbnail(NODE_FACE_SIDE)?;
                if bytes.len() != (w * h * RGBA_CHANNELS) as usize {
                    return None;
                }

                Some(Image::generate(w, h, image.kind, |x, y| {
                    let start = ((y * w + x) * RGBA_CHANNELS) as usize;
                    std::array::from_fn(|i| f32::from(bytes[start + i]) / f32::from(u8::MAX))
                }))
            });
            ctx.request_repaint_of(viewport);
        });
        if worker.is_ok() {
            app.view2d.suspended_preview = Some(preview);
        }
    }
}

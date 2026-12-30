use std::sync::Arc;

use materialcraft_engine::image::Image;
use materialcraft_engine::nodes::atomic::MaterialImage;
use materialcraft_render::image_display::DisplaySettings;

use super::device_display::DeviceDisplay;

/// One pass's picture of a device image: what the raster display asks for with the size it lays the picture out at
pub(super) struct DevicePicture<'a> {
    pub(super) extent: [u32; 2],
    pub(super) ctx: egui::Context,
    pub(super) gpu: &'a mut DeviceDisplay,
    pub(super) image: Arc<MaterialImage>,
    pub(super) settings: DisplaySettings,
    pub(super) background: Option<&'a Image>,
}

impl DevicePicture<'_> {
    /// The window's texture for a picture laid out over `laid_out` points at `pixels_per_point`; a `wrap` texture
    /// repeats past its edges
    pub(super) fn texture(&mut self, laid_out: egui::Vec2, pixels_per_point: f32, wrap: bool) -> Option<egui::TextureId> {
        let texture =
            self.gpu.picture(&self.image, self.extent, self.settings, self.background, [laid_out.x * pixels_per_point, laid_out.y * pixels_per_point], wrap);
        if texture.is_none() {
            self.ctx.request_repaint();
        }
        texture
    }
}

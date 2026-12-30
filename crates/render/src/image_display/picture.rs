use std::sync::{Arc, Weak};

use craft_texture::{Image, ImageBacking};
use materialcraft_nodes::atomic::{MaterialImage, MaterialPlane};

use super::DisplaySettings;

/// The texture an image display last drew and what it shows
pub(super) struct Picture {
    pub(super) plane: Weak<dyn MaterialPlane>,
    pub(super) settings: DisplaySettings,
    pub(super) background: Option<ImageBacking>,
    pub(super) extent: [u32; 2],
    pub(super) size: [u32; 2],
    pub(super) factor: u32,
    pub(super) texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
}

impl Picture {
    /// The texture already shows `image` with `settings` over `background`
    pub(super) fn shows(&self, image: &MaterialImage, settings: &DisplaySettings, background: Option<&Image>) -> bool {
        self.plane.ptr_eq(&Arc::downgrade(&image.plane))
            && self.settings == *settings
            && match (&self.background, background) {
                (None, None) => true,
                (Some(held), Some(background)) => held.matches(background),
                _ => false,
            }
    }
}

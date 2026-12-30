use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use materialcraft_engine::image::{Image, Kind};
use materialcraft_engine::nodes::atomic::MaterialPlane;

/// A device plane that counts what is read from it; a texel read waits while the test holds `gate`
#[derive(Default)]
pub(super) struct CountingPlane {
    pub(super) downloads: AtomicUsize,
    pub(super) texels: AtomicUsize,
    pub(super) gate: Mutex<()>,
}

impl MaterialPlane for CountingPlane {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn download(&self) -> Option<Image> {
        self.downloads.fetch_add(1, Ordering::Relaxed);
        Some(Image::filled(4, 4, Kind::Color, [0.0; 4]))
    }

    fn read_texels(&self, texels: &[[u32; 2]], pixels: &mut [[f32; 4]], _: Option<&std::sync::atomic::AtomicBool>) -> Option<u64> {
        drop(self.gate.lock().unwrap_or_else(PoisonError::into_inner));
        self.texels.fetch_add(texels.len(), Ordering::Relaxed);
        for (pixel, &[x, y]) in pixels.iter_mut().zip(texels) {
            *pixel = [x as f32 / 4.0, y as f32 / 4.0, 0.5, 1.0];
        }
        Some(texels.len() as u64 * 8)
    }

    fn bytes(&self) -> u64 {
        4 * 4 * 8
    }
}

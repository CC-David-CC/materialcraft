use super::test_thumbnail::TestThumbnail;
use craft_texture::Image;
use materialcraft_nodes::atomic::MaterialPlane;
use std::any::Any;
use std::sync::{Arc, atomic::AtomicBool};

pub(super) struct TestPlane(pub(super) Image, pub(super) bool);

impl MaterialPlane for TestPlane {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn download(&self) -> Option<Image> {
        Some(self.0.clone())
    }

    fn compact_thumbnail(&self, side: u32) -> Option<Arc<dyn MaterialPlane>> {
        if self.1 {
            return None;
        }

        // Preview tests use uniform colors
        let pixel = self.0.get(0, 0, false).map(|value| (value * 255.0).round() as u8);
        let count = self.0.width().min(side) * self.0.height().min(side);
        Some(Arc::new(TestThumbnail { side, rgba: pixel.repeat(count as usize) }))
    }

    fn read_texels(&self, texels: &[[u32; 2]], pixels: &mut [[f32; 4]], _: Option<&AtomicBool>) -> Option<u64> {
        for (&[x, y], pixel) in texels.iter().zip(pixels) {
            *pixel = self.0.get(i64::from(x), i64::from(y), false);
        }
        Some((texels.len() * self.0.channels() * size_of::<f32>()) as u64)
    }

    fn bytes(&self) -> u64 {
        std::mem::size_of_val(self.0.data()) as u64
    }
}

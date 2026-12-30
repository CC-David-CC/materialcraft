use std::sync::Arc;

use craft_texture::{Image, Kind, Limits};
use materialcraft_nodes::atomic::MaterialPlane;

use super::buffer_plane::BufferPlane;

/// Full precision accumulation between stamp batches and floating point FX-Map outputs.
pub(super) struct FxMapFloatPlane {
    pub stored: Arc<dyn MaterialPlane>,
    pub size: [u32; 2],
    pub kind: Kind,
    pub(super) magnitude_bound: f64,
}

impl MaterialPlane for FxMapFloatPlane {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn bytes(&self) -> u64 {
        self.stored.bytes()
    }

    fn read_texels(&self, texels: &[[u32; 2]], pixels: &mut [[f32; 4]], cancel: Option<&std::sync::atomic::AtomicBool>) -> Option<u64> {
        self.stored.as_any().downcast_ref::<BufferPlane>()?.read_texels_with_layout(true, texels, pixels, cancel)
    }

    fn thumbnail(&self, side: u32) -> Option<Vec<u8>> {
        self.stored.as_any().downcast_ref::<BufferPlane>()?.float_thumbnail(side)
    }

    fn compact_thumbnail(&self, side: u32) -> Option<Arc<dyn MaterialPlane>> {
        self.stored.as_any().downcast_ref::<BufferPlane>()?.compact_float_thumbnail(side)
    }

    fn reduced_gray(&self, side: u32) -> Option<Image> {
        self.stored.as_any().downcast_ref::<BufferPlane>()?.reduced_float_gray(side)
    }

    fn download(&self) -> Option<Image> {
        let plane = self.stored.as_any().downcast_ref::<BufferPlane>()?;
        plane.read(plane.device.create_command_encoder(&Default::default()), &plane.buffer, |mapped| {
            Image::from_data(self.size[0], self.size[1], self.kind, bytemuck::try_cast_slice::<_, f32>(mapped).ok()?.to_vec(), &Limits::default()).ok()
        })
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires an admitted compute adapter"]
fn float_color_displays_and_compacts_without_a_host_image() {
    use crate::image_display::{DisplaySettings, ImageDisplay, MIX_ONE};
    use materialcraft_nodes::atomic::MaterialImage;

    let instance = craft_gpu_device::native_instance().unwrap();
    let gpu = craft_gpu_device::open(&instance, None, &craft_gpu_device::Preference::Auto, &craft_gpu_device::Request::default()).unwrap();
    let mut display = ImageDisplay::new(&gpu.device, &gpu.queue, gpu.health.clone()).unwrap();
    let size = [2, 1];
    let kind = Kind::Color;
    let pixels = [[1.0, 0.0, 0.25, 1.0], [0.0, 0.5, 1.0, 1.0]];
    let stored = super::material_device::test_plane(&gpu.device, &gpu.queue, gpu.health.clone(), size, kind, pixels.as_flattened());
    let plane = Arc::new(FxMapFloatPlane { stored, size, kind, magnitude_bound: 1.0 });
    let image = MaterialImage::new(size, kind, materialcraft_core::OutputFormat::F16, plane.clone(), || None);
    let settings = DisplaySettings { channel: None, srgb: true, premultiplied: false, black_backdrop: false, background_mix: 0, factor: 1 };

    display.draw(&image, settings, None).unwrap();

    let expected = [255, 0, 64, 255, 0, 128, 255, 255];
    assert_eq!(display.read_rgba8().unwrap().0, expected);
    assert_eq!(plane.compact_thumbnail(2).unwrap().thumbnail(2).unwrap(), expected);

    let mut sampled = [[0.0; 4]];
    plane.read_texels(&[[1, 0]], &mut sampled, None).unwrap();
    assert_eq!(sampled[0], pixels[1]);
    assert!(image.ready_host().is_none());

    let stored = super::material_device::test_plane(&gpu.device, &gpu.queue, gpu.health.clone(), size, kind, &[0.0; 8]);
    let transparent = Arc::new(FxMapFloatPlane { stored, size, kind, magnitude_bound: 0.0 });
    let image = MaterialImage::new(size, kind, materialcraft_core::OutputFormat::F32, transparent, || None);
    let background = Image::generate(4, 1, kind, |x, _| [0.0, (x % 2) as f32, 0.0, 1.0]);
    let settings = DisplaySettings { black_backdrop: true, background_mix: MIX_ONE, ..settings };

    display.draw(&image, settings, Some(&background)).unwrap();
    display.draw_resized(&image, [4, 1], settings, Some(&background)).unwrap();

    assert_eq!(display.read_rgba8().unwrap().0, background.to_rgba8_display());
    assert!(image.ready_host().is_none());
}

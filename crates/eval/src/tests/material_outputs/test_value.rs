use craft_texture::Image;
use materialcraft_nodes::atomic::MaterialPlane;
use std::any::Any;

pub(super) struct TestValue;

impl MaterialPlane for TestValue {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn bytes(&self) -> u64 {
        16
    }

    fn download(&self) -> Option<Image> {
        panic!("a device value is not an image")
    }

    fn read_value(&self) -> Option<[f32; 4]> {
        panic!("the pixel consumer must not read the value to the CPU")
    }
}

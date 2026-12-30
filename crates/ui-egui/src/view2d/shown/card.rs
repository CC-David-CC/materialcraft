use materialcraft_engine::image::{Image, Kind};
use materialcraft_engine::nodes::atomic::MaterialPlane;

pub(super) struct Card;

impl MaterialPlane for Card {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn download(&self) -> Option<Image> {
        Some(Image::filled(64, 64, Kind::Color, [1.5; 4]))
    }

    fn bytes(&self) -> u64 {
        64 * 64 * 4
    }
}

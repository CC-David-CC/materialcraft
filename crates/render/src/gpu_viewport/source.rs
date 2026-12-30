use craft_texture::ImageBacking;
use materialcraft_nodes::atomic::MaterialPlane;
use std::sync::Weak;

pub(super) enum Source {
    Host(ImageBacking),
    Device(Weak<dyn MaterialPlane>),
}

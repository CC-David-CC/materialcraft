use craft_texture::ImageBacking;
use materialcraft_core::OutputFormat;
use materialcraft_nodes::atomic::{MaterialInput, MaterialPlane};
use std::sync::{Arc, Weak};

/// A weak identity keeps stale allocations from matching a recycled address
pub(super) enum InputIdentity {
    Host(ImageBacking, bool),
    Device(Weak<dyn MaterialPlane>, OutputFormat),
}

impl InputIdentity {
    pub fn new(input: MaterialInput<'_>) -> Self {
        match input {
            MaterialInput::Host(image) => Self::Host(image.backing(), image.integer_sampling()),
            MaterialInput::Device(image) => Self::Device(Arc::downgrade(&image.plane), image.format),
        }
    }

    pub fn live(&self) -> bool {
        match self {
            Self::Host(backing, _) => backing.is_live(),
            Self::Device(plane, _) => plane.strong_count() != 0,
        }
    }

    pub fn matches(&self, input: MaterialInput<'_>) -> bool {
        match (self, input) {
            (Self::Host(backing, integer), MaterialInput::Host(image)) => *integer == image.integer_sampling() && backing.matches(image),
            (Self::Device(plane, format), MaterialInput::Device(image)) => *format == image.format && plane.ptr_eq(&Arc::downgrade(&image.plane)),
            _ => false,
        }
    }
}

use std::sync::{Arc, Weak};

use materialcraft_engine::nodes::atomic::MaterialImage;

use super::SLOTS;

/// A texel and its stored colour, `None` where the device could not read it
type Kept = ([u32; 2], Option<[f32; 4]>);

#[derive(Default)]
pub(super) struct Probed {
    pub(super) image: Option<Weak<MaterialImage>>,
    /// Each readout's last texel read, with `None` where the device could not read it
    pub(super) kept: [Option<Kept>; SLOTS],
    /// Each readout's texel being read
    pub(super) pending: [Option<[u32; 2]>; SLOTS],
    /// Display size and position of the pointer request whose answer has not been shown yet
    pub(super) pointer: Option<([u32; 2], [u32; 2])>,
}

impl Probed {
    pub(super) fn holds(&self, image: &Arc<MaterialImage>) -> bool {
        self.image.as_ref().is_some_and(|held| held.ptr_eq(&Arc::downgrade(image)))
    }
}

use craft_texture::Image;
use std::{collections::HashMap, sync::Weak};

type PlaneIdentity = (usize, u32, u32, usize);
type SavedMean = (Weak<dyn Send + Sync>, [f32; 4]);

/// Only the last inspection's planes. A weak owner protects against address recycling
/// and lets an edited or closed document release its pixels immediately.
#[derive(Default)]
pub(crate) struct InspectionMeans {
    planes: HashMap<PlaneIdentity, SavedMean>,
}

impl InspectionMeans {
    pub fn prepare(&mut self, cooked: &materialcraft_eval::Cooked) {
        // Reuse device means for host aliases without unpacking their U16 storage
        for result in cooked.nodes.values() {
            if let Some(output) = result.outputs.first()
                && let Some(image) = output.ready_image()
                && let Some(mean) = output.preview_mean()
            {
                let (key, owner) = identity(image);
                self.planes.insert(key, (owner, mean));
            }
        }
    }

    pub fn mean(&mut self, previous: &Self, image: &Image) -> [f32; 4] {
        let (key, owner) = identity(image);
        self.planes.entry(key).or_insert_with(|| previous.planes.get(&key).cloned().unwrap_or_else(|| (owner, image.mean()))).1
    }
}

fn identity(image: &Image) -> (PlaneIdentity, Weak<dyn Send + Sync>) {
    let (owner, _, _) = materialcraft_nodes::image_storage::pixel_allocation(image);
    let key = (owner.as_ptr().cast::<()>() as usize, image.width(), image.height(), image.channels());
    (key, owner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_texture::{Kind, Limits};
    use std::sync::Arc;

    #[test]
    fn aliased_gray_and_rgba_views_keep_their_own_means_and_release_their_pixels() {
        let data = Arc::new(vec![0.125, 0.25, 0.5, 1.0]);
        let witness = Arc::downgrade(&data);
        let gray = Image::from_data(2, 2, Kind::Gray, data.clone(), &Limits::default()).unwrap();
        let color = Image::from_data(1, 1, Kind::Color, data, &Limits::default()).unwrap();
        let mut previous = InspectionMeans::default();
        let mut current = InspectionMeans::default();
        assert_ne!(color.mean(), gray.mean());
        for _ in 0..2 {
            assert_eq!(current.mean(&previous, &gray), gray.mean());
            assert_eq!(current.mean(&previous, &color), color.mean());
            previous = std::mem::take(&mut current);
        }

        drop((gray, color));
        assert!(witness.upgrade().is_none());
    }
}

use craft_texture::Image;

/// A layer or a folder of layers of a layered PSD.
pub enum PsdItem<'a> {
    /// An image as a layer at the document's top left.
    Layer { name: String, image: &'a Image },
    /// A folder and its items, top first.
    Group { name: String, items: Vec<PsdItem<'a>> },
}

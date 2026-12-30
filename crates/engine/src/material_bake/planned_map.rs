pub(super) struct PlannedMap<'a> {
    pub(super) flip_y: bool,
    pub(super) usage: &'static str,
    pub(super) identifier: String,
    pub(super) image: &'a craft_texture::Image,
    pub(super) stem: String,
    pub(super) ext: &'static str,
    pub(super) depth: materialcraft_formats::Depth,
    pub(super) srgb: bool,
}

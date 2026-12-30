/// What last changed the 3D view's picture, which decides how long it rests before the full-quality frame
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FrameChange {
    /// A camera gesture
    #[default]
    Camera,
    /// A wheel step: the next one may follow in a frame or two
    Wheel,
    /// The view's size
    Resize,
    /// The material, look or scene while a pointer button is held, when the full-quality frame is not a quick GPU one
    Content,
}

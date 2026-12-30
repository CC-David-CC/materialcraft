#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum SceneItem {
    Root,
    Camera,
    Environment,
    Ambient,
    Light(usize),
    Object,
    Mesh,
    Materials,
    Material(usize),
    Input(usize, &'static str),
}

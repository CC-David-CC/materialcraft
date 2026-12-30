use super::BufferPlane;

pub(super) struct Region<'a> {
    pub(super) plane: &'a BufferPlane,
    pub(super) count: u32,
    pub(super) groups: u32,
    pub(super) start: u32,
}

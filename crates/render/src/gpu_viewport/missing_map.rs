use super::map_kind::MapKind;

/// What a channel without a current texture adds on the device before the frame is submitted
#[derive(Clone, Copy)]
pub(super) struct MissingMap {
    pub size: [u32; 2],
    pub kind: MapKind,
    /// False when the channel refills its previous texture of the same size
    pub allocate: bool,
    pub host: bool,
}

impl MissingMap {
    // Host uploads and the scalar unpack both stage the whole map with 256-byte-aligned rows
    pub(super) fn staged(self) -> bool {
        self.host || self.kind == MapKind::Scalar
    }
}

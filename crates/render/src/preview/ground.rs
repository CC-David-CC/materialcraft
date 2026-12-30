/// A matte floor under the mesh that catches its shadow and fades into the background.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ground {
    /// How far above the mesh's lowest point the floor lies, in mesh units.
    pub height: f32,
    /// How dark the mesh's shadow on the floor is, 0 (none) to 1.
    pub shadow_intensity: f32,
}

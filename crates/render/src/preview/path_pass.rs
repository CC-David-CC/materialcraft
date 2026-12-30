/// One pass of the GPU path tracer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathPass {
    /// Rays per pixel already summed for this view (0 starts the sum over).
    pub done: u32,
    /// Rays per pixel the frame gathers in all.
    pub target: u32,
    /// How much of the mirrored scene the ground plane shows (0 = no reflections).
    pub reflections: f32,
    /// How blurred those reflections are, 0 to 1.
    pub roughness: f32,
}

impl PathPass {
    /// Rays per pixel in this pass, capped by the unfinished part of the sample budget.
    pub fn sample_count(self, requested: u32) -> u32 {
        requested.clamp(1, super::MAX_SUPERSAMPLE).min(self.target.saturating_sub(self.done))
    }
}

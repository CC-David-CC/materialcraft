use materialcraft_render::gpu_viewport::{GpuViewport, RenderError, ViewportFrame};

use crate::view3d::frame_scene::FrameScene;

pub(super) struct Finished {
    pub(super) viewport: GpuViewport,
    pub(super) frame: Result<ViewportFrame, RenderError>,
    pub(super) scene: FrameScene,
    pub(super) milliseconds: f32,
    /// The path tracer's rays per pixel summed after this job; `None` for a whole frame
    pub(super) summed: Option<u32>,
    /// Dispatches the job ran: more than one when path tracer passes ran back to back
    pub(super) passes: u32,
}

use std::sync::Arc;
use std::time::Duration;

use materialcraft_engine::{eval::NodeOutput, nodes::atomic::BlurExecutor};
use materialcraft_render::{Lighting, Settings};

use super::frame_scene::FrameScene;

pub(super) struct ViewportJob {
    pub key: u64,
    pub full: bool,
    pub area: (u32, u32),
    pub content: u64,
    /// How long the path tracer keeps adding passes to this job: about one UI frame
    pub budget: Duration,
    pub pixels: [u32; 2],
    pub scene: FrameScene,
    pub light: Arc<Lighting>,
    pub settings: Settings,
    pub maps: [Option<NodeOutput>; 10],
    pub executor: Option<Arc<dyn BlurExecutor>>,
}

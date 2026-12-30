use std::collections::HashMap;
use std::sync::Arc;

use egui::TextureHandle;
use materialcraft_render::{Lighting, Scene};

#[cfg(not(target_arch = "wasm32"))]
use super::build_job::BuildJob;
use super::frame_job::FrameJob;
use super::frame_scene::FrameScene;
use super::overlay::Overlay;
use super::relief_job::ReliefJob;
use super::{Subject, Tool};

pub(super) type FramePixels = (u32, u32, Arc<Vec<u8>>);

/// What the 3D view keeps between frames
#[derive(Default)]
pub struct View3dState {
    pub(super) pinned: Option<super::pinned_material::PinnedMaterial>,
    pub(crate) viewport: Option<egui::Rect>,
    pub(super) scene: Option<(String, Arc<Scene>)>,
    /// The plain scene building on a worker thread
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) scene_job: Option<BuildJob<Scene>>,
    /// The scene displaced by the height output, keyed by what it was built from
    pub(super) displaced: Option<(u64, Arc<Scene>)>,
    /// The displaced scene building on a worker thread
    pub(super) relief_job: Option<ReliefJob>,
    /// The relief key whose device relief gave no host copy: it is raised on the host instead
    pub(super) relief_on_host: Option<u64>,
    /// The lighting of each environment shown so far, so switching back does not prefilter it again
    pub(super) lights: HashMap<String, Arc<Lighting>>,
    /// The lighting building on a worker thread
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) light_job: Option<BuildJob<Lighting>>,
    /// A new scene or lighting builds on worker threads while the frame on screen stays up (the
    /// window); otherwise it builds when a frame needs it (headless)
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) background_builds: bool,
    pub(super) tex: Option<TextureHandle>,
    /// What the texture shows: (content key, full quality)
    pub(super) key: Option<(u64, bool)>,
    /// The view size (points) the texture was rendered for
    pub(super) tex_size: Option<(u32, u32)>,
    /// The view size on the last frame
    pub(super) size: Option<(u32, u32)>,
    /// When the view's size or the camera last changed (app seconds)
    pub(super) changed_at: Option<f64>,
    /// What that change was
    pub(super) change: super::frame_change::FrameChange,
    /// The content key of the view on the last frame (everything but the camera pose)
    pub(super) content: Option<u64>,
    /// Milliseconds the last full-quality frame took (per pass for the path tracer)
    pub(super) full_ms: Option<f32>,
    /// The full-quality frame rendering on a worker thread
    pub(super) job: Option<FrameJob>,
    pub render_ms: f32,
    pub(super) map_error: bool,
    /// The current frame needs more material inputs than the viewport can bind.
    pub(crate) material_map_limit: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) gpu: Option<super::gpu_view::GpuView>,
    pub gpu_renders: u64,
    /// Frames rendered so far (previews and full quality)
    pub renders: u64,
    /// The last frame shown (RGBA8, for `view.screenshot`)
    pub shown: Option<(u32, u32, Arc<Vec<u8>>)>,
    /// The scene and camera that produced the displayed pixels
    pub(super) shown_scene: Option<FrameScene>,
    /// Index of the quality level of the last moving frame
    pub(super) move_level: usize,
    pub tool: Tool,
    /// A primary click picks the mesh while dragging still operates the camera or light
    pub selection_tool: bool,
    /// Optional canvas color for the studio preview. The document keeps its export background.
    pub(super) studio_background: Option<craft_theme::Rgba>,
    /// The backdrop to restore when the environment button is switched off
    pub(super) previous_background: materialcraft_engine::geom::view::Background,
    /// What the Properties panel shows of the 3D view, with what else was inspected when it was
    /// chosen: picking a node or a graph afterwards takes the panel back
    pub(super) inspected: Option<(Subject, u64)>,
    /// The material the Material page edits: 0 the default, 1 onward the added ones
    pub(crate) material_index: usize,
    /// The GPU path tracer's frame so far: its view's key, the rays per pixel summed and the time all its passes took
    pub(super) path_progress: Option<(u64, u32, f32)>,
    /// Materials ▸ Add's name dialog, while it is open
    pub(super) naming_material: Option<super::material_name_dialog::MaterialNameDialog>,
    /// The scene browser is open beside the view
    pub scene_browser: bool,
    pub(super) browser: super::scene_browser::SceneBrowser,
    pub(super) property_colors: super::property_colors::PropertyColors,
    /// The display helpers of the tool strip are explicitly hidden
    pub display_tools_hidden: bool,
    /// The mesh is selected
    pub selected: bool,
    /// A selecting click that waits for the host copy of the device relief it met the bounds of
    pub(super) pending_pick: Option<super::pending_pick::PendingPick>,
    /// The lines drawn over the frame, with the key of what they were made for
    pub(super) overlay: Option<(u64, Arc<Overlay>)>,
    /// The 3D tool's running press (b2-8: gesture state lives in app state)
    pub(super) press: super::navigation::Press,
}

impl View3dState {
    /// An explicit selection supersedes any click still waiting for relief geometry.
    pub(crate) fn set_selected(&mut self, selected: bool) {
        self.pending_pick = None;
        self.selected = selected;
    }

    /// Keep the inspected material and light tool on valid scene objects.
    pub(crate) fn reconcile_scene(
        &mut self,
        command: &str,
        params: &serde_json::Value,
        view: &materialcraft_engine::View3d,
        document_changed: bool,
        pin: &mut Option<crate::properties::PinnedProperties>,
    ) {
        let remaining = view.materials.len();
        let removed = if command == "view.3d.material.remove" { params["materialIndex"].as_u64().and_then(|index| usize::try_from(index).ok()) } else { None };
        let replaced = document_changed
            || matches!(
                command,
                "view.3d.reset"
                    | "view.3d.loadState"
                    | "view.3d.loadMesh"
                    | "view.3d.useResource"
                    | "package.activate"
                    | "package.close"
                    | "file.open"
                    | "file.reload"
            )
            || command.starts_with("file.new");

        if let Some(crate::properties::PinnedProperties::View3d { subject, material_index }) = pin
            && matches!(subject, Subject::Material | Subject::MaterialInput(_))
        {
            // Removing an earlier material shifts the pinned slot down by one
            if removed.is_some_and(|index| index < *material_index) {
                *material_index -= 1;
            } else if replaced || removed == Some(*material_index) || *material_index > remaining || !subject.valid_input(view, *material_index) {
                *pin = None;
            }
        }

        if removed.is_some_and(|index| index <= self.material_index) || replaced || self.material_index > remaining {
            self.material_index = 0;
            if let Some((Subject::MaterialInput(_), _)) = self.inspected {
                self.inspected = None;
            }
        }
        if let Some((subject, context)) = self.inspected
            && !subject.valid_input(view, self.material_index)
        {
            self.inspected = Some((Subject::Material, context));
            self.browser.selected = Some(super::scene_item::SceneItem::Material(self.material_index));
        }
        if command == "view.3d.material.remove" || replaced {
            self.browser = super::scene_browser::SceneBrowser::default();
        } else if let Some(super::scene_item::SceneItem::Light(index)) = self.browser.selected
            && command == "view.3d"
            && params[if index == 1 { "light2" } else { "light1" }]["enabled"] == false
            && !view.lights.get(index).is_some_and(|light| light.enabled)
        {
            self.browser.selected = None;
        }
    }

    /// The scene browser selects the light the viewport tool and its reset act on.
    pub(super) fn active_light(&self) -> usize {
        match self.browser.selected {
            Some(super::scene_item::SceneItem::Light(1)) => 1,
            _ => 0,
        }
    }

    /// A frame, its displaced geometry, or a new scene or lighting is still being built in the background
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.relief_job.is_some() || self.building() || self.gpu_busy()
    }

    fn building(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.scene_job.is_some() || self.light_job.is_some();
        #[cfg(target_arch = "wasm32")]
        false
    }

    /// The fraction of the shown frame's sample budget, while the path tracer is still gathering rays
    pub(super) fn render_progress(&self) -> Option<f32> {
        let (_, gathered_samples, _) = self.path_progress?;
        let displayed_view = &self.shown_scene.as_ref()?.view;
        let target_samples = displayed_view.path_samples.max(1);
        (displayed_view.path_tracer && gathered_samples < target_samples).then(|| gathered_samples as f32 / target_samples as f32)
    }

    fn gpu_busy(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.gpu.as_ref().is_some_and(super::gpu_view::GpuView::busy);
        #[cfg(target_arch = "wasm32")]
        false
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn attach_gpu(&mut self, display: &eframe::egui_wgpu::RenderState) -> Option<materialcraft_render::DeviceHealth> {
        self.gpu = super::gpu_view::GpuView::new(display);
        self.gpu.as_ref().map(|gpu| gpu.health.clone())
    }

    /// Start compiling the GPU viewport's pipelines ahead of its first frame
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn warm_up_gpu(&mut self) {
        if let Some(gpu) = &mut self.gpu {
            gpu.start_warm_up();
        }
    }

    pub(crate) fn gpu_available(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.gpu.as_ref().is_some_and(super::gpu_view::GpuView::available);
        #[cfg(target_arch = "wasm32")]
        false
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn release_gpu(&mut self) {
        self.path_progress = None;
        if let Some(gpu) = &mut self.gpu {
            if gpu.texture().is_some() {
                self.key = None;
                self.shown_scene = None;
                self.tex_size = None;
            }
            gpu.release();
        }
    }

    pub(crate) fn backend(&self) -> &'static str {
        #[cfg(not(target_arch = "wasm32"))]
        if self.gpu.as_ref().and_then(super::gpu_view::GpuView::shown_size).is_some() {
            return "gpu";
        }

        if self.shown.is_some() { "cpu" } else { "none" }
    }

    pub(super) fn texture(&self) -> Option<egui::TextureId> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(texture) = self.gpu.as_ref().and_then(super::gpu_view::GpuView::texture) {
            return Some(texture);
        }

        self.tex.as_ref().map(egui::TextureHandle::id)
    }

    pub(super) fn shown_size(&self) -> Option<(u32, u32)> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(size) = self.gpu.as_ref().and_then(super::gpu_view::GpuView::shown_size) {
            return Some(size);
        }

        self.shown.as_ref().map(|(width, height, _)| (*width, *height))
    }

    pub(crate) fn read_frame(&self) -> Result<Option<FramePixels>, &'static str> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(frame) = self.gpu.as_ref().and_then(super::gpu_view::GpuView::displayed_frame) {
            return super::output::read_gpu(frame).map(Some);
        }

        Ok(self.shown.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_engine::View3d;

    #[test]
    fn render_progress_uses_the_displayed_frames_sample_budget() {
        let displayed_view = View3d { path_tracer: true, path_samples: 64, ..View3d::default() };
        let shown_scene = FrameScene { scene: Arc::new(Scene::builtin("cube")), view: displayed_view, label: "Cube".into() };
        let mut state = View3dState { shown_scene: Some(shown_scene), path_progress: Some((1, 32, 0.0)), ..View3dState::default() };

        assert_eq!(state.render_progress(), Some(0.5));

        state.path_progress = Some((1, 64, 0.0));
        assert_eq!(state.render_progress(), None);
    }
}

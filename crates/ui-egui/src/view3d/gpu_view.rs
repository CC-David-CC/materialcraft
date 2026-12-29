use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui_wgpu::{RenderState, wgpu};
use materialcraft_engine::{eval::NodeOutput, nodes::atomic::MaterialInput};
use materialcraft_render::gpu_viewport::{GpuViewport, RenderError, ViewportFrame};

mod finished;
mod memory_check;
mod memory_wait;
mod pending;

use finished::Finished;
use memory_check::MemoryCheck;
use memory_wait::MemoryWait;
use pending::Pending;

use super::viewport_job::ViewportJob;
use crate::MaterialCraftApp;

pub(super) struct GpuView {
    display: RenderState,
    pub(super) health: materialcraft_render::DeviceHealth,
    viewport: Option<GpuViewport>,
    /// The viewport whose pipelines compile on a worker thread from the first frame the 3D view may
    /// draw on the GPU, until the first GPU frame takes it
    warming: Option<mpsc::Receiver<GpuViewport>>,
    pending: Option<Pending>,
    shown: Option<ViewportFrame>,
    texture: Option<egui::TextureId>,
    declined: Option<u64>,
    retry: Option<(u64, Instant)>,
    memory_wait: MemoryWait,
}

/// Only bypass a finished CPU frame if a retry can actually replace it.
fn retry_frame(retry: &mut Option<(u64, Instant)>, key: u64, ctx: &egui::Context, view: &materialcraft_engine::View3d, moving: bool) -> bool {
    if retry.is_none_or(|(pose, _)| pose != key) {
        return false;
    }

    if !GpuViewport::supports(&super::frame::frame_settings(view, 1, !moving)) {
        *retry = None;
        return false;
    }

    deadline_reached(*retry, key, ctx)
}

/// Compile the viewport's pipelines on a worker thread, so the first frame does not wait for them
fn warm_up(display: &RenderState, health: &materialcraft_render::DeviceHealth) -> Option<mpsc::Receiver<GpuViewport>> {
    let (sender, receiver) = mpsc::channel();
    let (device, queue, health) = (display.device.clone(), display.queue.clone(), health.clone());
    let worker = std::thread::Builder::new().name("materialcraft-view3d-pipelines".into()).spawn(move || {
        let _ = sender.send(GpuViewport::new(&device, &queue, health));
    });

    worker.ok().map(|_| receiver)
}

fn deadline_reached(retry: Option<(u64, Instant)>, key: u64, ctx: &egui::Context) -> bool {
    let Some((_, deadline)) = retry.filter(|(pose, _)| *pose == key) else { return false };
    if let Some(wait) = deadline.checked_duration_since(Instant::now()) {
        ctx.request_repaint_after(wait);
        return false;
    }

    true
}

impl GpuView {
    pub fn new(display: &RenderState) -> Option<Self> {
        GpuViewport::available(&display.device, &display.adapter).then(|| {
            let health = materialcraft_render::DeviceHealth::new();
            Self {
                display: display.clone(),
                warming: None,
                health,
                viewport: None,
                pending: None,
                shown: None,
                texture: None,
                declined: None,
                retry: None,
                memory_wait: MemoryWait::default(),
            }
        })
    }

    /// Start compiling the viewport's pipelines on a worker thread unless they are compiled,
    /// compiling or held by a running frame. Called only while the 3D view may draw on the GPU, so
    /// a view with GPU drawing off compiles nothing.
    pub fn start_warm_up(&mut self) {
        if self.viewport.is_none() && self.warming.is_none() && self.pending.is_none() {
            self.warming = warm_up(&self.display, &self.health);
        }
    }

    pub fn available(&self) -> bool {
        !self.display.is_device_lost() && self.health.is_ok()
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn texture(&self) -> Option<egui::TextureId> {
        self.shown.as_ref().and(self.texture)
    }

    pub fn shown_size(&self) -> Option<(u32, u32)> {
        self.shown.as_ref().map(|frame| (frame.size[0], frame.size[1]))
    }

    pub fn displayed_frame(&self) -> Option<&ViewportFrame> {
        self.shown.as_ref()
    }

    pub fn hide(&mut self) {
        self.shown = None;
        if let Some(viewport) = &mut self.viewport {
            viewport.clear_path();
        }

        if let Some(texture) = self.texture.take() {
            self.display.renderer.write().free_texture(&texture);
        }
    }

    pub fn release(&mut self) {
        self.hide();
        self.viewport = None;
        self.warming = None;
        self.declined = None;
        self.retry = None;
        self.memory_wait.clear();
        if self.pending.as_ref().is_some_and(|job| !matches!(job.result.try_recv(), Err(TryRecvError::Empty))) {
            self.pending = None;
        }
    }

    pub fn retry_due(&mut self, key: u64, ctx: &egui::Context, view: &materialcraft_engine::View3d, moving: bool) -> bool {
        retry_frame(&mut self.retry, key, ctx, view, moving)
    }

    /// Whether a view declined before the first VRAM reading arrived should draw on the device
    /// again; `reading` reports whether a reading is available now.
    pub fn memory_retry_due(
        &mut self,
        key: u64,
        ctx: &egui::Context,
        view: &materialcraft_engine::View3d,
        moving: bool,
        reading: impl FnOnce() -> bool,
    ) -> bool {
        // Another device frame reports back first and repaints when it does
        if self.pending.is_some() {
            return false;
        }

        if !GpuViewport::supports(&super::frame::frame_settings(view, 1, !moving)) {
            self.memory_wait.clear();
            return false;
        }

        match self.memory_wait.check(key, Instant::now(), reading) {
            MemoryCheck::Retry => {
                self.declined = None;
                true
            }
            MemoryCheck::Wait(after) => {
                ctx.request_repaint_after(after);
                false
            }
            MemoryCheck::Idle => false,
        }
    }

    pub fn can_draw(&self, key: u64, ctx: &egui::Context) -> bool {
        self.available() && (self.declined != Some(key) || deadline_reached(self.retry, key, ctx))
    }

    pub fn supports_path_size(&self, pixels: [u32; 2]) -> bool {
        GpuViewport::supports_path_size(&self.display.device, pixels)
    }

    pub fn collect(app: &mut MaterialCraftApp, ctx: &egui::Context, wanted: u64, moving_content: Option<u64>) {
        Self::poll(app, Some((ctx, wanted, moving_content)));
    }

    /// Leave the worker in charge of its viewport until it returns it.
    pub(super) fn collect_hidden(app: &mut MaterialCraftApp) {
        Self::poll(app, None);
    }

    fn poll(app: &mut MaterialCraftApp, target: Option<(&egui::Context, u64, Option<u64>)>) {
        let previous_renderer = super::renderer_label(app);
        let Some(gpu) = &mut app.view3d.gpu else { return };
        let Some(pending) = gpu.pending.take() else { return };

        match pending.result.try_recv() {
            Ok(mut finished) => {
                let current =
                    target.is_some_and(|(_, wanted, moving_content)| pending.key == wanted || !pending.full && moving_content == Some(pending.content));

                // A frame of another view still replaces an older picture when nothing was shown since it started
                let newer = target.is_some() && finished.frame.is_ok() && app.view3d.renders == pending.renders;
                let allowed = (current || newer) && !finished.scene.scene.host_copy_failed() && gpu.available() && app.session.cook_resources.gpu_filters;
                if !allowed || finished.frame.is_err() {
                    finished.viewport.clear_path();
                    app.view3d.path_progress = None;
                }

                gpu.viewport = Some(finished.viewport);
                if let Some((ctx, ..)) = target.filter(|_| allowed) {
                    let frame = match finished.frame {
                        Ok(frame) => frame,
                        Err(error) => {
                            gpu.declined = Some(pending.key);
                            gpu.memory_wait.failed(pending.key, error, Instant::now());
                            gpu.retry = if matches!(error, RenderError::Timeout) && gpu.retry.is_none_or(|(key, _)| key != pending.key) {
                                const TIMEOUT_RETRY_DELAY: Duration = Duration::from_millis(500);
                                Some((pending.key, Instant::now() + TIMEOUT_RETRY_DELAY))
                            } else {
                                None
                            };
                            return;
                        }
                    };

                    // A frame of another view leaves the wanted view's refusal and retry in place
                    if current {
                        gpu.retry = None;
                        gpu.declined = None;
                    }
                    let mut renderer = gpu.display.renderer.write();
                    if let Some(texture) = gpu.texture {
                        renderer.update_egui_texture_from_wgpu_texture(&gpu.display.device, &frame.view, wgpu::FilterMode::Linear, texture);
                    } else {
                        gpu.texture = Some(renderer.register_native_texture(&gpu.display.device, &frame.view, wgpu::FilterMode::Linear));
                    }
                    drop(renderer);

                    gpu.shown = Some(frame);
                    app.view3d.tex = None;
                    app.view3d.shown = None;
                    app.view3d.render_ms = finished.milliseconds;
                    if pending.full {
                        app.view3d.full_ms = Some(finished.milliseconds / finished.passes.max(1) as f32);
                    }

                    // A path tracer job adds to the frame its view has so far: the time counts all its passes
                    let before = app.view3d.path_progress.filter(|(key, ..)| *key == pending.key).map_or(0.0, |(.., milliseconds)| milliseconds);
                    if finished.summed.is_some() {
                        app.view3d.render_ms += before;
                    }
                    app.view3d.path_progress = finished.summed.map(|summed| (pending.key, summed, app.view3d.render_ms));
                    app.view3d.renders += 1;
                    app.view3d.gpu_renders += 1;
                    app.view3d.shown_scene = Some(finished.scene);
                    app.view3d.key = Some((pending.key, pending.full));
                    if !pending.full {
                        app.view3d.move_level = super::frame::next_move_level(app.view3d.move_level, finished.milliseconds);
                    }
                    app.view3d.tex_size = Some(pending.area);

                    if super::renderer_label(app) != previous_renderer {
                        ctx.request_repaint();
                    }
                }
            }
            Err(TryRecvError::Empty) => gpu.pending = Some(pending),
            Err(TryRecvError::Disconnected) => {
                gpu.declined = Some(pending.key);
                gpu.retry = None;
                app.view3d.path_progress = None;
            }
        }
    }

    /// Start `job` on a worker thread unless one is running; `renders` counts the frames shown so far
    pub fn start(&mut self, ctx: &egui::Context, job: ViewportJob, renders: u64) -> bool {
        if self.pending.is_some() {
            return true;
        }

        let (sender, result) = mpsc::channel();
        let device = self.display.device.clone();
        let queue = self.display.queue.clone();
        let health = self.health.clone();
        let viewport = self.viewport.take();
        let warming = self.warming.take();
        let (repaint, viewport_id) = (ctx.clone(), ctx.viewport_id());
        let (key, area, full, content) = (job.key, job.area, job.full, job.content);
        let worker = std::thread::Builder::new().name("materialcraft-view3d-gpu".into()).spawn(move || {
            let start = std::time::Instant::now();

            // The first frame waits here, off the UI thread, for the pipelines compiling since the window opened
            let mut viewport =
                viewport.or_else(|| warming.and_then(|warming| warming.recv().ok())).unwrap_or_else(|| GpuViewport::new(&device, &queue, health));
            let maps = job.maps.each_ref().map(|m| match m {
                Some(NodeOutput::Device(image)) => Some(MaterialInput::Device(image)),
                Some(output) => output.ready_image().map(MaterialInput::Host),
                None => None,
            });
            let memory = || job.executor.as_ref().and_then(|executor| executor.preview_memory());

            // Path tracer passes follow back to back while the next one, as long as the last, ends within the budget
            let (mut passes, mut pass_start) = (1, start);
            let more = || {
                let now = Instant::now();
                let fits = now.duration_since(start) + now.duration_since(pass_start) <= job.budget;
                pass_start = now;
                passes += u32::from(fits);
                fits
            };
            let rendered = viewport
                .render_with_memory(&job.scene.scene, maps, &job.light, &job.settings, job.pixels, memory)
                .and_then(|frame| viewport.add_path_passes(frame, &job.scene.scene, maps, &job.light, &job.settings, more));
            let milliseconds = start.elapsed().as_secs_f32() * 1_000.0;
            let (frame, summed) = match rendered {
                Ok((frame, summed)) => (Ok(frame), summed),
                Err(error) => (Err(error), None),
            };

            // The Samples overlay counts the rays summed so far
            let mut scene = job.scene;
            if let Some(summed) = summed {
                scene.view.samples = summed;
            }
            let _ = sender.send(Finished { viewport, frame, scene, milliseconds, summed, passes });
            repaint.request_repaint_of(viewport_id);
        });
        if worker.is_err() {
            self.retry = None;
            return false;
        }

        self.pending = Some(Pending { key, full, area, content, renders, result });
        true
    }
}

impl Drop for GpuView {
    fn drop(&mut self) {
        if let Some(texture) = self.texture.take() {
            self.display.renderer.write().free_texture(&texture);
        }
    }
}

#[test]
fn resting_ao_keeps_a_timed_out_moving_frame_retry() {
    let view = materialcraft_engine::View3d { ambient_occlusion: 1, shadows: false, ..Default::default() };
    let ctx = egui::Context::default();
    let mut retry = Some((1, Instant::now()));
    assert!(retry_frame(&mut retry, 1, &ctx, &view, true));
    assert!(retry_frame(&mut retry, 1, &ctx, &view, false), "the GPU draws the resting ambient occlusion frame");
    assert!(retry.is_some());
}

#[cfg(test)]
mod tests;

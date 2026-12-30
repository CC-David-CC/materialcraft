use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use craft_gpu_device::{Preference, Request};
use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetupExisting};
use materialcraft_engine::{View3d, core::OutputFormat, geom::view::SceneMaterial, image::Image, nodes::atomic::MaterialImage};
use materialcraft_render::{DeviceHealth, Lighting, Scene, Settings};
use serde_json::json;

use super::*;
use crate::view3d::frame_scene::FrameScene;

fn display() -> Option<RenderState> {
    let instance = craft_gpu_device::native_instance().ok()?;
    let opened = craft_gpu_device::open(&instance, None, &Preference::Auto, &Request::default()).ok()?;
    if !GpuViewport::available(&opened.device, &opened.adapter) {
        return None;
    }

    let setup = WgpuSetupExisting { instance: instance.clone(), adapter: opened.adapter, device: opened.device, queue: opened.queue };
    let config = WgpuConfiguration { wgpu_setup: setup.into(), ..Default::default() };
    let create = RenderState::create_without_surface(&config, &instance, |_| wgpu::TextureFormat::Rgba8Unorm, Default::default());
    let mut create = std::pin::pin!(create);
    let mut context = Context::from_waker(Waker::noop());
    let start = Instant::now();
    loop {
        if let Poll::Ready(display) = create.as_mut().poll(&mut context) {
            return Some(display.unwrap());
        }

        assert!(start.elapsed() < Duration::from_secs(30), "creating the test display stalled");
        std::thread::yield_now();
    }
}

fn raised(display: &RenderState, health: DeviceHealth, mesh: &str) -> FrameScene {
    let image = Image::gray(32, 32, |x, y| ((x + y) % 11) as f32 / 10.0);
    let plane = materialcraft_render::resident_test_plane(&display.device, &display.queue, health, &image);
    let height = MaterialImage::new([32; 2], image.kind(), OutputFormat::U16, plane, || None);
    let base = Arc::new(Scene::builtin(mesh));
    let mut view = View3d::default();
    let scene = Arc::new(materialcraft_render::raised_height_on_device(&base, &height, false, &view, 4096).unwrap());
    view.materials.push(SceneMaterial { name: "Varnish".into(), parts: scene.mesh.materials.clone(), ..Default::default() });

    assert!(scene.host_copy_pending());
    FrameScene { scene, view, label: mesh.into() }
}

#[test]
fn hidden_3d_view_recovers_the_worker_viewport_without_publishing_its_frame() {
    let Some((_adapter, display)) = crate::native_adapter_test(display) else { return };
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    app.session.cook_resources.gpu_filters = true;
    let mut gpu = GpuView::new(&display).unwrap();
    let mut viewport = GpuViewport::new(&display.device, &display.queue, gpu.health.clone());
    let (send, result) = mpsc::channel();
    gpu.pending = Some(Pending { key: 1, full: true, area: (16, 16), content: 1, renders: 0, result });
    app.view3d.gpu = Some(gpu);
    app.ui.dock.close(crate::docking::Panel::View3d);

    crate::view3d::collect_builds(&mut app);
    assert!(app.view3d.busy(), "the worker still owns the viewport");

    let scene = FrameScene { scene: Arc::new(Scene::builtin("plane")), view: View3d::default(), label: "Plane".into() };
    let light = Arc::new(Lighting::new("studio"));
    let frame = viewport.render(&scene.scene, [None; 10], &light, &Settings::for_view(&scene.view), [16; 2]).unwrap();
    send.send(Finished { viewport, frame: Ok(frame), scene, milliseconds: 1.0, summed: None, passes: 1 }).unwrap();
    crate::view3d::collect_builds(&mut app);

    let gpu = app.view3d.gpu.as_ref().unwrap();
    assert!(!app.view3d.busy());
    assert!(gpu.viewport.is_some());
    assert!(gpu.texture().is_none() && app.view3d.shown_scene.is_none());
}

#[test]
fn a_finished_frame_cannot_republish_a_relief_after_its_host_read_failed() {
    let Some((_adapter, display)) = crate::native_adapter_test(display) else { return };

    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    app.session.cook_resources.gpu_filters = true;
    let mut gpu = GpuView::new(&display).unwrap();
    let mut viewport = GpuViewport::new(&display.device, &display.queue, gpu.health.clone());
    let read_health = DeviceHealth::new();
    let scene = raised(&display, read_health.clone(), "cube");
    let light = Arc::new(Lighting::new("studio"));
    let frame = viewport.render(&scene.scene, [None; 10], &light, &Settings::for_view(&scene.view), [16; 2]).unwrap();
    let (send, result) = mpsc::channel();
    gpu.pending = Some(Pending { key: 1, full: true, area: (16, 16), content: 1, renders: 0, result });
    app.view3d.gpu = Some(gpu);
    app.view3d.path_progress = Some((1, 1, 0.0));

    // Only the height transfer fails, so the viewport can still publish the delayed frame
    read_health.confirm_device_lost("failed height read".into());
    assert!(scene.scene.on_host().is_none());
    assert!(scene.scene.host_copy_failed());

    let weak = Arc::downgrade(&scene.scene);
    send.send(Finished { viewport, frame: Ok(frame), scene, milliseconds: 1.0, summed: Some(2), passes: 1 }).unwrap();
    GpuView::collect(&mut app, &egui::Context::default(), 1, None);

    assert!(app.view3d.key.is_none(), "the failed relief was shown again");
    assert!(app.view3d.path_progress.is_none());
    assert!(weak.upgrade().is_none());
}

#[test]
fn helpers_wait_for_the_raised_mesh_without_starting_a_read() {
    let Some((_adapter, display)) = crate::native_adapter_test(display) else { return };

    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    let scene = raised(&display, DeviceHealth::new(), "cube");
    let relief = scene.scene.clone();
    app.view3d.shown_scene = Some(scene);
    app.session.view3d.show_grid = true;
    let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 240.0));

    crate::view3d::overlays::prepare(&mut app, area, area, 1.0);

    assert!(app.view3d.overlay.is_none());
    assert!(relief.host_copy_pending());

    relief.on_host().unwrap();
    crate::view3d::overlays::prepare(&mut app, area, area, 1.0);

    assert!(app.view3d.overlay.is_some());
}

#[test]
fn a_control_export_defers_the_host_read_and_keeps_the_displayed_layers() {
    let Some((_adapter, display)) = crate::native_adapter_test(display) else { return };

    let ctx = egui::Context::default();
    MaterialCraftApp::install_headless_runtime(&ctx, None).unwrap();
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    let (sender, requests) = mpsc::channel();
    app.control = Some(craft_automation::ControlChannel::new(requests));
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layers.obj");
    let scene = raised(&display, DeviceHealth::new(), "cube");
    let weak = Arc::downgrade(&scene.scene);
    app.view3d.shown_scene = Some(scene);
    let (export, reply) = craft_automation::ControlRequest::new("command.run", json!({"id":"view.3d.exportLayers","params":{"path":path}}));
    let (ping, pong) = craft_automation::ControlRequest::new("ping", json!({}));
    sender.send(export).unwrap();
    sender.send(ping).unwrap();

    crate::control::poll(&mut app, &ctx);
    assert_eq!(pong.try_recv().unwrap()["result"], "pong");
    assert!(matches!(reply.try_recv(), Err(TryRecvError::Empty)), "the first poll waited for the mesh");
    app.view3d.shown_scene = None;
    let start = Instant::now();
    let result = loop {
        crate::control::poll(&mut app, &ctx);
        if let Ok(result) = reply.try_recv() {
            break result;
        }

        assert!(start.elapsed() < Duration::from_secs(30), "no export reply");
        std::thread::yield_now();
    };

    assert_eq!(result["ok"], true, "{result}");
    assert!(std::fs::read_to_string(path).unwrap().contains("usemtl Varnish"));
    assert!(weak.upgrade().is_none());
}

#[test]
fn deferred_resources_follow_the_shown_mesh_but_never_a_reloaded_package() {
    use crate::view3d::output::request_mesh;

    let Some((_adapter, display)) = crate::native_adapter_test(display) else { return };

    let ctx = egui::Context::default();
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    for (mesh, reload) in [("cube", false), ("torus", true)] {
        let scene = raised(&display, DeviceHealth::new(), mesh);
        let weak = Arc::downgrade(&scene.scene);
        app.view3d.shown_scene = Some(scene);
        let resources = app.session.pkg.resources.len();

        request_mesh(&mut app, &ctx, "view.3d.createResource");
        assert_eq!(app.session.pkg.resources.len(), resources, "the menu waited for reconstruction");
        app.view3d.shown_scene = None;
        if reload {
            let replacement = app.session.pkg.clone();
            materialcraft_engine::file_cmds::replace_package(&mut app.session, replacement, None);
        }

        let start = Instant::now();
        while app.mesh_export.is_some() {
            crate::control::poll(&mut app, &ctx);
            assert!(start.elapsed() < Duration::from_secs(30), "reconstruction stalled");
            std::thread::yield_now();
        }

        assert!(weak.upgrade().is_none());
        if reload {
            assert_eq!(app.session.pkg.resources.len(), resources);
        } else {
            assert!(app.session.pkg.resources.len() > resources);
            assert!(app.session.pkg.resources.last().unwrap().name.contains(mesh));
        }
    }
}

#[test]
fn a_failed_deferred_mesh_read_answers_without_creating_a_resource() {
    let Some((_adapter, display)) = crate::native_adapter_test(display) else { return };

    let ctx = egui::Context::default();
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    let resources = app.session.pkg.resources.len();
    let (sender, requests) = mpsc::channel();
    app.control = Some(craft_automation::ControlChannel::new(requests));
    let health = DeviceHealth::new();
    app.view3d.shown_scene = Some(raised(&display, health.clone(), "cube"));
    health.confirm_device_lost("failed height transfer".into());
    let command = json!({"id":"view.3d.createResource"});
    let (first, reply) = craft_automation::ControlRequest::new("command.run", command.clone());
    let (second, busy) = craft_automation::ControlRequest::new("command.run", command);
    sender.send(first).unwrap();
    sender.send(second).unwrap();

    crate::control::poll(&mut app, &ctx);
    assert!(busy.try_recv().unwrap()["error"].as_str().unwrap().contains("in progress"));

    let start = Instant::now();
    while app.mesh_export.is_some() {
        crate::control::poll(&mut app, &ctx);
        assert!(start.elapsed() < Duration::from_secs(30), "no failure reply");
        std::thread::yield_now();
    }

    assert!(reply.try_recv().unwrap()["error"].as_str().unwrap().contains("could not be read"));
    assert_eq!(app.session.pkg.resources.len(), resources);
}

#[test]
fn closing_the_window_drops_undelivered_exports_without_writing() {
    let Some((_adapter, display)) = crate::native_adapter_test(display) else { return };

    let ctx = egui::Context::default();
    let directory = tempfile::tempdir().unwrap();
    for mesh in ["cube", "torus"] {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let (sender, requests) = mpsc::channel();
        app.control = Some(craft_automation::ControlChannel::new(requests));
        let scene = raised(&display, DeviceHealth::new(), mesh);
        let weak = Arc::downgrade(&scene.scene);
        app.view3d.shown_scene = Some(scene);
        let path = directory.path().join(format!("{mesh}.obj"));
        let command = json!({"id":"view.3d.exportGeometry","params":{"path":path}});
        let (request, reply) = craft_automation::ControlRequest::new("command.run", command);
        sender.send(request).unwrap();

        crate::control::poll(&mut app, &ctx);
        assert!(app.mesh_export.is_some());
        drop(app);

        let start = Instant::now();
        while weak.upgrade().is_some() {
            assert!(start.elapsed() < Duration::from_secs(30), "the worker retained the displayed scene");
            std::thread::yield_now();
        }

        assert!(matches!(reply.try_recv(), Err(TryRecvError::Disconnected)));
        assert!(!path.exists());
    }
}

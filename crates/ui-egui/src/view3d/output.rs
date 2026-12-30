//! What leaves the 3D view: the rendered frame as a file or on the clipboard, the shown mesh as
//! an OBJ file, and the view's state as a file to load again later

use crate::MaterialCraftApp;
use crate::i18n::{tr, trf};
use craft_ui::runtime::commands::{ClipItem, ClipboardHandle};

mod destination;
#[cfg(not(target_arch = "wasm32"))]
mod mesh_export;
#[cfg(not(target_arch = "wasm32"))]
mod render_export;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use mesh_export::MeshExport;

use destination::Destination;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use render_export::RenderExport;

use super::view3d_state::FramePixels;

#[cfg(not(target_arch = "wasm32"))]
use materialcraft_render::gpu_viewport::ViewportFrame;

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn read_gpu(frame: &ViewportFrame) -> Result<FramePixels, &'static str> {
    let pixels = frame.read_rgba8().ok_or("The 3D view could not be read from the GPU. Please try again.")?;
    Ok((frame.size[0], frame.size[1], std::sync::Arc::new(pixels)))
}

/// Pin the texture that was on screen at the click. A newer render can use another texture.
fn export(app: &mut MaterialCraftApp, ctx: &egui::Context, destination: Destination) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if app.render_export.is_some() {
            app.toast(tr("The previous render export is still in progress"), true);
            return;
        }

        if let Some(frame) = app.view3d.gpu.as_ref().and_then(super::gpu_view::GpuView::displayed_frame).cloned() {
            let (send, result) = std::sync::mpsc::channel();
            let (wake, viewport) = (ctx.clone(), ctx.viewport_id());
            let worker = std::thread::Builder::new().name("materialcraft-render-export".into()).spawn(move || {
                let _ = send.send(read_gpu(&frame));
                wake.request_repaint_of(viewport);
            });
            if worker.is_ok() {
                app.render_export = Some(RenderExport { destination, result });
            } else {
                app.toast(tr("The render export could not start. Please try again."), true);
            }
            return;
        }
    }
    if let Some(frame) = app.view3d.shown.clone() {
        deliver(app, ctx, destination, frame);
    }
}

/// Poll from the window's frame loop, including while the 3D panel is hidden.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn poll_render(app: &mut MaterialCraftApp, ctx: &egui::Context) {
    use std::sync::mpsc::TryRecvError;

    let Some(export) = app.render_export.take() else { return };
    if matches!(export.destination, Destination::File(_)) && crate::native_dialogs::pending(app) {
        app.render_export = Some(export);
        return;
    }

    match export.result.try_recv() {
        Ok(Ok(frame)) => deliver(app, ctx, export.destination, frame),
        Ok(Err(message)) => app.toast(tr(message), true),
        Err(TryRecvError::Disconnected) => app.toast(tr("The render export stopped. Please try again."), true),
        Err(TryRecvError::Empty) => app.render_export = Some(export),
    }
}

fn deliver(app: &mut MaterialCraftApp, ctx: &egui::Context, destination: Destination, frame: FramePixels) {
    match destination {
        Destination::Clipboard => copy_pixels(app, ctx, frame),
        #[cfg(not(target_arch = "wasm32"))]
        Destination::File(name) => save_pixels(app, name, frame),
    }
}

/// Put the shown frame on the clipboard
pub(super) fn copy_render(app: &mut MaterialCraftApp, context: &egui::Context) {
    export(app, context, Destination::Clipboard);
}

fn copy_pixels(app: &mut MaterialCraftApp, context: &egui::Context, (width, height, pixels): FramePixels) {
    let image = egui::ColorImage::from_rgba_unmultiplied([width as usize, height as usize], &pixels);
    match ClipboardHandle::of(context).offer(&[ClipItem::Image(std::sync::Arc::new(image))]) {
        Ok(_) => app.toast(tr("Render copied to the clipboard"), false),
        Err(error) => {
            let reason = error.text().map_or_else(|| format!("{error:?}"), |text| tr(text.english).to_string());
            app.toast(trf("The render could not be copied: {reason}", &[("reason", &reason)]), true);
        }
    }
}

/// Ask where to save the shown frame: PNG (the default), OpenEXR or TGA, named after the package
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn save_render(app: &mut MaterialCraftApp, ctx: &egui::Context) {
    let name = render_file_name(&app.session.pkg.name);
    export(app, ctx, Destination::File(name));
}

#[cfg(not(target_arch = "wasm32"))]
fn save_pixels(app: &mut MaterialCraftApp, name: String, frame: FramePixels) {
    let dialog = craft_host::PickRequest::save("export").file_name(name).filter("PNG", &["png"]).filter("OpenEXR", &["exr"]).filter("TGA", &["tga"]);
    crate::native_dialogs::ask(app, dialog, crate::native_dialogs::Then::SaveRender(Box::new(frame)));
}

/// The Save Render dialog's default name: the package name, sanitized, with `-3d.png`
#[cfg(any(not(target_arch = "wasm32"), test))]
pub(crate) fn render_file_name(package: &str) -> String {
    format!("{}-3d.png", materialcraft_engine::formats::safe_file_name(package))
}

/// The browser has no file dialog for a render: the frame goes to the clipboard instead
#[cfg(target_arch = "wasm32")]
pub(super) fn save_render(app: &mut MaterialCraftApp, _: &egui::Context) {
    app.toast(tr("Saving a render needs the desktop app; copy it to the clipboard instead"), true);
}

/// Capture the displayed scene before any worker or file picker can outlive the current frame.
pub(super) fn request_mesh(app: &mut MaterialCraftApp, ctx: &egui::Context, command: &str) {
    #[cfg(not(target_arch = "wasm32"))]
    match MeshExport::defer(app, ctx, command, None, None) {
        Ok(true) => return,
        Err(message) => {
            app.toast(tr(message), true);
            return;
        }
        Ok(false) => {}
    }

    #[cfg(target_arch = "wasm32")]
    let _ = ctx;
    let snapshot = match command {
        #[cfg(not(target_arch = "wasm32"))]
        "view.3d.exportLayers" => displayed_layers(app),
        _ => displayed_mesh(app).map(materialcraft_engine::DisplaySnapshot::geometry),
    };

    match snapshot {
        Ok(snapshot) => deliver_mesh(app, command, super::frame::shown_label(app), snapshot),
        Err(message) => app.toast(tr(message), true),
    }
}

fn deliver_mesh(app: &mut MaterialCraftApp, command: &str, label: String, snapshot: materialcraft_engine::DisplaySnapshot) {
    if command == "view.3d.createResource" {
        if let Some(result) = app.run_with_display_snapshot(command, serde_json::json!({"name": label}), snapshot).0 {
            let created = result.get("name").and_then(|name| name.as_str()).unwrap_or_default();
            app.toast(format!("{} {created}", tr("Created 3D resource")), false);
        }

        return;
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        use crate::native_dialogs::Then;
        let name = format!("{}.obj", materialcraft_engine::formats::safe_file_name(&label));
        let dialog = craft_host::PickRequest::save("export").file_name(name).filter("Wavefront OBJ", &["obj"]);
        let then = match snapshot {
            materialcraft_engine::DisplaySnapshot::Geometry { mesh, .. } => Then::ExportGeometry(mesh),
            layers => Then::ExportLayers(layers),
        };

        crate::native_dialogs::ask(app, dialog, then);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn displayed_layers(app: &MaterialCraftApp) -> Result<materialcraft_engine::DisplaySnapshot, &'static str> {
    let mesh = displayed_mesh(app)?;
    let frame = app.view3d.shown_scene.as_ref().ok_or("The 3D view has not drawn a mesh yet")?;

    Ok(materialcraft_engine::DisplaySnapshot::Layers { mesh, materials: frame.view.materials.clone(), path: None })
}

pub(crate) fn displayed_mesh(app: &MaterialCraftApp) -> Result<std::sync::Arc<materialcraft_engine::geom::Mesh>, &'static str> {
    let frame = app.view3d.shown_scene.as_ref().ok_or("The 3D view has not drawn a mesh yet")?;

    // The window has already deferred any pending device reconstruction
    frame.scene.on_host().map(|scene| scene.mesh.clone()).ok_or("The displayed 3D mesh could not be read from the GPU")
}

/// Ask where to save the view's state
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn save_state(app: &mut MaterialCraftApp) {
    let extension = materialcraft_engine::VIEW_STATE_EXTENSION;
    let dialog = craft_host::PickRequest::save("export").file_name(format!("3d-view.{extension}")).filter(tr("3D view state"), &[extension]);
    crate::native_dialogs::ask(app, dialog, crate::native_dialogs::Then::SaveViewState);
}

/// Ask for a saved state to apply; `with_mesh` also switches to the mesh it was saved with
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn load_state(app: &mut MaterialCraftApp, with_mesh: bool) {
    let dialog = craft_host::PickRequest::open("import").filter(tr("3D view state"), &[materialcraft_engine::VIEW_STATE_EXTENSION]);
    crate::native_dialogs::ask(app, dialog, crate::native_dialogs::Then::LoadViewState { with_mesh });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn layered_exports_capture_the_shown_assignment_before_the_picker_opens() {
        use std::sync::Arc;

        use craft_host::{Picked, ScriptedFiles};
        use materialcraft_engine::geom::view::SceneMaterial;
        use serde_json::json;

        let directory = tempfile::tempdir().unwrap();
        let command_path = directory.path().join("command.obj");
        let picked_path = directory.path().join("picked.obj");
        let occupied = picked_path.with_extension("mtl");
        std::fs::write(&occupied, "newmtl Existing").unwrap();
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let files = Arc::new(ScriptedFiles::held());
        app.host = Arc::new(app.host.with_files(files.clone()));
        let scene = Arc::new(materialcraft_render::Scene::builtin("cube"));
        let mut view = app.session.view3d.clone();
        view.materials.push(SceneMaterial { name: "Varnish".into(), parts: scene.mesh.materials.clone(), ..Default::default() });
        app.view3d.shown_scene = Some(super::super::frame_scene::FrameScene { scene, view, label: "Cube".into() });
        let request = json!({"id": "view.3d.exportLayers", "params": {"path": command_path}});

        let result = crate::control::handle(&mut app, &egui::Context::default(), "command.run", &request);
        request_mesh(&mut app, &egui::Context::default(), "view.3d.exportLayers");
        app.view3d.shown_scene = None;
        files.answer(Picked::Saved { path: picked_path.clone(), file_type: None }).unwrap();
        crate::native_dialogs::poll(&mut app);

        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(std::fs::read_to_string(occupied).unwrap(), "newmtl Existing");
        for path in [command_path, picked_path] {
            let geometry = std::fs::read_to_string(&path).unwrap();
            let name = geometry.lines().find_map(|line| line.strip_prefix("mtllib ")).unwrap();
            let library = std::fs::read_to_string(directory.path().join(name)).unwrap();

            assert!(geometry.contains("usemtl Varnish"), "missing displayed material in the OBJ");
            assert!(library.contains("newmtl Varnish"), "{library}");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_deferred_save_keeps_the_requested_pixels_when_the_view_changes() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let ctx = egui::Context::default();
        let (send, result) = std::sync::mpsc::channel();
        app.render_export = Some(RenderExport { destination: Destination::File(render_file_name("clay")), result });
        poll_render(&mut app, &ctx);
        assert!(app.picks.is_empty());
        app.view3d.shown = Some((1, 1, std::sync::Arc::new(vec![255; 4])));
        let requested = (1, 1, std::sync::Arc::new(vec![0; 4]));
        send.send(Ok(requested.clone())).unwrap();
        poll_render(&mut app, &ctx);
        assert!(app.picks.values().any(|pick| matches!(pick, crate::native_dialogs::Then::SaveRender(frame) if **frame == requested)));
        assert!(app.render_export.is_none());
    }

    #[test]
    fn the_save_render_dialog_defaults_to_the_package_name_as_png() {
        assert_eq!(render_file_name("clay"), "clay-3d.png");
        assert_eq!(render_file_name("My/Studio: clay"), "Studio_ clay-3d.png");
        assert_eq!(render_file_name(""), "resource-3d.png");
    }
}

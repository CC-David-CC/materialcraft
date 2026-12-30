use std::sync::{Arc, Weak, mpsc};

use craft_automation::control::JobId;
use materialcraft_engine::DisplaySnapshot;
use serde_json::Value;

use crate::MaterialCraftApp;
use crate::agents::AgentScope;
use crate::i18n::tr;

/// A displayed mesh being reconstructed. Only the UI thread may open the picker or edit a package.
pub(crate) struct MeshExport {
    command: String,
    label: String,
    target: (u64, u64),
    job: Option<(JobId, Value)>,
    agent: Option<Weak<AgentScope>>,
    result: mpsc::Receiver<Option<DisplaySnapshot>>,
}

impl MeshExport {
    /// A ready mesh can follow the usual synchronous path. A pending one pins only the scene
    /// and the assignments needed by the requested format, independent of later frames.
    pub(crate) fn defer(
        app: &mut MaterialCraftApp,
        ctx: &egui::Context,
        command: &str,
        job: Option<(JobId, &Value)>,
        agent: Option<&Arc<AgentScope>>,
    ) -> Result<bool, &'static str> {
        if app.mesh_export.is_some() {
            return Err("The previous 3D mesh export is still in progress");
        }

        let Some(frame) = &app.view3d.shown_scene else { return Ok(false) };
        if !frame.scene.host_copy_pending() {
            return Ok(false);
        }

        let scene = frame.scene.clone();
        let layers = (command == "view.3d.exportLayers").then(|| frame.view.materials.clone());
        let (send, result) = mpsc::channel();
        let (wake, viewport) = (ctx.clone(), ctx.viewport_id());
        std::thread::Builder::new()
            .name("materialcraft-mesh-export".into())
            .spawn(move || {
                let snapshot = crate::cook::guard("mesh export", || {
                    Ok(scene.on_host().map(|host| match layers {
                        Some(materials) => DisplaySnapshot::Layers { mesh: host.mesh.clone(), materials, path: None },
                        None => DisplaySnapshot::geometry(host.mesh.clone()),
                    }))
                })
                .ok()
                .flatten();
                drop(scene);
                let _ = send.send(snapshot);
                wake.request_repaint_of(viewport);
            })
            .map_err(|_| "The 3D mesh export could not start. Please try again.")?;

        app.mesh_export = Some(Self {
            command: command.to_owned(),
            label: frame.label.clone(),
            target: (app.session.document_id, app.session.package_generation()),
            job: job.map(|(id, params)| (id, params.clone())),
            agent: agent.map(Arc::downgrade),
            result,
        });
        Ok(true)
    }

    /// Poll before dispatching new requests, even when the viewport is hidden.
    pub(crate) fn poll(app: &mut MaterialCraftApp, ctx: &egui::Context) {
        let Some(export) = &app.mesh_export else { return };
        let create = export.command == "view.3d.createResource";
        if export.job.is_none() && !create && crate::native_dialogs::pending(app) {
            return;
        }

        let result = match export.result.try_recv() {
            Ok(snapshot) => snapshot.ok_or("The displayed 3D mesh could not be read from the GPU"),
            Err(mpsc::TryRecvError::Disconnected) => Err("The 3D mesh export stopped. Please try again."),
            Err(mpsc::TryRecvError::Empty) => return,
        };
        let Some(export) = app.mesh_export.take() else { return };

        // Reload can replace the package without changing its document id
        let result = if create && export.target != (app.session.document_id, app.session.package_generation()) {
            Err("The open package changed before the 3D resource could be created")
        } else {
            result
        };

        if let Some((job, params)) = export.job {
            let agent = export.agent.is_some();
            let result =
                if agent && (export.agent.and_then(|scope| scope.upgrade()).is_none() || !app.agents.as_ref().is_some_and(crate::agents::Agents::allowed)) {
                    Err("Agent access changed before the mesh was ready")
                } else {
                    result
                };

            app.agent_request = agent;
            let reply = match result {
                Ok(snapshot) => crate::control::run_displayed(app, ctx, &export.command, &params, snapshot),
                Err(message) => serde_json::json!({"ok": false, "error": message}),
            };
            app.agent_request = false;

            let channel = if agent { app.agents.as_mut().and_then(crate::agents::Agents::channel_mut) } else { app.control.as_mut() };
            if let Some(channel) = channel {
                channel.job_finished(job, &reply);
            }
        } else {
            match result {
                Ok(snapshot) => super::deliver_mesh(app, &export.command, export.label, snapshot),
                Err(message) => app.toast(tr(message), true),
            }
        }
    }
}

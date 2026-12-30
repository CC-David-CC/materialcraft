//! One last desktop recovery write when the device that owns the window is lost.
//! Compute devices have their own retry policy and never signal this path.

use crate::MaterialCraftApp;
use eframe::egui_wgpu::RenderState;
use eframe::wgpu::DeviceLostReason;
use materialcraft_render::DeviceHealth;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(crate) struct DisplayLossRecovery {
    lost: Arc<AtomicBool>,
    destination: Option<(PathBuf, PathBuf)>,
    notify: Option<Box<dyn FnOnce(String)>>,
}

impl DisplayLossRecovery {
    pub(crate) fn watch(&mut self, display: &RenderState, ctx: &egui::Context, health: Option<DeviceHealth>) {
        // A timer job finishing after recovery can still prune its own versions
        let run = std::hash::BuildHasher::hash_one(&std::hash::RandomState::new(), ());
        let root = crate::user_dir("autosave");
        self.destination = Some((root.clone(), root.join(format!("gpu-loss-{run:016x}"))));

        // The render state and presentation workers share the device's single callback
        display.set_device_lost_callback(self.listener(ctx.clone(), health));
    }

    fn listener(&self, ctx: egui::Context, health: Option<DeviceHealth>) -> impl Fn(DeviceLostReason, String) + Send + 'static {
        let lost = Arc::clone(&self.lost);
        move |reason, message| {
            if let Some(health) = &health {
                health.record_device_loss(format!("{reason:?}: {message}"));
            }

            // Leave session and disk work to the UI thread even if loss arrives during submission
            if reason != DeviceLostReason::Destroyed && !lost.swap(true, Ordering::Relaxed) {
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
        }
    }
}

impl MaterialCraftApp {
    /// Run the native app with display-loss recovery during shutdown or unwinding.
    pub fn with_display_loss_recovery(mut self, notify: impl FnOnce(String) + 'static) -> impl eframe::App {
        self.display_loss.notify = Some(Box::new(notify));
        crate::display_recovery_app::DisplayRecoveryApp::new(self)
    }

    /// Stop accepting edits as soon as the loss is visible. Logic, paint and shutdown can
    /// all see the same fault, but only the first caller owns the recovery directory.
    pub(crate) fn recover_display_loss(&mut self) -> bool {
        if !self.display_loss.lost.load(Ordering::Relaxed) {
            return false;
        }

        let Some((recovery, root)) = self.display_loss.destination.take() else { return true };
        crate::cook::cancel(self);
        if !std::thread::panicking() {
            crate::edit_commit::flush_pending_text(self);
        }

        let mut saved = 0;
        let mut failed = 0;
        for (id, package, _, modified) in self.session.open_packages() {
            if !modified {
                continue;
            }

            const RECOVERY_VERSIONS: u32 = 1;
            let destination = root.join(format!("document-{id}"));
            match crate::autosave_versions::save(&recovery, &destination, package, RECOVERY_VERSIONS) {
                Ok(()) => saved += 1,
                Err(error) => {
                    failed += 1;
                    log::error!("Display recovery write failed ({})", error.kind());
                }
            }
        }

        log::error!("Display device lost. Recovery copies saved {saved}, failed {failed}");
        if !std::thread::panicking()
            && let Some(notify) = self.display_loss.notify.take()
        {
            use crate::i18n::{tr, trf};
            let mut message = tr("MaterialCraft lost its graphics device and will close.").to_owned();
            if saved > 0 {
                message.push_str("\n\n");
                message.push_str(&trf("Open the recovered .mcraft files in the subfolders of {folder}", &[("folder", &root.display())]));
            } else if failed > 0 {
                message.push_str("\n\n");
                message.push_str(&trf("MaterialCraft tried to save recovery copies in {folder}.", &[("folder", &root.display())]));
            }
            if failed > 0 {
                message.push_str("\n\n");
                message.push_str(&trf("Recovery failed for {count} modified package(s).", &[("count", &failed)]));
            }
            notify(message);
        }

        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::UiState;
    use materialcraft_engine::{execute, sample_session};
    use serde_json::json;
    use std::path::Path;

    fn open_modified_package(app: &mut MaterialCraftApp, name: &str) -> u64 {
        execute(&mut app.session, "file.new", &json!({"newPackage":true, "name":name, "template":"empty", "size":64})).unwrap();
        app.session.modified = true;
        app.session.document_id
    }

    fn recovered_graph_name(root: &Path, id: u64) -> String {
        let file = std::fs::read(root.join(format!("document-{id}/1.mcraft"))).unwrap();
        materialcraft_engine::formats::project::read(&file, "autosave.mcraft").unwrap().pkg.graphs[0].name.clone()
    }

    #[test]
    fn watching_display_preserves_renderer_loss_tracking_without_recovering_on_destroy() {
        use eframe::egui_wgpu::{WgpuSetupCreateNew, wgpu};

        let mut setup = WgpuSetupCreateNew::without_display_handle();
        setup.instance_descriptor.backends = wgpu::Backends::NOOP;
        setup.instance_descriptor.backend_options.noop = wgpu::NoopBackendOptions::enabled();
        let display = egui_kittest::wgpu::create_render_state(setup.into(), Default::default());
        let mut app = MaterialCraftApp::headless(sample_session(), UiState::default());
        let health = DeviceHealth::new();
        app.display_loss.watch(&display, &egui::Context::default(), Some(health.clone()));
        let signal = Arc::downgrade(&app.display_loss.lost);

        display.device.destroy();
        let _ = display.device.poll(wgpu::PollType::Poll);

        assert!(display.is_device_lost(), "the painter must know when its device was lost");
        assert!(health.device_lost(), "presentation workers must know when their device was lost");
        assert!(!app.recover_display_loss());
        drop(app);
        assert!(signal.upgrade().is_none(), "the callback must release its recovery state after dispatch");
    }

    #[test]
    fn loss_saves_all_dirty_packages_once_even_with_the_timer_off() {
        let root = tempfile::tempdir().unwrap();
        let mut app = MaterialCraftApp::headless(sample_session(), UiState::default());
        app.display_loss.destination = Some((root.path().to_owned(), root.path().to_owned()));
        app.ui.prefs.autosave_minutes = 0;
        let clean = app.session.document_id;
        app.session.modified = false;
        let first = open_modified_package(&mut app, "First");
        let original = root.path().join("original.mcraft");
        std::fs::write(&original, b"unchanged").unwrap();
        app.session.path = Some(original.to_string_lossy().into_owned());
        let second = open_modified_package(&mut app, "Second");
        let ctx = egui::Context::default();
        let signal = app.display_loss.listener(ctx.clone(), None);

        signal(DeviceLostReason::Destroyed, String::new());
        assert!(!app.recover_display_loss());

        signal(DeviceLostReason::Unknown, String::new());
        let mut raw = egui::RawInput::default();
        eframe::App::raw_input_hook(&mut app, &ctx, &mut raw);
        let output = ctx.run_logic(&raw, |ctx| eframe::App::logic(&mut app, ctx, &mut eframe::Frame::_new_kittest()));

        assert!(raw.viewport().close_requested());
        assert!(output.viewport_commands.values().all(|commands| !commands.contains(&egui::ViewportCommand::CancelClose)));
        assert_eq!(recovered_graph_name(root.path(), first), "First");
        assert_eq!(recovered_graph_name(root.path(), second), "Second");
        assert!(!root.path().join(format!("document-{clean}")).exists());
        assert_eq!(std::fs::read(original).unwrap(), b"unchanged");

        app.session.pkg.graphs[0].name = "Later".into();
        eframe::App::on_exit(&mut app);

        assert_eq!(recovered_graph_name(root.path(), second), "Second");
    }

    #[test]
    fn exit_recovers_a_clean_package_with_an_uncommitted_graph_edit() {
        use craft_behavior::value::{EditEvent, EditEvents, GestureId, Mixed};
        use materialcraft_engine::{Session, core::Graph, core::Package, file_cmds};

        let root = tempfile::tempdir().unwrap();
        let mut package = Package::new("Draft");
        package.graphs.extend([Graph::new("Base"), Graph::new("Detail")]);
        let mut app = MaterialCraftApp::headless(Session::new(package), UiState::default());
        app.display_loss.destination = Some((root.path().to_owned(), root.path().to_owned()));
        let document = app.session.document_id;
        let signal = app.display_loss.listener(egui::Context::default(), None);

        let typed = "Last change before shutdown";
        let gesture = GestureId::new(1);
        let mut edits = EditEvents::new();
        edits.push(EditEvent::begin(gesture, Mixed::Same(String::new()), "Description".into(), None));
        edits.push(EditEvent::update(gesture, typed.to_owned()));
        crate::edit_commit::commit_only(&mut app, &edits, "graph.attributes", |text| json!({"document": document, "graph": 1, "description": text}));
        assert!(!app.session.modified);

        let mut desktop = app.with_display_loss_recovery(|_| {});
        signal(DeviceLostReason::Unknown, String::new());
        eframe::App::on_exit(&mut desktop);

        let mut reopened = materialcraft_engine::new_session();
        let copy = root.path().join(format!("document-{document}/1.mcraft"));
        file_cmds::open_file(&mut reopened, copy.to_str().unwrap()).unwrap();

        assert!(reopened.pkg.graph_by_name("Base").is_some());
        assert_eq!(reopened.pkg.graph_by_name("Detail").unwrap().1.attributes.description, typed);
    }

    #[test]
    fn losing_the_last_frame_still_recovers_other_packages_after_a_write_failure() {
        let root = tempfile::tempdir().unwrap();
        let mut app = MaterialCraftApp::headless(sample_session(), UiState::default());
        app.display_loss.destination = Some((root.path().to_owned(), root.path().to_owned()));
        app.session.modified = true;
        std::fs::write(root.path().join(format!("document-{}", app.session.document_id)), b"occupied").unwrap();
        let second = open_modified_package(&mut app, "Survivor");
        let (send, receive) = std::sync::mpsc::channel();
        let health = DeviceHealth::new();
        let signal = app.display_loss.listener(egui::Context::default(), Some(health.clone()));
        let desktop = app.with_display_loss_recovery(move |message| send.send(message).unwrap());

        signal(DeviceLostReason::Unknown, "test display loss".into());
        drop(desktop);

        assert!(health.device_lost());
        assert_eq!(recovered_graph_name(root.path(), second), "Survivor");
        let message = receive.try_recv().unwrap();
        assert!(message.contains(&root.path().display().to_string()));
        assert!(message.contains(&crate::i18n::trf("Recovery failed for {count} modified package(s).", &[("count", &1)])));
    }

    #[test]
    fn total_write_failure_reports_the_attempted_recovery_folder() {
        use crate::i18n::trf;

        let root = tempfile::tempdir().unwrap();
        let destination = root.path().join("recovery");
        std::fs::write(&destination, b"occupied").unwrap();

        // Initialize the app so shutdown passes real save errors to the notification
        let mut app = MaterialCraftApp::headless(sample_session(), UiState::default());
        app.session.modified = true;
        app.display_loss.destination = Some((root.path().to_owned(), destination.clone()));
        let (send, receive) = std::sync::mpsc::channel();
        let signal = app.display_loss.listener(egui::Context::default(), None);
        let mut desktop = app.with_display_loss_recovery(move |message| send.send(message).unwrap());

        signal(DeviceLostReason::Unknown, String::new());
        eframe::App::on_exit(&mut desktop);

        let message = receive.try_recv().unwrap();
        assert!(message.contains(&destination.display().to_string()), "the failure message must name the attempted folder");
        assert!(message.contains(&trf("Recovery failed for {count} modified package(s).", &[("count", &1)])));
        assert!(!message.contains(&trf("Open the recovered .mcraft files in the subfolders of {folder}", &[("folder", &destination.display())])));
    }
}

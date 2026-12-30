use crate::MaterialCraftApp;

pub(crate) struct DisplayRecoveryApp {
    app: MaterialCraftApp,
}

impl DisplayRecoveryApp {
    pub(crate) fn new(app: MaterialCraftApp) -> Self {
        Self { app }
    }
}

impl eframe::App for DisplayRecoveryApp {
    fn auto_save_interval(&self) -> std::time::Duration {
        self.app.auto_save_interval()
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.app.save(storage);
    }

    fn on_exit(&mut self) {
        self.app.on_exit();
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.app.raw_input_hook(ctx, raw);

        // Let AppKit terminate before a root close drops the window on a Touch Bar Mac
        #[cfg(target_os = "macos")]
        if raw.viewport_id == egui::ViewportId::ROOT && self.app.recover_display_loss() && craft_quit::quit() {
            raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.retain(|event| *event != egui::ViewportEvent::Close);
        }
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.app.logic(ctx, frame);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(ui, frame);
    }
}

impl Drop for DisplayRecoveryApp {
    fn drop(&mut self) {
        // A drawing error can unwind before eframe calls on_exit
        self.app.recover_display_loss();
    }
}

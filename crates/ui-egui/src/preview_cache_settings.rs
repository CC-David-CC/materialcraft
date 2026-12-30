//! Shared limits for existing workers and one background maintenance job at a time.

#[path = "preview_cache/preview_cache_limits.rs"]
mod limits;
#[path = "preview_cache/preview_cache_maintenance.rs"]
mod maintenance;
#[path = "preview_cache/preview_cache_settings.rs"]
mod settings;
#[path = "preview_cache/preview_cache_state.rs"]
mod state;

pub(super) use limits::PreviewCacheLimits;
pub(super) use maintenance::PreviewCacheMaintenance;
pub(super) use settings::PreviewCacheSettings;
pub(super) use state::PreviewCacheState;

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_engine::LibraryCachePrefs;

    #[test]
    fn visible_templates_resume_on_the_frame_that_finishes_a_clear() {
        use craft_ui::primitives::{Priority, ThumbRequest, ThumbnailOptions, Thumbnails};
        use craft_ui::shell::ThumbKey;
        use std::sync::Arc;

        let context = egui::Context::default();
        let jobs = Arc::new(craft_host::ManualJobs::new());
        let store = Thumbnails::in_context(&context, super::super::TEMPLATE_STORE, ThumbnailOptions::new().lanes(1).jobs(jobs.clone()));
        let mut thumbs = super::super::Thumbs::default();
        thumbs.enable_persistence(Default::default());
        thumbs.configure_cache(&context, Default::default(), 1);

        let maintenance = thumbs.persistence.as_mut().unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        maintenance.active = Some((maintenance.settings.get(), receiver));
        let request = ThumbRequest::exact(16.0, 1.0);
        let key = ThumbKey::Template("empty".into());

        let mut draw = || {
            let mut frame = context.run_ui(Default::default(), |ui| {
                assert!(thumbs.frame(ui.ctx(), false).is_none());
                let _ = store.state(ui.ctx(), &thumbs.template_source(), &key, &request, Priority::VISIBLE);
            });
            frame.textures_delta.clear();
        };

        draw();
        assert!(store.waited(&context, &key).is_none(), "the clear is still pending");

        sender.send(Ok(true)).unwrap();
        draw();

        assert!(store.waited(&context, &key).is_some(), "the completion frame should queue the visible template");
        store.shutdown(std::time::Duration::ZERO);
        jobs.run_all();
    }

    #[test]
    fn an_old_cleanup_cannot_finish_a_new_clear_request() {
        let settings = PreviewCacheSettings::new(LibraryCachePrefs::default());
        settings.update(settings.get().limits, true);
        let old = settings.get();
        settings.update(LibraryCachePrefs { disk_mib: 128, max_previews: 8192 }.into(), true);
        settings.finish(old, false);

        assert!(settings.get().clear_pending);

        let latest = settings.get();
        settings.finish(latest, true);

        assert!(!settings.get().clear_pending, "failed cleanup must allow rendering to resume");
        assert!(settings.get().disabled, "failed cleanup must bypass old files");
    }
}

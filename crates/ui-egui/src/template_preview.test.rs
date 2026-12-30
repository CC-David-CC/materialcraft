use super::*;

use std::sync::Arc;

use craft_ui::primitives::{Priority, TextureState, ThumbnailOptions, Thumbnails};

use super::super::{TEMPLATE_STORE, TemplateSource, Thumbs};

fn template_frame(ctx: &egui::Context, draw: impl FnMut(&mut egui::Ui)) {
    let mut frame = ctx.run_ui(Default::default(), draw);
    frame.textures_delta.clear();
}

#[test]
fn bundled_cards_are_ready_during_foreground_cooks() {
    let context = egui::Context::default();
    let mut thumbs = Thumbs::default();
    let _ = thumbs.frame(&context, true);
    let request = ThumbRequest::exact(70.0, 1.0);
    let picture = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(70.0));
    let source = thumbs.template_source();
    template_frame(&context, |ui| {
        let env = craft_ui::runtime::env::Env::of(ui);
        let cx = craft_ui::primitives::ContentPainterCx::new(ui.painter().clone(), &env, craft_ui::style::Ink::OnPanel);
        for card in crate::template_card::cards() {
            let key = ThumbKey::Template(card.id.to_owned());

            assert!(
                matches!(thumbs.bundled_templates(ui.ctx()).state(ui.ctx(), &source, &key, &request, Priority::VISIBLE), TextureState::Ready(_)),
                "{} missing on Home",
                card.id
            );
            assert!(thumbs.paint_template(&cx, picture, card.id), "{} deferred its first paint", card.id);
        }
    });
    assert!(source.studio.get().is_none(), "using the bundled cards must not cook a graph");
    thumbs.configure_cache(&context, Default::default(), 1);
    assert_eq!(thumbs.bundled_templates(&context).cache().statistics(&context).entries, 0);
}

#[test]
fn clearing_previews_discards_finished_and_queued_template_pictures() {
    let context = egui::Context::default();
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let store = Thumbnails::in_context(&context, TEMPLATE_STORE, ThumbnailOptions::new().lanes(1).jobs(jobs.clone()));
    let mut thumbs = Thumbs::default();
    let source = thumbs.template_source();
    let studio = Arc::downgrade(&source.studio);
    let request = ThumbRequest::exact(16.0, 1.0);
    let keys = ["empty", "pbr"].map(|id| ThumbKey::Template(id.to_owned()));

    template_frame(&context, |ui| {
        for key in &keys {
            assert!(matches!(store.state(ui.ctx(), &source, key, &request, Priority::VISIBLE), TextureState::Loading { .. }));
        }
    });
    drop(source);
    assert!(jobs.run_next(), "finish one thumbnail before Clear");
    assert!(studio.upgrade().is_some_and(|studio| studio.get().is_some()), "the queued card should share the studio");

    thumbs.configure_cache(&context, Default::default(), 1);
    store.hold(true);
    jobs.run_all();

    assert!(studio.upgrade().is_none(), "Clear should release the abandoned studio");
    template_frame(&context, |ui| {
        let source = thumbs.template_source();
        for key in &keys {
            let state = store.state(ui.ctx(), &source, key, &request, Priority::VISIBLE);
            assert!(matches!(state, TextureState::Loading { stand_in: None, waited: None, .. }), "old template work survived Clear");
        }
    });
    assert_eq!(store.cache().statistics(&context).entries, 0);

    store.hold(false);
    let source = thumbs.template_source();
    let replacement = Arc::downgrade(&source.studio);
    template_frame(&context, |ui| {
        for key in &keys {
            assert!(matches!(store.state(ui.ctx(), &source, key, &request, Priority::VISIBLE), TextureState::Loading { .. }));
        }
    });
    drop(source);
    jobs.run_all();

    assert!(replacement.upgrade().is_none(), "finished pictures should not retain the studio");
    template_frame(&context, |ui| {
        let source = thumbs.template_source();
        for key in &keys {
            assert!(matches!(store.state(ui.ctx(), &source, key, &request, Priority::VISIBLE), TextureState::Ready(_)));
        }
    });
}

#[test]
fn suspended_graph_edits_do_not_hold_template_previews() {
    let context = egui::Context::default();
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let store = Thumbnails::in_context(&context, TEMPLATE_STORE, ThumbnailOptions::new().lanes(1).jobs(jobs.clone()));
    let mut app = crate::MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    app.cooker.suspended = true;
    app.session.dirty = true;
    let request = ThumbRequest::exact(16.0, 1.0);
    let key = ThumbKey::Template("empty".into());

    template_frame(&context, |ui| {
        app.step(ui.ctx());
        let _ = store.state(ui.ctx(), &app.thumbs.template_source(), &key, &request, Priority::VISIBLE);
    });

    assert!(app.session.dirty && !app.cooker.running(), "the foreground graph should remain suspended");
    assert!(store.waited(&context, &key).is_some(), "the visible template should have a queued preview");
    jobs.run_all();
}

#[test]
fn unchanged_template_skips_the_cook_after_reopening_and_changed_graph_renders_again() {
    let dir = tempfile::tempdir().unwrap();
    let open = || Some(PreviewDiskCache::open(dir.path().to_owned(), PreviewCacheSettings::new(Default::default())));
    let template = || materialcraft_engine::samples::template_package("atomics", "t", TEMPLATE_COOK_LOG2_SIDE).unwrap();
    let source = TemplatePreview::default();
    let cancel = Cancel::new();

    let first = template_pixels(open(), template(), 8, &cancel, |package| source.render_template(package, 8, &cancel)).unwrap();

    let warm = template_pixels(open(), template(), 8, &cancel, |_| panic!("unexpected warm render")).unwrap();
    assert_eq!(warm, first);

    let key = ThumbKey::Template("atomics".into());
    let ThumbRender::Later(render) = TemplateSource.render(&key, &ThumbRequest::exact(8.0, 1.0)) else {
        panic!("missing standalone template render");
    };

    let LoadedPicture::Image(standalone) = render(&cancel).unwrap() else { panic!("missing standalone image") };
    assert_eq!(standalone, ColorImage::from_rgba_unmultiplied([8, 8], &warm));

    let mut changed = template();
    changed.graphs[0].seed += 1;
    let replacement: Vec<u8> = first.iter().map(|byte| !byte).collect();

    let updated = template_pixels(open(), changed, 8, &cancel, |_| Some(replacement.clone())).unwrap();

    assert_eq!(updated, replacement);
    let mut changed_helper = template();
    Arc::make_mut(changed_helper.dependencies.values_mut().next().unwrap()).graphs[0].seed += 1;
    let updated = template_pixels(open(), changed_helper, 8, &cancel, |_| Some(replacement.clone())).unwrap();
    assert_eq!(updated, replacement, "a helper edit invalidates the preview even if the root did not change");
    assert_eq!(template_pixels(open(), template(), 8, &cancel, |_| panic!("unchanged entry lost")), Some(first));
}

#[test]
fn studio_thumbnail_ignores_entries_cached_before_the_lighting_update() {
    use sha2::{Digest, Sha256};

    let dir = tempfile::tempdir().unwrap();
    let open = || PreviewDiskCache::open(dir.path().to_owned(), PreviewCacheSettings::new(Default::default()));
    let package = materialcraft_engine::samples::template_package("atomics", "t", TEMPLATE_COOK_LOG2_SIDE).unwrap();
    let cancel = Cancel::new();
    let side = 8;
    let old_pixels = vec![127; (side * side * 4) as usize];
    let current_pixels = vec![64; old_pixels.len()];
    let mut old_key = Sha256::new();
    old_key.update(b"materialcraft-template-studio-sphere-v1");
    materialcraft_engine::eval::write_graph_cook_content(&package.graphs[0], &mut old_key).unwrap();
    open().get_or_render(old_key.finalize().into(), side, &cancel, || Some(old_pixels.clone())).unwrap();

    let result = template_pixels(Some(open()), package, side, &cancel, |_| Some(current_pixels.clone()));

    assert_eq!(result, Some(current_pixels));
}

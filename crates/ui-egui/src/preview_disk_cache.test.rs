use super::super::{LibrarySource, LibraryThumb};
use super::*;
use craft_ui::primitives::{Revision, ThumbRender, ThumbRequest, ThumbSource};
use std::cell::Cell;

const SIDE: u32 = 8;

// Keep subprocess launches separate from nonblocking lock tests
static TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn cache(root: &Path) -> PreviewDiskCache {
    PreviewDiskCache::open(root.to_owned(), PreviewCacheSettings::new(Default::default()))
}

fn pixels() -> Vec<u8> {
    (0..SIDE * SIDE * 4).map(|i| i as u8).collect()
}

struct CountedSource<'a>(LibrarySource, &'a Cell<usize>);

impl ThumbSource<LibraryThumb> for CountedSource<'_> {
    fn revision(&self, key: &LibraryThumb, request: &ThumbRequest) -> Revision {
        self.0.revision(key, request)
    }

    fn render(&self, key: &LibraryThumb, request: &ThumbRequest) -> ThumbRender {
        self.1.set(self.1.get() + 1);
        self.0.render(key, request)
    }
}

#[test]
fn previews_survive_process_restarts_without_rendering() {
    let _serial = TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    const CHILD: &str = "MATERIALCRAFT_TEST_DISK_PREVIEW";
    if let Some(root) = std::env::var_os(CHILD) {
        let cache = cache(Path::new(&root));
        let actual = cache.get_or_render([2; 32], SIDE, &Cancel::new(), || {
            assert_eq!(std::env::var("MATERIALCRAFT_TEST_DISK_PHASE").unwrap(), "cold", "warm launch must not cook");

            Some(pixels())
        });

        assert_eq!(actual, Some(pixels()));

        return;
    }

    let root = tempfile::tempdir().unwrap();
    for phase in ["cold", "warm"] {
        let start = std::time::Instant::now();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "thumbs::preview_disk_cache::tests::previews_survive_process_restarts_without_rendering", "--nocapture"])
            .env(CHILD, root.path())
            .env("MATERIALCRAFT_TEST_DISK_PHASE", phase)
            .status()
            .unwrap();

        assert!(status.success());

        eprintln!("{phase} preview subprocess: {:?}", start.elapsed());
    }
}

#[test]
#[ignore = "renders bundled library graphs and measures cold/warm subprocesses"]
fn real_library_previews_survive_relaunch() {
    let _serial = TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    const CHILD: &str = "MATERIALCRAFT_TEST_REAL_PREVIEWS";
    if let Some(root) = std::env::var_os(CHILD) {
        let library = materialcraft_engine::NodeLibrary::shared();
        let phase = std::env::var("MATERIALCRAFT_TEST_DISK_PHASE").unwrap();
        let cache = PreviewDiskCache::open(PathBuf::from(root), PreviewCacheSettings::new(Default::default()));
        let cancel = Cancel::new();

        for (package, graph) in
            [("sbs://blur_hq.sbs", "blur_hq"), ("sbs://noise_clouds_3_v2.sbs", "clouds_3"), ("sbs://materials/pbr/bricks_001.sbs", "bricks_001")]
        {
            let started = std::time::Instant::now();
            let key = library.preview_fingerprint(package, graph, cancel.flag()).unwrap();
            let image = cache.get_or_render(key, 72, &cancel, || {
                assert_eq!(phase, "cold", "warm launch must load {graph} without cooking");

                materialcraft_engine::NodeLibrary::preview_cancellable(&library, package, graph, 72, cancel.flag())
                    .map(|image| crate::graph_pixels::rgba8(&image.resize(72, 72, true), true))
            });

            assert_eq!(image.unwrap().len(), 72 * 72 * 4);

            eprintln!("{phase} {graph}: {:?}", started.elapsed());
        }

        return;
    }

    let root = tempfile::tempdir().unwrap();
    for phase in ["cold", "warm"] {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "thumbs::preview_disk_cache::tests::real_library_previews_survive_relaunch", "--ignored", "--nocapture"])
            .env(CHILD, root.path())
            .env("MATERIALCRAFT_TEST_DISK_PHASE", phase)
            .status()
            .unwrap();

        assert!(status.success());
    }
}

#[test]
fn keys_separate_sources_sizes_and_renderer_revisions() {
    let _serial = TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = tempfile::tempdir().unwrap();
    let mut cache = cache(root.path());
    let original = cache.path([1; 32], SIDE);

    assert_ne!(original, cache.path([2; 32], SIDE));
    assert_ne!(original, cache.path([1; 32], SIDE + 1));

    cache.renderer_revision += 1;

    assert_ne!(original, cache.path([1; 32], SIDE));
}

#[test]
fn cancelled_failed_and_invalid_previews_never_persist() {
    let _serial = TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = tempfile::tempdir().unwrap();
    let cache = cache(root.path());
    let cancelled = Cancel::new();
    cancelled.cancel();

    assert!(cache.get_or_render([1; 32], SIDE, &cancelled, || panic!("cancelled cook ran")).is_none());

    let cancel = Cancel::new();

    assert!(cache.get_or_render([1; 32], SIDE, &cancel, || None).is_none());
    assert!(
        cache
            .get_or_render([1; 32], SIDE, &cancel, || {
                cancel.cancel();
                Some(pixels())
            })
            .is_none()
    );

    cache.write(&cache.path([2; 32], SIDE), SIDE, &[1]).unwrap();

    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
}

#[test]
fn corrupt_oversized_and_wrong_size_files_are_misses_and_repaired() {
    let _serial = TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = tempfile::tempdir().unwrap();
    let cache = cache(root.path());
    let path = cache.path([1; 32], SIDE);
    for bytes in [b"broken PNG".to_vec(), vec![0; MAX_FILE_BYTES as usize + 1]] {
        fs::write(&path, bytes).unwrap();

        assert!(cache.read(&path, SIDE).is_none());
        assert_eq!(cache.get_or_render([1; 32], SIDE, &Cancel::new(), || Some(pixels())), Some(pixels()));
        assert_eq!(cache.read(&path, SIDE), Some(pixels()));
        assert!(cache.read(&path, SIDE + 1).is_none());
    }

    let bytes = fs::read(&path).unwrap();
    fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();

    assert!(cache.read(&path, SIDE).is_none());
}

#[test]
fn rereading_an_old_tile_protects_it_from_the_next_eviction() {
    let _serial = TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = tempfile::tempdir().unwrap();
    let cache = cache(root.path());
    let [hot, cold, new] = [1, 2, 3].map(|id| cache.path([id; 32], SIDE));
    cache.settings.update(PreviewCacheLimits { budget_bytes: MAX_FILE_BYTES * 2, max_entries: 2 }, false);
    for (path, hours) in [(&hot, 3), (&cold, 2)] {
        cache.write(path, SIDE, &pixels()).unwrap();
        let age = SystemTime::now() - Duration::from_secs(hours * FILE_TOUCH_INTERVAL_SECS);
        File::options().write(true).open(path).unwrap().set_modified(age).unwrap();
    }
    #[cfg(windows)]
    let reader = {
        use std::os::windows::fs::OpenOptionsExt;
        File::options().read(true).share_mode(1).open(&hot).unwrap()
    };
    assert_eq!(cache.read(&hot, SIDE), Some(pixels()));
    #[cfg(windows)]
    drop(reader);
    cache.write(&new, SIDE, &pixels()).unwrap();
    assert!(hot.exists() && new.exists());
    assert!(!cold.exists());
}

#[test]
fn cache_budget_evicts_old_files_and_preserves_unrelated_files() {
    let _serial = TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = tempfile::tempdir().unwrap();
    let cache = cache(root.path());
    let old = cache.path([1; 32], SIDE);
    cache.write(&old, SIDE, &pixels()).unwrap();
    let file_bytes = fs::metadata(&old).unwrap().len();
    cache.settings.update(PreviewCacheLimits { budget_bytes: file_bytes * 2, max_entries: 4096 }, false);
    File::options().write(true).open(&old).unwrap().set_modified(SystemTime::UNIX_EPOCH).unwrap();
    fs::write(root.path().join("my-image.png"), b"unrelated").unwrap();
    let leftover = root.path().join(craft_atomic::temp_name(old.file_name().unwrap().to_str().unwrap()));
    fs::write(&leftover, b"interrupted write").unwrap();
    fs::write(root.path().join("unrelated.craft_tmp"), b"keep").unwrap();
    cache.write(&cache.path([2; 32], SIDE), SIDE, &pixels()).unwrap();

    assert!(!leftover.exists());
    assert!(root.path().join("unrelated.craft_tmp").exists());

    cache.write(&cache.path([3; 32], SIDE), SIDE, &pixels()).unwrap();

    assert!(!old.exists());
    assert_eq!(fs::read(root.path().join("my-image.png")).unwrap(), b"unrelated");

    let total: u64 =
        fs::read_dir(root.path()).unwrap().flatten().filter(|f| cache_name(&f.file_name().to_string_lossy())).map(|f| f.metadata().unwrap().len()).sum();

    assert!(total <= cache.settings.get().limits.budget_bytes);

    cache.settings.update(PreviewCacheLimits { budget_bytes: 64 * 1024 * 1024, max_entries: 1 }, false);
    cache.write(&cache.path([4; 32], SIDE), SIDE, &pixels()).unwrap();
    let count = fs::read_dir(root.path()).unwrap().flatten().filter(|file| cache_name(&file.file_name().to_string_lossy())).count();

    assert_eq!(count, 1, "the entry limit also applies when there is space left");

    cache.settings.update(PreviewCacheLimits { budget_bytes: file_bytes - 1, max_entries: 1 }, false);
    let oversized = cache.path([5; 32], SIDE);
    cache.write(&oversized, SIDE, &pixels()).unwrap();

    assert!(!oversized.exists());
}

#[test]
fn encoded_preview_keeps_legacy_bytes_and_budget_boundary() {
    let _serial = TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = tempfile::tempdir().unwrap();
    let cache = cache(root.path());
    let side = MAX_SIDE;
    let pixels: Vec<u8> = (0..side * side * 4).map(|i| (i * 17 + i / 31) as u8).collect();
    let mut legacy = Vec::new();
    image::ImageEncoder::write_image(image::codecs::png::PngEncoder::new(&mut legacy), &pixels, side, side, image::ExtendedColorType::Rgba8).unwrap();
    let bytes = legacy.len() as u64;
    let path = cache.path([1; 32], side);

    cache.settings.update(PreviewCacheLimits { budget_bytes: bytes - 1, max_entries: 1 }, false);
    cache.write(&path, side, &pixels).unwrap();
    assert!(!path.exists());

    cache.settings.update(PreviewCacheLimits { budget_bytes: bytes, max_entries: 1 }, false);
    cache.write(&path, side, &pixels).unwrap();
    assert_eq!(fs::read(&path).unwrap(), legacy);
    assert_eq!(cache.read(&path, side), Some(pixels));
}

#[test]
fn unavailable_or_busy_cache_still_returns_rendered_pixels() {
    let _serial = TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = tempfile::tempdir().unwrap();
    let blocked = root.path().join("file");
    fs::write(&blocked, b"not a directory").unwrap();

    assert_eq!(cache(&blocked).get_or_render([1; 32], SIDE, &Cancel::new(), || Some(pixels())), Some(pixels()));

    let lock = File::options().read(true).write(true).create_new(true).open(root.path().join("cache.lock")).unwrap();
    lock.lock().unwrap();
    let cache = cache(root.path());

    assert_eq!(cache.get_or_render([1; 32], SIDE, &Cancel::new(), || Some(pixels())), Some(pixels()));
    assert!(!cache.path([1; 32], SIDE).exists());
}

#[cfg(unix)]
#[test]
fn cache_does_not_read_or_evict_symlink_targets() {
    let _serial = TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::NamedTempFile::new().unwrap();
    fs::write(outside.path(), b"keep").unwrap();
    let cache = cache(root.path());
    let path = cache.path([1; 32], SIDE);
    std::os::unix::fs::symlink(outside.path(), &path).unwrap();

    assert!(cache.read(&path, SIDE).is_none());

    let _ = cache.write(&path, SIDE, &pixels());

    assert_eq!(fs::read(outside.path()).unwrap(), b"keep");
}

#[test]
fn changed_limits_trim_a_warm_cache_without_another_render() {
    let _serial = TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = tempfile::tempdir().unwrap();
    let cache = cache(root.path());
    for key in 1..=3 {
        cache.write(&cache.path([key; 32], SIDE), SIDE, &pixels()).unwrap();
    }

    let count = || fs::read_dir(root.path()).unwrap().flatten().filter(|f| cache_name(&f.file_name().to_string_lossy())).count();
    cache.settings.update(PreviewCacheLimits { budget_bytes: 64 * 1024 * 1024, max_entries: 2 }, false);

    assert!(cache.maintain(cache.settings.get()).unwrap());
    assert_eq!(count(), 2);

    let file_bytes = fs::read_dir(root.path()).unwrap().flatten().find(|f| cache_name(&f.file_name().to_string_lossy())).unwrap().metadata().unwrap().len();
    cache.settings.update(PreviewCacheLimits { budget_bytes: file_bytes, max_entries: 4096 }, false);

    assert!(cache.maintain(cache.settings.get()).unwrap());
    assert_eq!(count(), 1);

    cache.settings.update(PreviewCacheLimits { budget_bytes: 0, max_entries: 4096 }, false);

    assert!(cache.maintain(cache.settings.get()).unwrap());
    assert_eq!(count(), 0);
    assert_eq!(cache.get_or_render([9; 32], SIDE, &Cancel::new(), || Some(pixels())), Some(pixels()));
    assert_eq!(count(), 0, "disabled persistence must still render without writing");
}

#[test]
fn clear_removes_previews_and_prevents_old_workers_from_repopulating_them() {
    let _serial = TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = tempfile::tempdir().unwrap();
    let cache = cache(root.path());
    let path = cache.path([1; 32], SIDE);
    cache.write(&path, SIDE, &pixels()).unwrap();
    fs::write(root.path().join("keep.txt"), b"keep").unwrap();
    cache.settings.update(cache.settings.get().limits, true);
    let state = cache.settings.get();

    assert!(cache.read(&path, SIDE).is_none(), "pending clear must bypass stale files");
    assert!(cache.maintain(state).unwrap());

    cache.settings.finish(state, false);

    assert!(!path.exists());
    assert_eq!(fs::read(root.path().join("keep.txt")).unwrap(), b"keep");

    cache.write(&path, SIDE, &pixels()).unwrap();

    assert!(!path.exists(), "a worker started before Clear cannot refill the cache");

    let fresh = PreviewDiskCache { epoch: state.epoch, ..cache };
    fresh.write(&path, SIDE, &pixels()).unwrap();

    assert!(path.exists(), "newly visible previews may persist again");
}

#[test]
fn running_preview_observes_limits_changed_during_its_render() {
    let _serial = TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = tempfile::tempdir().unwrap();
    let cache = cache(root.path());

    assert_eq!(
        cache.get_or_render([1; 32], SIDE, &Cancel::new(), || {
            cache.settings.update(PreviewCacheLimits { budget_bytes: 0, max_entries: 4096 }, false);
            Some(pixels())
        }),
        Some(pixels())
    );
    assert!(!cache.path([1; 32], SIDE).exists());
}

#[test]
fn library_tiles_recook_only_the_assets_affected_by_an_edit() {
    use super::super::Thumbs;
    use craft_host::queue::Priority;
    use craft_ui::primitives::{TextureState, ThumbnailOptions, Thumbnails};
    use materialcraft_engine::{
        NodeLibrary,
        core::{Graph, Package, Resource, Value},
        execute, formats,
        image::Image,
    };
    use std::sync::Arc;

    fn write_bitmap(root: &Path, name: &str, invert: bool) {
        let image = Image::gray(16, 16, |x, _| if invert { 1.0 - x as f32 / 16.0 } else { x as f32 / 16.0 });
        fs::write(root.join(format!("{name}.png")), formats::encode(&image, "png", formats::Depth::U8, false).unwrap()).unwrap();
    }

    fn write_package(root: &Path, move_node: bool) {
        let mut package = Package::new("tiles");
        for name in ["common", "solo"] {
            let file = format!("{name}.png");
            let mut resource = Resource::new(name, &file, Default::default());
            resource.source = file;
            package.resources.push(resource);
        }
        for (name, def, parameter, value) in
            [("Shared", "bitmap", "resource", "common"), ("Linked", "graph_instance", "graph", "Shared"), ("Solo", "bitmap", "resource", "solo")]
        {
            let mut graph = Graph::new(name);
            let node = graph.add_node(def, [if move_node { 200.0 } else { 0.0 }, 0.0]);
            graph.node_mut(node).unwrap().params.insert(parameter.into(), Value::Text(value.into()));
            let output = graph.add_node("output", [350.0, 0.0]);
            graph.node_mut(output).unwrap().params.insert("identifier".into(), Value::Text("output".into()));
            graph.connect(node, "output", output, "input").unwrap();
            package.graphs.push(graph);
        }
        fs::write(root.join("tiles.sbs"), formats::sbs::write_sbs(&package).unwrap()).unwrap();
    }

    const PHASE: &str = "MC_TEST_TILE_SIDECAR_PHASE";
    const PACKAGE: &str = "sbs://tiles.sbs";
    const GRAPHS: [&str; 3] = ["Shared", "Linked", "Solo"];
    let Some(phase) = std::env::var_os(PHASE) else {
        let _serial = TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = tempfile::tempdir().unwrap();
        write_bitmap(root.path(), "common", false);
        write_bitmap(root.path(), "solo", false);
        write_package(root.path(), false);
        for phase in ["edits", "restart"] {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "thumbs::preview_disk_cache::tests::library_tiles_recook_only_the_assets_affected_by_an_edit", "--nocapture"])
                .env("MATERIALCRAFT_SBS_DIR", root.path())
                .env("MC_TEST_TILE_SIDECAR_ROOT", root.path())
                .env("MATERIALCRAFT_CACHE_DIR", root.path().join("native-cache"))
                .env(PHASE, phase)
                .status()
                .unwrap();
            assert!(status.success(), "{phase}");
        }
        return;
    };

    let root = PathBuf::from(std::env::var_os("MC_TEST_TILE_SIDECAR_ROOT").unwrap());
    assert_eq!(root, formats::sbs::library::root());
    let cache = PreviewDiskCache::open(root.join("reference-cache"), PreviewCacheSettings::new(Default::default()));
    let mut session = materialcraft_engine::new_session();
    let ctx = egui::Context::default();
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let store = Thumbnails::in_context(&ctx, "sidecar-tiles", ThumbnailOptions::new().lanes(1).jobs(jobs.clone()));
    let keys = GRAPHS.map(|graph| LibraryThumb::Graph { package: PACKAGE.into(), graph: graph.into() });
    let mut thumbs = Thumbs::default();
    thumbs.enable_persistence(Default::default());
    let render_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));

    let show_tiles = |library: &Arc<NodeLibrary>| {
        let requested = Cell::new(0);
        let mut source = thumbs.library_source(library);
        source.render_count = Some(render_count.clone());
        let source = CountedSource(source, &requested);
        let mut deltas = Vec::new();
        for _ in 0..10 {
            let mut ready = Vec::new();
            let mut frame = ctx.run_ui(Default::default(), |ui| {
                for key in &keys {
                    if let TextureState::Ready(tile) = store.state(ui.ctx(), &source, key, &ThumbRequest::exact(64.0, 1.0), Priority::VISIBLE) {
                        ready.push(tile.id);
                    }
                }
            });
            deltas.extend(frame.textures_delta.set.iter().map(|(id, changes)| (*id, changes.len())));

            // This headless frame records each upload in lieu of a renderer consuming it
            frame.textures_delta.clear();
            jobs.run_all();
            if ready.len() == keys.len() {
                let uploads = deltas.iter().filter(|(id, _)| ready.contains(id)).map(|(_, count)| count).sum::<usize>();
                return (requested.get(), uploads);
            }
        }

        panic!("visible library tiles never settled");
    };

    let native_files = || {
        let directory = root.join("native-cache/previews");
        if !directory.exists() {
            return 0;
        }

        fs::read_dir(directory).unwrap().filter(|entry| entry.as_ref().unwrap().path().extension().is_some_and(|ext| ext == "png")).count()
    };

    let restart = phase == "restart";
    let cancel = Cancel::new();
    let mut previous: Option<([u64; 3], Vec<Vec<u8>>)> = None;
    let mut renders = Vec::new();
    let mut visible_work = Vec::new();
    for stage in if restart { 5..6 } else { 0..5 } {
        match stage {
            2 => write_package(&root, true),
            3 => write_bitmap(&root, "common", true),
            4 => write_bitmap(&root, "solo", true),
            _ => {}
        }

        execute(&mut session, "library.reload", &serde_json::json!({})).unwrap();
        let library = &session.library;
        let before = native_files();
        let (jobs, uploads) = show_tiles(library);
        visible_work.push((jobs, uploads, native_files() - before));

        let revisions = GRAPHS.map(|graph| library.preview_revision(PACKAGE, graph));
        let count = Cell::new(0);
        let mut outputs = Vec::new();
        for graph in GRAPHS {
            let key = library.preview_fingerprint(PACKAGE, graph, cancel.flag()).unwrap();
            let fresh_pixels = || {
                let image = NodeLibrary::preview(library, PACKAGE, graph, SIDE).expect("a non-flat library tile");
                crate::graph_pixels::rgba8(&image.resize(SIDE, SIDE, true), true)
            };
            let pixels = cache
                .get_or_render(key, SIDE, &cancel, || {
                    count.set(count.get() + 1);
                    Some(fresh_pixels())
                })
                .unwrap();
            if restart {
                assert_eq!(pixels, fresh_pixels(), "restarted tile for {graph}");
            }
            outputs.push(pixels);
        }

        if let Some((old_revisions, old_pixels)) = previous {
            let changed_pixels: Vec<_> = (0..GRAPHS.len()).filter(|&i| outputs[i] != old_pixels[i]).collect();
            let changed_textures: Vec<_> = (0..GRAPHS.len()).filter(|&i| revisions[i] != old_revisions[i]).collect();
            let expected: &[usize] = match stage {
                3 => &[0, 1],
                4 => &[2],
                _ => &[],
            };
            assert_eq!(changed_pixels, expected);
            assert_eq!(changed_textures, expected, "the displayed texture revisions must track the rendered pixels");
        }

        previous = Some((revisions, outputs));
        let native = render_count.swap(0, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(native, count.get(), "native tile cooks at stage {stage}");
        renders.push(native);
    }

    if restart {
        assert_eq!(renders, [0], "a new process must reuse all three cached tiles after the sidecar edits");
        assert_eq!(visible_work, [(3, 3, 0)], "a fresh context uploads the three persisted tiles");
        println!("library-tile-restart-renders,{renders:?}, jobs/uploads/new-files={visible_work:?}");
        return;
    }

    println!("library-tile-renders,{renders:?}");
    println!("library-tile-jobs/uploads/new-files,{visible_work:?}");
    assert_eq!(visible_work, [(3, 3, 3), (0, 0, 0), (0, 0, 0), (2, 2, 2), (1, 1, 1)]);
    assert_eq!(renders, [3, 0, 0, 2, 1], "cold, unchanged, layout-only, shared bitmap, independent bitmap");
}

#[test]
fn library_scroll_document_switch_and_reload_share_one_texture_without_disk() {
    use super::super::Thumbs;
    use craft_host::queue::Priority;
    use craft_ui::primitives::{TextureState, ThumbnailOptions, Thumbnails};
    use std::sync::Arc;

    let mut session = materialcraft_engine::new_session();
    let thumbs = Thumbs::default();
    let ctx = egui::Context::default();
    let jobs = Arc::new(craft_host::ManualJobs::new());
    let store = Thumbnails::in_context(&ctx, "library-test", ThumbnailOptions::new().lanes(1).jobs(jobs.clone()));
    let key = LibraryThumb::Graph { package: "sbs://blur_hq.sbs".into(), graph: "blur_hq".into() };
    let renders = Cell::new(0);
    let uploads = Cell::new(0);
    let tile_uploads = Cell::new(0);
    let tile_id = Cell::new(None);
    let frame_for_tile = |session: &materialcraft_engine::Session, visible: bool| {
        let source = CountedSource(thumbs.library_source(&session.library), &renders);
        let mut ready = false;
        let mut frame = ctx.run_ui(Default::default(), |ui| {
            if !visible {
                return;
            }

            for _ in 0..3 {
                if let TextureState::Ready(tile) = store.state(ui.ctx(), &source, &key, &ThumbRequest::exact(64.0, 1.0), Priority::VISIBLE) {
                    tile_id.set(Some(tile.id));
                    ready = true;
                }
            }
        });

        // The headless frame observes texture uploads without a renderer to consume them
        for (id, changes) in &frame.textures_delta.set {
            uploads.set(uploads.get() + changes.len());
            if Some(*id) == tile_id.get() {
                tile_uploads.set(tile_uploads.get() + changes.len());
            }
        }
        frame.textures_delta.clear();
        ready
    };

    assert!(!frame_for_tile(&session, true));
    assert!(!frame_for_tile(&session, true));
    assert!(jobs.run_next());
    assert!(frame_for_tile(&session, true));
    let settled_uploads = uploads.get();

    // Hide and revisit the tile before replacing the document and library
    assert!(!frame_for_tile(&session, false));
    assert!(frame_for_tile(&session, true));
    materialcraft_engine::execute(&mut session, "file.newPackage", &serde_json::json!({})).unwrap();
    let after_switch = frame_for_tile(&session, true);
    materialcraft_engine::execute(&mut session, "library.reload", &serde_json::json!({})).unwrap();
    let after_reload = frame_for_tile(&session, true);

    println!("library-memory-renders,{},tile-uploads={},switch-ready={after_switch},reload-ready={after_reload}", renders.get(), tile_uploads.get());
    assert!(after_switch && after_reload);
    assert_eq!(renders.get(), 1);
    assert_eq!(tile_uploads.get(), 1);
    assert_eq!(uploads.get(), settled_uploads);
    assert!(!jobs.run_next());
}

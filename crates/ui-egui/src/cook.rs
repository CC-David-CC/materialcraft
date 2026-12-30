//! Background cooking: when the open graph changes, a worker thread cooks a snapshot of the
//! package through the shared cache while the UI keeps drawing the previous results

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, TryRecvError};

use materialcraft_engine::eval::{Cooked, NodeResult};
use materialcraft_engine::{PreviewCook, PreviewTargets};

use crate::MaterialCraftApp;

/// Run `f`, turning a panic into an error naming `what`, so one bad node or command can't take
/// the app (and unsaved work) down
pub fn guard<T>(what: &str, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|p| {
        let msg = p
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic payload".to_string());
        Err(format!("internal error in {what}: {msg}"))
    })
}

/// Run an engine command; a panic inside it becomes an error reply (the session is kept)
pub fn execute_guarded(session: &mut materialcraft_engine::Session, id: &str, params: &serde_json::Value) -> Result<serde_json::Value, String> {
    guard(&format!("command `{id}`"), || materialcraft_engine::execute(session, id, params).map_err(|e| e.to_string()))
}

/// A cook that crashed or died: every node of the open graph shows the error instead of stale
/// previews, and the user sees a toast
fn report_failure(app: &mut MaterialCraftApp, msg: String) {
    app.cooker.held_pictures = None;
    let ids: Vec<_> = app.session.graph().map(|g| g.nodes.iter().map(|n| n.id).collect()).unwrap_or_default();
    let mut cooked = Cooked::default();
    for id in ids {
        cooked.nodes.insert(
            id,
            NodeResult {
                base: Default::default(),
                base_values: Default::default(),
                parameters: Default::default(),
                outputs: Default::default(),
                output_bases: None,
                error: Some(msg.clone()),
                ms: 0.0,
                key: 0,
                cached: false,
                gpu: None,
            },
        );
    }
    app.session.accept_preview(PreviewCook { graph: app.session.graph, cooked, ..Default::default() });
    app.toast(msg, true);
}

#[derive(Default)]
pub struct Cooker {
    #[cfg(target_arch = "wasm32")]
    web_task: Option<std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>>,
    rx: Option<Receiver<Result<PreviewCook, String>>>,
    progress: Option<crate::cook_progress::CookProgress>,
    held_pictures: Option<crate::cook_progress::HeldPictures>,
    /// Stops the running cook between nodes once its result is stale
    #[cfg(not(target_arch = "wasm32"))]
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    #[cfg(not(target_arch = "wasm32"))]
    last_pressure_check: Option<std::time::Instant>,
    /// When the running cook started (app seconds)
    pub started: Option<f64>,
    /// `Session::cook_epoch` when the running cook started
    epoch: u64,
    /// Tools ▸ Suspend engine: nothing cooks until it is resumed
    pub suspended: bool,
    /// `busy` reports true while this is set (`ui.set {cookHold}`), so thumbnails hold too.
    pub hold: bool,
    /// Tools ▸ Cancel rendering stopped the running cook: it does not start again until the next edit
    stopped_by_user: bool,
    /// The retained preview cannot supply parameter values at this epoch
    cancelled_preview_epoch: Option<u64>,
}

impl Cooker {
    /// A cook is running, or a capture holds the Computing state (`hold`).
    pub fn busy(&self) -> bool {
        self.rx.is_some() || self.hold
    }

    /// A cook worker is running: what Cancel rendering stops. The capture `hold` is not one.
    pub fn running(&self) -> bool {
        self.rx.is_some()
    }

    /// A worker channel with no worker behind it, for tests: the cook reads as running while the returned sender lives.
    #[cfg(test)]
    pub(crate) fn hold_worker(&mut self) -> std::sync::mpsc::Sender<Result<PreviewCook, String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.rx = Some(rx);
        tx
    }

    /// Ask the running cook to stop between nodes
    fn stop(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(flag) = &self.cancel {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// Completed nodes may supply display pixels only while the worker still owns this document revision.
pub(crate) fn progress(app: &MaterialCraftApp) -> Option<&crate::cook_progress::CookProgress> {
    if app.session.dirty || app.cooker.suspended || app.cooker.stopped_by_user || app.cooker.epoch != app.session.cook_epoch {
        return None;
    }
    app.cooker.progress.as_ref().filter(|p| p.document == app.session.document_id && p.graph == app.session.graph)
}

/// The last completed picture of this port can stay on screen across successive edits at the same size.
pub(crate) fn held_picture(app: &MaterialCraftApp, id: materialcraft_engine::core::NodeId) -> Option<&NodeResult> {
    if app.cooker.suspended
        || app.cooker.stopped_by_user
        || (app.cooker.cancelled_preview_epoch == Some(app.session.cook_epoch) && !app.cooker.running())
        || app.cooker.epoch != app.session.cook_epoch
    {
        return None;
    }

    let scope = (app.session.document_id, app.session.graph, app.session.graph().ok()?.parent_size_px());
    if let Some(progress) = &app.cooker.progress
        && (progress.document, progress.graph, progress.size) == scope
        && let Some(result) = progress.pictures.get(&id)
    {
        return Some(result);
    }

    app.cooker.held_pictures.as_ref().filter(|held| held.epoch == app.session.cook_epoch && held.scope == scope)?.nodes.get(&id)
}

pub(crate) fn display_node(app: &MaterialCraftApp, id: materialcraft_engine::core::NodeId) -> Option<&NodeResult> {
    held_picture(app, id).or_else(|| app.session.cooked.nodes.get(&id))
}

pub(crate) fn held_preview_status(app: &MaterialCraftApp) -> Option<&'static str> {
    if app.cooker.suspended {
        Some(crate::i18n::tr("Rendering suspended"))
    } else if app.cooker.cancelled_preview_epoch == Some(app.session.cook_epoch) && (app.cooker.stopped_by_user || !app.cooker.running()) {
        Some(crate::i18n::tr("Rendering canceled"))
    } else {
        None
    }
}

pub(crate) fn preview_ready(app: &MaterialCraftApp) -> bool {
    !app.session.dirty && !app.cooker.busy() && app.cooker.cancelled_preview_epoch != Some(app.session.cook_epoch)
}

/// Tools ▸ Cancel rendering: stop the running cook; the next edit cooks again
pub fn cancel(app: &mut MaterialCraftApp) {
    if !app.cooker.running() {
        return;
    }

    app.cooker.stop();
    app.cooker.held_pictures = None;
    app.cooker.stopped_by_user = true;
    app.cooker.cancelled_preview_epoch = Some(app.session.cook_epoch);
    app.session.dirty = false;
}

/// Tools ▸ Suspend engine: stop cooking until it is chosen again, then cook what changed meanwhile
pub fn toggle_suspended(app: &mut MaterialCraftApp) {
    app.cooker.suspended = !app.cooker.suspended;
    if app.cooker.suspended {
        app.cooker.stop();
    } else {
        app.session.dirty = true;
    }
}

fn whole_graphs(app: &MaterialCraftApp, image: Option<(usize, materialcraft_engine::core::NodeId)>) -> std::collections::BTreeSet<usize> {
    let mut graphs = crate::view3d::cook_graphs(app);

    // Other views of the source graph also display its unrelated node thumbnails
    if let Some((graph, _)) = image
        && crate::graph::view_tabs::has_view(app, graph)
    {
        graphs.insert(graph);
    }

    graphs
}

fn preview_graphs(app: &MaterialCraftApp) -> std::collections::BTreeSet<usize> {
    let mut graphs = crate::view3d::cook_graphs(app);
    graphs.extend(crate::view2d::pinned_source(app).map(|(graph, _)| graph));
    graphs
}

pub(crate) fn release_unused_previews(app: &mut MaterialCraftApp) {
    app.session.retain_background_previews(&preview_graphs(app));
}

/// Collect a finished cook and start the next one if the graph changed
pub fn drive(app: &mut MaterialCraftApp, ctx: &egui::Context) {
    let obsolete = app.session.dirty || app.cooker.suspended || app.cooker.stopped_by_user || app.session.cook_epoch != app.cooker.epoch;
    if app.cooker.running() && obsolete {
        app.cooker.stop();
        if let Some(progress) = app.cooker.progress.take()
            && app.session.dirty
            && app.cooker.epoch == app.session.cook_epoch
            && !app.cooker.stopped_by_user
            && !app.cooker.suspended
        {
            // Retain displayed pixels and discard queued obsolete results with the receiver
            let scope = (progress.document, progress.graph, progress.size);
            let held = app.cooker.held_pictures.get_or_insert_with(Default::default);
            if held.scope != scope || held.epoch != app.cooker.epoch {
                held.nodes.clear();
            }
            held.epoch = app.cooker.epoch;
            held.scope = scope;
            held.nodes.extend(progress.pictures);
        }
    }

    if app.cooker.held_pictures.as_ref().is_some_and(|held| {
        held.epoch != app.session.cook_epoch
            || !app.session.graph().is_ok_and(|graph| held.scope == (app.session.document_id, app.session.graph, graph.parent_size_px()))
    }) {
        app.cooker.held_pictures = None;
    }
    #[cfg(target_arch = "wasm32")]
    if let Some(task) = &mut app.cooker.web_task {
        if obsolete {
            app.cooker.web_task = None;
        } else if task.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())).is_pending() {
            ctx.request_repaint();
        } else {
            app.cooker.web_task = None;
        }
    }

    if let Some(progress) = &mut app.cooker.progress {
        progress.collect();
    }

    if let Some(rx) = &app.cooker.rx {
        match rx.try_recv() {
            Ok(result) => {
                let stopped_by_user = std::mem::take(&mut app.cooker.stopped_by_user);
                app.cooker.rx = None;
                app.cooker.progress = None;
                app.cooker.started = None;
                #[cfg(not(target_arch = "wasm32"))]
                {
                    app.cooker.cancel = None;
                }

                match result {
                    _ if stopped_by_user => {}

                    // Partial results are discarded so the previous preview stays visible
                    Ok(c) if c.cancelled() => {
                        if app.cooker.epoch == app.session.cook_epoch {
                            app.session.dirty = true;
                        }
                    }

                    Ok(mut result) => {
                        if !app.cooker.suspended && !app.session.dirty && app.cooker.epoch == app.session.cook_epoch && result.graph == app.session.graph {
                            // The user can unpin a panel while its worker is running
                            if !result.materials.is_empty() {
                                let needed = preview_graphs(app);
                                result.materials.retain(|graph, _| needed.contains(graph));
                            }

                            app.cooker.held_pictures = None;
                            if let Some(warning) = result.material_warnings().next() {
                                app.toast_only(warning, true);
                            }
                            app.session.accept_preview(result);
                            app.cooker.cancelled_preview_epoch = None;
                        }
                    }
                    Err(msg) if !app.cooker.suspended && !app.session.dirty && app.cooker.epoch == app.session.cook_epoch => report_failure(app, msg),
                    Err(_) => {}
                }

                ctx.request_repaint();
            }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                let stopped_by_user = std::mem::take(&mut app.cooker.stopped_by_user);
                app.cooker.rx = None;
                app.cooker.progress = None;
                app.cooker.started = None;
                if !stopped_by_user && !app.cooker.suspended && !app.session.dirty && app.cooker.epoch == app.session.cook_epoch {
                    report_failure(app, "the cook worker stopped unexpectedly".into());
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    app.cooker.cancel = None;
                }
            }
        }
    }

    // Other applications can change memory pressure between edits
    #[cfg(not(target_arch = "wasm32"))]
    const PRESSURE_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

    // Check during existing frames so an idle editor stays asleep
    #[cfg(not(target_arch = "wasm32"))]
    if !app.cooker.running()
        && !app.session.dirty
        && !app.session.cooked.preview_cache.is_empty()
        && app.cooker.last_pressure_check.is_none_or(|last| last.elapsed() >= PRESSURE_CHECK_INTERVAL)
    {
        app.cooker.last_pressure_check = Some(std::time::Instant::now());
        app.session.cooked.trim_preview_cache();
    }

    // A retained thumbnail can outlive its full image
    // Rebuild newly pinned ports on the worker that verifies revisions
    if !app.session.dirty
        && !app.cooker.suspended
        && !app.cooker.stopped_by_user
        && app.cooker.cancelled_preview_epoch != Some(app.session.cook_epoch)
        && app.session.cooked.preview_source.is_some()
    {
        let session = &app.session;
        let mut requested = session
            .selection
            .iter()
            .copied()
            .chain(crate::view2d::active_target(app).map(|(id, _)| id))
            .chain(session.material_preview.channels.values().filter(|s| s.graph == session.graph).map(|s| s.node));
        if requested.any(|id| session.cooked.nodes.get(&id).is_some_and(|node| node.outputs.iter().any(materialcraft_engine::eval::NodeOutput::is_thumbnail))) {
            app.session.dirty = true;
        }
    }

    if app.session.dirty && !app.cooker.suspended {
        start(app, ctx);
        ctx.request_repaint();
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn start(app: &mut MaterialCraftApp, ctx: &egui::Context) {
    let screen = crate::screen_preview::Request::for_resize(app);
    let now = ctx.input(|i| i.time);
    let keep_device_outputs = app.viewport_gpu_available();
    let focus = crate::view2d::active_target(app).map(|(id, _)| id);
    let image = crate::view2d::pinned_source(app);
    let materials = whole_graphs(app, image);
    let previews = crate::view3d::cook_previews(app);
    let session = &mut app.session;
    session.dirty = false;
    let package = session.pkg.clone();
    let graph_index = session.graph;
    let environment = session.environment;
    let sampling = session.preview_sampling();
    let cache = session.cache.clone();
    let blur_executor = session.blur_executor.clone();
    let epoch = session.cook_epoch;
    let decoder = std::sync::Arc::new(session.resource_decoder());
    let mut visible: std::collections::HashSet<_> = app.graph.rects.iter().filter(|(_, rect)| app.graph.view.intersects(*rect)).map(|(id, _)| *id).collect();
    visible.extend(focus);
    if let [selected] = session.selection.as_slice() {
        visible.insert(*selected);
    }

    let previous_ms = session.cooked.node_times();
    let selective = keep_device_outputs || blur_executor.is_none();
    if selective {
        session.cooked.trim_preview_cache();
    }

    let previous = (selective && session.cooked.preview_source.is_some()).then(|| session.cooked.clone());
    let mut pinned: std::collections::BTreeSet<_> = session.selection.iter().copied().chain(focus).collect();
    pinned.extend(session.material_preview.channels.values().filter(|source| source.graph == graph_index).map(|source| source.node));
    let (total, size) = session.graph().map_or((0, [0; 2]), |graph| (graph.nodes.len(), graph.parent_size_px()));
    if let Some(held) = &mut app.cooker.held_pictures {
        if held.epoch == epoch && held.scope == (session.document_id, graph_index, size) {
            held.nodes.retain(|id, _| visible.contains(id));
        } else {
            app.cooker.held_pictures = None;
        }
    }

    let (screen_pictures, screen_rx) = std::sync::mpsc::channel();
    let (pictures, incoming) = std::sync::mpsc::channel();
    let completed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let done = completed.clone();
    let gpu_operations = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let gpu_count = gpu_operations.clone();
    let repaint_pending = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let pending = repaint_pending.clone();
    let wake = ctx.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let thread_flag = flag.clone();
    use materialcraft_engine::eval::Options;
    let spawned = std::thread::Builder::new().name("materialcraft-cook".into()).spawn(move || {
        let mut options = Options::new(decoder.as_ref());

        // Optional progress pictures share the space of one 2K float color image
        const PROGRESS_BYTES: usize = 2048 * 2048 * 4 * size_of::<f32>();
        let remaining = std::sync::atomic::AtomicUsize::new(PROGRESS_BYTES);
        let finished = |id, result: &NodeResult| {
            if thread_flag.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }

            done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

            // A queued progress message must not keep every retired image alive
            let admit = || {
                use std::sync::atomic::Ordering::Relaxed;
                if result.outputs.iter().any(|o| matches!(o, materialcraft_engine::eval::NodeOutput::Device(_)) && !o.is_thumbnail()) {
                    return false;
                }

                let bytes = result.host_image_bytes();
                remaining.try_update(Relaxed, Relaxed, |available| available.checked_sub(bytes)).is_ok()
            };

            if visible.contains(&id) && (!selective || pinned.contains(&id) || admit()) {
                let _ = pictures.send((id, result.clone()));
            }

            if !pending.swap(true, std::sync::atomic::Ordering::AcqRel) {
                // Coalesce progress notifications until the editor collects them
                const PROGRESS_INTERVAL_MS: u64 = 16;
                wake.request_repaint_after(std::time::Duration::from_millis(PROGRESS_INTERVAL_MS));
            }
        };

        let observer = materialcraft_engine::eval::CookObserver { focus, previous_ms, finished: &finished };
        options.observer = Some(&observer);
        options.gpu_progress = Some(&gpu_count);
        options.blur_executor = blur_executor.as_deref();
        options.keep_device_outputs = keep_device_outputs;
        options.environment = environment;
        options.cancel = Some(&thread_flag);
        let cooked = guard("cook", || {
            if let Some(picture) = screen.and_then(|request| request.cook(&package, graph_index, &options)) {
                let _ = screen_pictures.send(picture);
                wake.request_repaint();
            }

            if selective {
                options.enable_editor_preview(&package, graph_index, decoder.clone(), blur_executor.clone(), &cache, previous, pinned.clone());
            }

            Ok(PreviewTargets { graph: graph_index, materials: &materials, previews: &previews, image }.cook(&package, &options, &cache, &sampling))
        });
        let _ = tx.send(cooked);
        wake.request_repaint();
    });
    match spawned {
        Ok(_) => {
            app.cooker.progress = Some(crate::cook_progress::CookProgress {
                document: session.document_id,
                graph: graph_index,
                size,
                total,
                completed,
                gpu_operations,
                repaint_pending,
                incoming,
                screen: None,
                screen_rx,
                pictures: Default::default(),
            });
            app.cooker.rx = Some(rx);
            app.cooker.epoch = epoch;
            app.cooker.cancel = Some(flag);
            app.cooker.started = Some(now);
        }
        Err(e) => {
            log::warn!("could not start a cook thread ({e}); cooking here");
            cook_here(app);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn cook_here(app: &mut MaterialCraftApp) {
    app.cooker.held_pictures = None;
    if let Err(msg) = guard("cook", || {
        let image = crate::view2d::pinned_source(app);
        let materials = whole_graphs(app, image);
        let previews = crate::view3d::cook_previews(app);
        if let Some(warning) = app.session.cook_with_assignments(&materials, image, &previews) {
            app.toast_only(warning, true);
        }
        app.cooker.cancelled_preview_epoch = None;
        Ok(())
    }) {
        app.session.dirty = false;
        report_failure(app, msg);
    }
}

#[cfg(target_arch = "wasm32")]
fn start(app: &mut MaterialCraftApp, ctx: &egui::Context) {
    // Reserve part of a 60 Hz frame for drawing and input
    const SLICE_MS: f64 = 8.0;
    let image = crate::view2d::pinned_source(app);
    let materials = whole_graphs(app, image);
    let previews = crate::view3d::cook_previews(app);
    let session = &mut app.session;
    let package = session.pkg.clone();
    let graph = session.graph;
    let previous = session.preview_sampling();
    let cache = session.cache.clone();
    let decode = session.resource_decoder();
    let environment = session.environment;
    let (send, receive) = std::sync::mpsc::channel();
    app.cooker.web_task = Some(Box::pin(async move {
        let mut options = materialcraft_engine::eval::Options::new(&decode);
        options.environment = environment;
        let result = PreviewTargets { graph, materials: &materials, previews: &previews, image }
            .cook_with_slices(&package, &options, &cache, &previous, Some(SLICE_MS))
            .await;
        let _ = send.send(Ok(result));
    }));
    app.cooker.epoch = session.cook_epoch;
    app.cooker.started = Some(ctx.input(|i| i.time));
    app.cooker.rx = Some(receive);
    session.dirty = false;
}

#[cfg(test)]
#[path = "cook.test.rs"]
mod tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "cook_cancellation.test.rs"]
mod cancellation_tests;

#[cfg(test)]
mod picture_tests {
    use super::*;
    use materialcraft_engine::core::{Graph, Package};

    #[test]
    fn successive_edits_hold_completed_pictures_until_a_replacement_arrives() {
        let mut graph = Graph::new("Drag");
        let node = graph.add_node("uniform", [0.0; 2]);
        graph.size = [2; 2];
        let mut package = Package::new("Drag");
        package.graphs.push(graph);
        let mut app = MaterialCraftApp::headless(materialcraft_engine::Session::new(package), Default::default());
        app.session.cook();
        app.cooker.epoch = app.session.cook_epoch;
        let original = app.session.cooked.nodes[&node].clone();
        let arrived = NodeResult { key: original.key.wrapping_add(1), ..original.clone() };
        let (late, incoming) = std::sync::mpsc::channel();
        let (_, screen_rx) = std::sync::mpsc::channel();
        let worker = app.cooker.hold_worker();
        app.cooker.progress = Some(crate::cook_progress::CookProgress {
            document: app.session.document_id,
            graph: app.session.graph,
            size: [4; 2],
            total: 1,
            completed: Default::default(),
            gpu_operations: Default::default(),
            repaint_pending: Default::default(),
            pictures: [(node, arrived.clone())].into(),
            screen: None,
            incoming,
            screen_rx,
        });

        app.session.dirty = true;
        late.send((node, NodeResult { key: arrived.key.wrapping_add(1), ..arrived.clone() })).unwrap();
        assert_eq!(display_node(&app, node).unwrap().key, arrived.key);

        let ctx = egui::Context::default();
        drive(&mut app, &ctx);

        assert!(progress(&app).is_none());
        assert_eq!(display_node(&app, node).unwrap().key, arrived.key);

        app.session.document_id = app.session.document_id.wrapping_add(1);
        assert_eq!(display_node(&app, node).unwrap().key, original.key);
        drop(worker);
    }
}

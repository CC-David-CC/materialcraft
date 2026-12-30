//! Independent views of shared documents. The active tab uses the live editor; inactive tabs hold view state.

use super::{graph_view_before_edit::GraphViewBeforeEdit, graph_view_tab::GraphViewTab, saved_graph_view::SavedGraphView};
use crate::{MaterialCraftApp, docking::Panel};
use materialcraft_engine::GraphTarget;
use serde_json::{Value, json};

pub(crate) struct ViewTabs {
    tabs: Vec<GraphViewTab>,
    active: usize,
    next_id: usize,
    navigating: bool,
    last_docked: Option<usize>,
}

impl Default for ViewTabs {
    fn default() -> Self {
        Self { tabs: vec![GraphViewTab::new(0)], active: 0, next_id: 1, navigating: false, last_docked: Some(0) }
    }
}

impl ViewTabs {
    pub(crate) fn active_id(&self) -> usize {
        self.tabs[self.active].id
    }

    pub(crate) fn contains(&self, id: usize) -> bool {
        self.tabs.iter().any(|tab| tab.id == id)
    }

    pub(crate) fn pinned(&self, id: usize) -> bool {
        self.tabs.iter().any(|tab| tab.id == id && tab.pinned)
    }

    pub(crate) fn toggle_pin(&mut self, id: usize) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else { return false };
        tab.pinned = !tab.pinned;
        true
    }
}

pub(crate) fn has_view(app: &MaterialCraftApp, graph: usize) -> bool {
    has_target(app, GraphTarget { document: app.session.document_id, graph })
}

pub(crate) fn has_target(app: &MaterialCraftApp, target: GraphTarget) -> bool {
    app.view_tabs.tabs.iter().any(|tab| tab.graph(app) == target)
}

pub(crate) fn multiple(app: &MaterialCraftApp) -> bool {
    app.view_tabs.tabs.len() > 1
}

pub(crate) fn has_graph(app: &MaterialCraftApp, id: usize) -> bool {
    app.view_tabs.tabs.iter().any(|tab| tab.id == id && tab.root(app).get(&app.session).is_ok())
}

pub(crate) fn is_floating(app: &MaterialCraftApp, id: usize) -> bool {
    app.view_tabs.tabs.iter().any(|tab| tab.id == id && tab.floating)
}

pub(crate) fn floating_ids(app: &MaterialCraftApp) -> Vec<usize> {
    app.view_tabs.tabs.iter().filter(|tab| tab.floating).map(|tab| tab.id).collect()
}

/// Return every view to the graph panel without activating or closing any documents.
pub(crate) fn dock_all(app: &mut MaterialCraftApp) {
    for tab in &mut app.view_tabs.tabs {
        tab.floating = false;
        tab.maximized = false;
    }
    app.view_tabs.last_docked = Some(app.view_tabs.active_id());
    app.ui.dock.graph_detached = false;
}

pub(crate) fn docked_id(app: &MaterialCraftApp) -> Option<usize> {
    let tabs = &app.view_tabs;
    let current = &tabs.tabs[tabs.active];
    if !current.floating {
        return Some(current.id);
    }

    tabs.last_docked
        .filter(|id| tabs.tabs.iter().any(|tab| tab.id == *id && !tab.floating))
        .or_else(|| tabs.tabs.iter().find(|tab| !tab.floating).map(|tab| tab.id))
}

pub(crate) fn toggle_float(app: &mut MaterialCraftApp, id: usize) -> bool {
    let Some(tab) = app.view_tabs.tabs.iter_mut().find(|tab| tab.id == id) else { return false };
    tab.floating = !tab.floating;
    tab.maximized = false;
    if !tab.floating {
        app.ui.dock.graph_detached = false;
        app.view_tabs.last_docked = Some(id);
        activate(app, id);
        app.ui.dock.focus(Panel::Graph);
    } else if docked_id(app).is_none() {
        app.ui.dock.graph_detached = app.ui.dock.hide_graph();
    }

    true
}

pub(crate) fn maximized(app: &MaterialCraftApp, id: usize) -> bool {
    app.view_tabs.tabs.iter().any(|tab| tab.id == id && tab.maximized)
}

pub(crate) fn toggle_maximized(app: &mut MaterialCraftApp, id: usize) -> bool {
    let Some(tab) = app.view_tabs.tabs.iter_mut().find(|tab| tab.id == id) else { return false };
    tab.maximized = !tab.maximized;
    true
}

/// A hidden tab needs only its saved camera, navigation and selection.
pub(crate) fn release_hidden_previews(app: &mut MaterialCraftApp) {
    if app.graph.overview.is_some() && (app.function_editor.is_none() || (!app.ui.dock.is_shown(Panel::Graph) && !is_floating(app, app.view_tabs.active_id())))
    {
        app.graph.overview = None;
    }
    if !multiple(app) {
        return;
    }

    let visible = docked_id(app).filter(|_| app.ui.dock.is_shown(Panel::Graph));
    for tab in &mut app.view_tabs.tabs {
        if !tab.floating && Some(tab.id) != visible {
            tab.preview = None;
        }
    }
}

/// Draw the active view against the editing session. An inactive, visible canvas reads a cached
/// snapshot so repainting another window cannot finish a drag, select a node, or restart a cook.
/// The host requests activation on input before dispatching that input to the live editor.
pub(crate) fn show_in(app: &mut MaterialCraftApp, id: usize, focused: bool, draw: impl FnOnce(&mut MaterialCraftApp)) {
    if focused && !activate(app, id) {
        return;
    }

    if app.view_tabs.active_id() == id {
        draw(app);
        return;
    }

    let Some(tab) = app.view_tabs.tabs.iter_mut().find(|tab| tab.id == id) else { return };
    let generations = [app.session.revision(), app.session.library_generation(), app.session.preview_generation()];
    if tab.preview.as_ref().is_none_or(|(held, _)| *held != generations) {
        let Some(view) = tab.saved.as_ref() else { return };
        let documents: Vec<_> = view.graphs.iter().map(|graph| graph.target.document).collect();
        let Ok(snapshot) = app.session.graph_view_snapshot(view.graph, &documents) else { return };

        let mut preview = if let Some((_, mut previous)) = tab.preview.take() {
            previous.session = snapshot;
            previous.ui.prefs.clone_from(&app.ui.prefs);
            previous.graph = Default::default();
            previous
        } else {
            Box::new(MaterialCraftApp::headless(snapshot, app.ui.clone()))
        };

        preview.view_tabs.tabs[0].id = id;
        view.clone().restore(&mut preview);
        tab.preview = Some((generations, preview));
    }

    if let Some((_, preview)) = &mut tab.preview {
        // A brightness or accent change does not advance the document's preview generation.
        if preview.ui.prefs.appearance != app.ui.prefs.appearance {
            preview.ui.prefs.appearance.clone_from(&app.ui.prefs.appearance);
        }
        preview.ui.prefs.accent = app.ui.prefs.accent;
        draw(preview);
    }
}

pub(crate) fn tabs(app: &MaterialCraftApp) -> Vec<(usize, String, bool)> {
    app.view_tabs
        .tabs
        .iter()
        .filter_map(|tab| {
            let graph = tab.root(app).get(&app.session).ok()?;
            Some((tab.id, graph.display_name().to_owned(), tab.saved.is_none()))
        })
        .collect()
}

pub(crate) fn inspect(app: &MaterialCraftApp) -> Value {
    let packages = app.session.open_packages();
    let views = app.view_tabs.tabs.iter().filter_map(|tab| {
        if !tab.floating && !app.ui.dock.is_open(Panel::Graph) {
            return None;
        }

        let target = tab.graph(app);
        let root = tab.root(app);
        let graph = target.get(&app.session).ok()?;
        let modified = packages.iter().find(|package| package.0 == target.document)?.3;
        let (function, pattern) = match &tab.saved {
            Some(view) => (view.function.as_ref(), view.pattern.as_ref()),
            None => (app.function_editor.as_ref(), app.pattern_editor.as_ref()),
        };

        Some(json!({
            "id": tab.id, "active": tab.saved.is_none(), "pinned": tab.pinned, "floating": tab.floating,
            "document": target.document, "graph": target.graph, "name": graph.name, "path": graph.sbs_path(), "modified": modified,
            "rootDocument": root.document, "rootGraph": root.graph, "label": root.get(&app.session).ok()?.display_name(),
            "embeddedFunction": function.and_then(|editor| editor.command_target()), "pattern": pattern.map(|editor| editor.node)
        }))
    });

    Value::Array(views.collect())
}

pub(crate) fn duplicate_current(app: &mut MaterialCraftApp) -> bool {
    if app.session.graph().is_err() || !app.session.has_package() {
        return false;
    }

    crate::edit_commit::flush_pending_text(app);
    super::view_export::cancel(app);
    let saved = SavedGraphView::capture(app);
    let opened = append(&mut app.view_tabs, saved);
    if opened {
        app.ui.dock.graph_detached = false;
        app.ui.dock.focus(Panel::Graph);
    }

    opened
}

fn append(tabs: &mut ViewTabs, saved: SavedGraphView) -> bool {
    let Some(next) = tabs.next_id.checked_add(1) else { return false };
    tabs.tabs[tabs.active].saved = Some(saved);
    tabs.active = tabs.tabs.len();
    tabs.tabs.push(GraphViewTab::new(tabs.next_id));
    tabs.last_docked = Some(tabs.next_id);
    tabs.next_id = next;
    true
}

/// An internal tab switch or breadcrumb jump navigates the current view even when it is pinned.
pub(super) fn navigate(app: &mut MaterialCraftApp, command: &str, params: Value) -> Option<Value> {
    let previous = std::mem::replace(&mut app.view_tabs.navigating, true);
    let result = app.run(command, params);
    app.view_tabs.navigating = previous;
    result
}

pub(crate) fn activate(app: &mut MaterialCraftApp, id: usize) -> bool {
    let Some(index) = app.view_tabs.tabs.iter().position(|tab| tab.id == id) else { return false };
    if index == app.view_tabs.active {
        return true;
    }

    crate::edit_commit::flush_pending_text(app);
    let Some(view) = app.view_tabs.tabs[index].saved.take() else { return false };
    super::view_export::cancel(app);
    let before = SavedGraphView::capture(app);
    if view.graph != GraphTarget::active(&app.session)
        && navigate(app, "graph.open", json!({"document":view.graph.document,"graph":view.graph.graph})).is_none()
    {
        app.view_tabs.tabs[index].saved = Some(view);
        return false;
    }

    let tabs = &mut app.view_tabs;
    tabs.tabs[tabs.active].saved = Some(before);
    tabs.tabs[index].preview = None;
    tabs.active = index;
    if !tabs.tabs[index].floating {
        tabs.last_docked = Some(id);
    }
    view.restore(app);
    true
}

pub(crate) fn close(app: &mut MaterialCraftApp, id: usize) -> bool {
    let Some(index) = app.view_tabs.tabs.iter().position(|tab| tab.id == id) else { return false };
    if app.view_tabs.tabs.len() == 1 {
        return false;
    }

    if index == app.view_tabs.active {
        let document = app.view_tabs.tabs[index].graph(app).document;
        let mut candidates = app.view_tabs.tabs[index + 1..].iter().chain(app.view_tabs.tabs[..index].iter().rev());
        let Some(next) = candidates.clone().find(|tab| tab.graph(app).document == document).or_else(|| candidates.next()) else { return false };
        if !activate(app, next.id) {
            return false;
        }
    }

    app.view_tabs.tabs.remove(index);
    if index < app.view_tabs.active {
        app.view_tabs.active -= 1;
    }

    if docked_id(app).is_none() && app.ui.dock.is_open(Panel::Graph) {
        app.ui.dock.graph_detached = app.ui.dock.hide_graph();
    }

    true
}

pub(crate) fn reveal(app: &mut MaterialCraftApp) {
    if app.ui.dock.graph_detached {
        let id = app.view_tabs.active_id();
        toggle_float(app, id);
    } else {
        app.ui.dock.focus(Panel::Graph);
    }
}

pub(crate) fn enabled(app: &MaterialCraftApp, command: &str) -> Option<bool> {
    match command {
        "graph.tab.next" | "graph.tab.previous" | "graph.tab.close" => Some(app.view_tabs.tabs.len() > 1),
        "ui.graph.openTab" => Some(app.session.has_package() && app.session.graph().is_ok()),
        _ => None,
    }
}

pub(crate) fn ui_command(app: &mut MaterialCraftApp, ctx: &egui::Context, command: &str, params: &Value) -> Option<Result<Value, String>> {
    let index = |key| params.get(key).and_then(Value::as_u64).and_then(|id| usize::try_from(id).ok());
    let success = match command {
        "ui.graph.openTab" => {
            let depth = index("breadcrumb");
            if params.get("breadcrumb").is_some() && depth.is_none() {
                return Some(Err("breadcrumb must be a nonnegative index".into()));
            }

            super::graph_header::open_tab(app, ctx, depth)
        }
        "ui.graph.activateTab" => index("tab").is_some_and(|id| activate(app, id)),
        _ => return None,
    };

    Some(if success { Ok(json!({"tab":app.view_tabs.active_id()})) } else { Err("no such graph tab or breadcrumb".into()) })
}

pub(crate) fn run(app: &mut MaterialCraftApp, command: &str, parameters: &Value) -> Option<Result<Value, String>> {
    let forward = match command {
        "graph.tab.next" => Some(true),
        "graph.tab.previous" => Some(false),
        "graph.tab.close" => None,
        _ => return None,
    };

    let tabs = &app.view_tabs;
    if tabs.tabs.len() < 2 {
        return Some(Err("no other graph tab is open; the last tab stays open".into()));
    }

    if let Some(forward) = forward {
        let count = tabs.tabs.len();
        let index = if forward { (tabs.active + 1) % count } else { (tabs.active + count - 1) % count };
        let id = tabs.tabs[index].id;
        return Some(if activate(app, id) {
            Ok(json!({"tab":id,"document":app.session.document_id,"graph":app.session.graph}))
        } else {
            Err("the graph tab is no longer available".into())
        });
    }

    let id = if let Some(id) = parameters.get("tab") {
        id.as_u64().and_then(|id| usize::try_from(id).ok())
    } else if parameters.get("document").is_some() || parameters.get("graph").is_some() {
        let resolved = GraphTarget::resolve(&app.session, parameters);
        match resolved {
            Ok(target) => std::iter::once(&tabs.tabs[tabs.active]).chain(&tabs.tabs).find(|tab| tab.graph(app) == target).map(|tab| tab.id),
            Err(error) => return Some(Err(error.to_string())),
        }
    } else {
        Some(tabs.active_id())
    };

    Some(if id.is_some_and(|id| close(app, id)) { Ok(json!({"tabs":app.view_tabs.tabs.len()})) } else { Err("no such graph tab".into()) })
}

/// Reconcile inactive documents on structural edits. Removing a parent also removes views that depended on that parent.
pub(crate) fn reconcile(app: &mut MaterialCraftApp, command: &str) {
    let tabs = &mut app.view_tabs;
    if tabs.tabs.len() < 2 {
        return;
    }

    if !matches!(
        command,
        "graph.rename" | "graph.duplicate" | "graph.delete" | "edit.undo" | "edit.redo" | "file.reload" | "file.open" | "file.new" | "explorer.paste"
    ) && !command.starts_with("package.")
        && !command.starts_with("folder.")
    {
        return;
    }

    let active = tabs.active_id();
    let reload = (command == "file.reload").then_some(app.session.document_id);
    tabs.tabs.retain_mut(|tab| tab.saved.as_mut().is_none_or(|view| view.refresh(&app.session, reload)));
    tabs.active = tabs.tabs.iter().position(|tab| tab.id == active).unwrap_or(0);
}

/// Capture the old view before the engine switches or removes its graph.
pub(crate) fn before_edit(app: &MaterialCraftApp, command: &str) -> Option<GraphViewBeforeEdit> {
    if !app.view_tabs.navigating
        && app.view_tabs.pinned(app.view_tabs.active_id())
        && matches!(command, "graph.open" | "graph.duplicate" | "package.activate" | "file.new" | "file.newPackage" | "file.open")
    {
        return Some(GraphViewBeforeEdit::Navigation(SavedGraphView::capture(app)));
    }

    (multiple(app) && matches!(command, "graph.delete" | "folder.remove" | "package.close" | "file.reload"))
        .then(|| GraphViewBeforeEdit::Structural(SavedGraphView::capture(app)))
}

pub(crate) fn after_edit(app: &mut MaterialCraftApp, command: &str, before: Option<GraphViewBeforeEdit>) {
    if matches!(command, "graph.open" | "file.open" | "file.new" | "file.newPackage") && !app.ui.dock.is_open(Panel::Graph) {
        app.ui.dock.focus(Panel::Graph);
    }

    let Some(before) = before else { return };
    let mut before = match before {
        GraphViewBeforeEdit::Navigation(view) => {
            if view.graph != GraphTarget::active(&app.session) || view.function.is_some() || view.pattern.is_some() || !view.parents.is_empty() {
                super::view_export::cancel(app);
                let tabs = &mut app.view_tabs;
                if let Some(next) = tabs.tabs.iter().rposition(|tab| !tab.pinned && !tab.floating) {
                    tabs.tabs[tabs.active].saved = Some(view);
                    tabs.active = next;
                    tabs.tabs[next].saved = None;
                    tabs.tabs[next].preview = None;
                    tabs.last_docked = Some(tabs.tabs[next].id);
                } else {
                    append(tabs, view);
                }

                if app.ui.dock.graph_detached {
                    app.ui.dock.graph_detached = false;
                    app.ui.dock.focus(Panel::Graph);
                }
            }
            return;
        }
        GraphViewBeforeEdit::Structural(view) => view,
    };

    let reload = (command == "file.reload").then_some(app.session.document_id);
    if before.refresh(&app.session, reload) {
        if before.graph == GraphTarget::active(&app.session) {
            before.restore(app);
        }
    } else if app.view_tabs.tabs.len() > 1 {
        close(app, app.view_tabs.active_id());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_engine::{
        PreviewCook,
        core::OutputFormat,
        eval::NodeOutput,
        image::{Image, Kind},
        nodes::atomic::MaterialImage,
    };
    use std::sync::Arc;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn reloading_two_views_of_one_graph_does_not_select_the_replacement_node() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("replacement.mcraft");
        let mut replacement = materialcraft_engine::new_session();
        let other = replacement.graph_mut().unwrap().add_node("blur", [0.0; 2]);
        materialcraft_engine::commands::execute_request(&mut replacement, "file.saveAs", &json!({"path": path})).unwrap();

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), Default::default());
        let original = app.session.graph_mut().unwrap().add_node("uniform", [0.0; 2]);
        assert_eq!(original, other);
        app.session.path = Some(path.display().to_string());
        app.run("graph.select", json!({"ids": [original]})).unwrap();
        let first = app.view_tabs.active_id();
        assert!(duplicate_current(&mut app));

        app.run("file.reload", json!({})).unwrap();
        let active = app.session.selection.clone();
        assert!(activate(&mut app, first));

        assert!(active.is_empty() && app.session.selection.is_empty(), "active {active:?}, restored {:?}", app.session.selection);
    }

    #[test]
    fn hidden_tabs_release_their_last_host_and_device_outputs() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), Default::default());
        let ctx = egui::Context::default();
        MaterialCraftApp::install_headless_runtime(&ctx, None).unwrap();
        app.cooker.suspended = true;
        app.session.graph_mut().unwrap().size = [4; 2];
        let node = app.session.graph_mut().unwrap().add_node("uniform", [0.0; 2]);
        let mut outputs = Vec::new();

        for size in [128, 256, 512] {
            let docked = app.view_tabs.active_id();
            assert!(duplicate_current(&mut app));
            let detached = app.view_tabs.active_id();
            assert!(toggle_float(&mut app, detached));
            assert!(activate(&mut app, docked));
            assert!(activate(&mut app, detached));
            assert_eq!(docked_id(&app), Some(docked));

            let host = Image::filled(size, size, Kind::Color, [0.5; 4]);
            let device = Arc::new(MaterialImage::new([size; 2], Kind::Color, OutputFormat::F32, Arc::new(crate::lost_plane::LostPlane), || None));
            let (pixels, bytes, _) = host.pixel_allocation();
            outputs.push((pixels, bytes, Arc::downgrade(&device)));
            let mut cooked = app.session.cook_full(app.session.graph);
            cooked.nodes.get_mut(&node).unwrap().outputs = Arc::new(vec![NodeOutput::Image(host), NodeOutput::Device(device)]);
            app.session.accept_preview(PreviewCook { graph: app.session.graph, cooked, ..Default::default() });
            show_in(&mut app, docked, false, |preview| {
                assert_eq!(preview.session.cooked.image(node, 0).unwrap().width(), size);
            });

            assert!(toggle_float(&mut app, detached));
            app.session.accept_preview(PreviewCook { graph: app.session.graph, ..Default::default() });
            app.step(&ctx);
        }

        let retained: usize = outputs.iter().filter(|(host, _, _)| host.upgrade().is_some()).map(|(_, bytes, _)| bytes).sum();
        let devices = outputs.iter().filter(|(_, _, device)| device.upgrade().is_some()).count();
        eprintln!("hidden tabs={} retained host bytes={retained} retained device handles={devices}", outputs.len());
        assert_eq!((retained, devices), (0, 0));
    }

    #[test]
    fn inactive_canvas_follows_appearance_changes_without_a_new_cook() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), Default::default());
        let first = app.view_tabs.active_id();
        assert!(duplicate_current(&mut app));
        assert!(toggle_float(&mut app, first));
        show_in(&mut app, first, false, |_| {});

        let (theme, mode) = crate::theme::Brightness::Light.choice();
        app.ui.prefs.appearance.theme = Some(theme);
        app.ui.prefs.appearance.mode = Some(mode);
        app.ui.prefs.accent = crate::theme::Accent::Green;
        let mut seen = None;
        show_in(&mut app, first, false, |preview| {
            seen = Some((preview.ui.prefs.appearance.clone(), preview.ui.prefs.accent));
        });
        assert_eq!(seen, Some((app.ui.prefs.appearance.clone(), app.ui.prefs.accent)));
    }

    #[test]
    fn visible_inactive_canvas_picks_up_a_new_cook_without_an_edit() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), Default::default());
        app.session.graph_mut().unwrap().size = [4; 2];
        let node = app.session.graph_mut().unwrap().add_node("uniform", [0.0; 2]);
        let first = app.view_tabs.active_id();
        assert!(duplicate_current(&mut app));
        assert!(toggle_float(&mut app, first));
        show_in(&mut app, first, false, |preview| assert!(preview.session.cooked.image(node, 0).is_none()));

        let cooked = app.session.cook_full(app.session.graph);
        app.session.accept_preview(PreviewCook { graph: app.session.graph, cooked, ..Default::default() });

        show_in(&mut app, first, false, |preview| assert!(preview.session.cooked.image(node, 0).is_some()));
    }
}

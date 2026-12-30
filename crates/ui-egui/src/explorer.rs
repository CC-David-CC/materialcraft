//! The package tree, its graphs, inputs, outputs and resources

use craft_behavior::IconId;
use craft_ui::{
    buttons::{IconButton, PopupMark},
    contract::{Gap, PopupKind, Props as _, Show as _, ShowContainer as _},
    layout_components::Stack,
    menu::MenuItem,
    primitives::IconSpec,
};
use egui::Ui;

mod actions;
mod context_menu;
mod explorer_state;
mod explorer_target;
mod explorer_tree;
mod graph_warnings;
mod read_only_package;
pub(crate) use actions::is_package_file;
pub(crate) use context_menu::target as row_target;
pub use explorer_state::ExplorerState;
pub use explorer_target::ExplorerTarget;
pub(crate) use explorer_tree::package_row_name;
use serde_json::json;

use crate::MaterialCraftApp;
use crate::i18n::tr;

/// True when the package `document` is one of MaterialCraft's bundled library packages, which cannot be saved over.
pub(crate) fn bundled(app: &MaterialCraftApp, ctx: &egui::Context, document: u64) -> bool {
    if document == app.session.document_id {
        return app.session.has_package() && app.session.path.as_deref().is_some_and(|path| read_only_package::ReadOnlyPackage::for_path(ctx, path));
    }

    app.session
        .open_packages()
        .into_iter()
        .any(|(id, _, path, _)| id == document && path.is_some_and(|path| read_only_package::ReadOnlyPackage::for_path(ctx, path)))
}

fn requires_writable_package(command: &str) -> bool {
    matches!(command, "file.save" | "file.importBitmap" | "file.importVector")
}

/// Shared availability for Explorer commands added to both the menu and its automation path.
pub(crate) fn unavailable_reason(app: &MaterialCraftApp, ctx: &egui::Context, target: &ExplorerTarget, command: &str) -> Option<&'static str> {
    if requires_writable_package(command) && bundled(app, ctx, target.document()) {
        return Some(read_only_package::READ_ONLY_HINT);
    }

    if command == crate::menus::EXPLORER_EXPORT_MATERIALX {
        let has_material_graph = match target {
            ExplorerTarget::Graph { document, index } => {
                app.session.package(*document).ok().and_then(|package| package.graphs.get(*index)).is_some_and(|graph| graph.function.is_none())
            }
            _ => false,
        };

        if !has_material_graph {
            return Some("MaterialX export requires a material graph");
        }
    }

    None
}

/// Inspects the graph in the Properties panel.
fn inspect_graph(app: &mut MaterialCraftApp, target: materialcraft_engine::GraphTarget) {
    crate::view3d::uninspect(app);
    app.begin_inspection();
    app.inspected_graph = Some(target);
    app.ui.dock.reveal(crate::docking::Panel::Properties);
}

/// Inspects the folder in the Properties panel.
fn inspect_folder(app: &mut MaterialCraftApp, target: (u64, String)) {
    crate::view3d::uninspect(app);
    app.begin_inspection();
    app.inspected_folder = Some(target);
    app.ui.dock.reveal(crate::docking::Panel::Properties);
}

/// Picking a resource keeps the current graph, preview and active package intact.
fn inspect_resource(app: &mut MaterialCraftApp, target: (u64, String)) {
    crate::view3d::uninspect(app);
    app.begin_inspection();
    app.inspected_resource = Some(target);
    app.ui.dock.reveal(crate::docking::Panel::Properties);
}

/// Inspects the package in the Properties panel.
fn inspect_package(app: &mut MaterialCraftApp, document: u64) {
    // Picking the package again also ends a 3D view part shown in Properties
    crate::view3d::uninspect(app);
    app.begin_inspection();
    app.inspected_package = Some(document);
    app.ui.dock.focus(crate::docking::Panel::Properties);
}

/// Selects the node `node` of graph `index` in its package, opening that graph first when it is not the open one.
/// Returns false when the package or the graph could not be opened.
fn select_node(app: &mut MaterialCraftApp, document: u64, index: usize, node: materialcraft_engine::core::NodeId) -> bool {
    let shown = (app.session.document_id, app.session.graph);
    if !actions::activate(app, document) {
        return false;
    }

    if index != app.session.graph && app.run("graph.open", json!({"graph": index})).is_none() {
        return false;
    }

    // Picking a port preserves the camera even across packages
    // Only activation centres the port
    if (app.session.document_id, app.session.graph) != shown {
        app.graph.keep_camera(index);
    }

    app.pattern_editor = None;
    app.clear_inspection();

    // Picking the same port again must also end a 3D inspection
    crate::view3d::uninspect(app);
    app.function_editor = None;

    // Closing embedded editors directs annotation commands to the material graph
    crate::annotation::activate(app, materialcraft_engine::AnnotationTarget::Graph);
    app.run("graph.annotation.select", json!({}));

    // Clear wires too so Delete removes only the selected node
    app.graph.selected_wires = Default::default();
    app.run("graph.select", json!({"ids": [node.0]}));
    app.graph.inspected_node = Some(node);
    app.ui.dock.focus(crate::docking::Panel::Properties);
    true
}

fn pick_node(app: &mut MaterialCraftApp, document: u64, graph: usize, node: materialcraft_engine::core::NodeId) -> bool {
    let target = materialcraft_engine::GraphTarget { document, graph };
    if target != materialcraft_engine::GraphTarget::active(&app.session)
        && target.get(&app.session).is_ok_and(|graph| graph.node(node).is_ok_and(|node| node.def == "output"))
    {
        crate::properties::inspect_owner(app, target, crate::properties::OwnerProperties::Material(node));
        return true;
    }

    select_node(app, document, graph, node)
}

/// Selects the row as a click does.
pub(crate) fn select(app: &mut MaterialCraftApp, target: ExplorerTarget) {
    match &target {
        ExplorerTarget::Graph { document, index } => inspect_graph(app, materialcraft_engine::GraphTarget { document: *document, graph: *index }),
        ExplorerTarget::Folder { document, path } => inspect_folder(app, (*document, path.clone())),
        ExplorerTarget::Package { document } => inspect_package(app, *document),
        ExplorerTarget::Node { document, graph, node } => {
            pick_node(app, *document, *graph, *node);
        }
        ExplorerTarget::Resource { document, name } => inspect_resource(app, (*document, name.clone())),
    }
    app.ui.explorer.selected = Some(target);
}

/// True when the target is in the open package.
pub(crate) fn exists(app: &MaterialCraftApp, target: &ExplorerTarget) -> bool {
    app.session.package(target.document()).is_ok_and(|package| match target {
        ExplorerTarget::Folder { path, .. } => package.folder_paths().contains(path),
        _ => target.name(package).is_some(),
    })
}

/// Runs a row-menu command on the target, refusing one the row does not offer. It refuses
/// `graph.rename` and `folder.rename` with a message that points to `ui.explorer.rename`.
pub(crate) fn invoke(app: &mut MaterialCraftApp, ctx: &egui::Context, target: ExplorerTarget, command: &str) -> Result<(), String> {
    if matches!(command, "graph.rename" | "folder.rename") {
        return Err("rename is typed in place: use ui.explorer.rename".to_string());
    }

    if !context_menu::offers(&target, command) {
        return Err(format!("the row does not offer {command}"));
    }

    if let Some(reason) = unavailable_reason(app, ctx, &target, command) {
        return Err(reason.to_string());
    }

    actions::invoke(app, target, command);
    Ok(())
}

/// The path of the graph a Graph row shows, which the row menu's commands carry.
pub(crate) fn graph_path(app: &MaterialCraftApp, target: &ExplorerTarget) -> Option<String> {
    let ExplorerTarget::Graph { document, index } = target else { return None };
    app.session.package(*document).ok()?.graphs.get(*index).map(materialcraft_engine::core::Graph::sbs_path)
}

/// The commands of `target`'s row menu, for the command states.
pub(crate) fn row_commands(app: &MaterialCraftApp, target: &ExplorerTarget) -> Vec<craft_keymap::CommandRef> {
    context_menu::commands(target, graph_path(app, target).as_deref())
}

/// `target` where its graph is now, found by the graph `path` the row's command carried: `None` once no graph has it.
fn current(app: &MaterialCraftApp, target: ExplorerTarget, path: Option<&str>) -> Option<ExplorerTarget> {
    let (ExplorerTarget::Graph { document, .. }, Some(path)) = (&target, path) else { return Some(target) };
    let index = app.session.package(*document).ok()?.graphs.iter().position(|graph| graph.sbs_path() == path)?;
    Some(ExplorerTarget::Graph { document: *document, index })
}

/// Runs the Explorer row command `command` its menu fired with `params` on `target`: Rename opens the row's in-place
/// editor, every other row runs through [`invoke`]. A graph row's command acts on the graph whose path it carries, and
/// on none once that graph is gone.
pub(crate) fn fired(app: &mut MaterialCraftApp, ctx: &egui::Context, target: ExplorerTarget, command: &str, params: &serde_json::Value) {
    let Some(target) = current(app, target, context_menu::graph_path(params)) else {
        log::warn!("the graph the row menu named is gone: {command} not run");
        return;
    };

    if matches!(command, "graph.rename" | "folder.rename") && context_menu::offers(&target, command) {
        craft_ui::contract::request_rename(ctx, explorer_tree::list_id(), &target);
        return;
    }

    if let Err(error) = invoke(app, ctx, target, command) {
        log::warn!("{error}");
    }
}

/// Only an inactive selection needs a package target to activate before saving.
pub(crate) fn inactive_package_save(app: &MaterialCraftApp) -> Option<(u64, craft_keymap::CommandRef)> {
    let document = app.ui.explorer.selected.as_ref()?.document();
    if document == app.session.document_id || app.session.package(document).is_err() {
        return None;
    }

    Some((document, context_menu::package_save(document)?))
}

/// The shared List lends Enter, F2 and Delete to a hovered tree. Give replacements the
/// same reach, even when opening a graph has moved keyboard focus back to the canvas.
pub(crate) fn route_row_keys(app: &mut MaterialCraftApp, ctx: &egui::Context, raw: &mut egui::RawInput) {
    use craft_ui::runtime::focus;

    const ROWS: [&str; 3] = ["ui.explorer.openRow", "ui.explorer.renameRow", "ui.explorer.removeRow"];
    if app.ui.explorer.selected.is_none()
        || !raw.events.iter().any(|event| matches!(event, egui::Event::Key { pressed: true, .. }))
        || !ROWS.iter().any(|id| app.ui.shortcut_overrides.get(id).is_some())
        || !app.ui.dock.is_open(crate::docking::Panel::Explorer)
    {
        return;
    }

    let stop = focus::focused_rec(ctx).map(|rec| rec.stop);
    if stop.as_ref().is_some_and(|stop| stop.text)
        || (app.ui.dock.hovered != Some(crate::docking::Panel::Explorer) && !stop.is_some_and(|stop| stop.id == explorer_tree::list_id()))
        || focus::keyboard_in_menu(ctx)
        || crate::shell::modality::Modality::capture(app, ctx).is_blocked()
    {
        return;
    }

    let platform = craft_ui::runtime::windows::os_of(ctx);

    // Scoped bindings handle keys after a click on the newly selected row
    let mut after_press = false;
    raw.events.retain(|event| {
        after_press |= matches!(event, egui::Event::PointerButton { pressed: true, .. });
        if after_press {
            return true;
        }

        let egui::Event::Key { key, modifiers, pressed: true, repeat, .. } = event else { return true };
        for id in ROWS {
            let Some(keys) = app.ui.shortcut_overrides.get(id) else { continue };
            if row_shortcut(app, id).is_some()
                && keys
                    .iter()
                    .filter_map(|key| craft_keymap::Binding::parse(key).ok())
                    .filter_map(|binding| binding.trigger.chord())
                    .any(|chord| craft_keymap::egui::matches(&chord, *key, modifiers, platform))
            {
                if !repeat {
                    crate::commands::run(app, ctx, &craft_keymap::CommandRef::new(id));
                }
                return false;
            }
        }
        true
    });
}

/// A row shortcut always needs an explicit selection. A highlighted open graph alone is insufficient.
pub(crate) fn row_shortcut(app: &MaterialCraftApp, id: &str) -> Option<(ExplorerTarget, &'static str)> {
    let target = app.ui.explorer.selected.as_ref()?;
    let action = match (id, target) {
        ("ui.explorer.openRow", ExplorerTarget::Graph { .. }) => "graph.open",
        ("ui.explorer.renameRow", ExplorerTarget::Graph { .. }) => "graph.rename",
        ("ui.explorer.renameRow", ExplorerTarget::Folder { .. }) if !target.is_resources_root() => "folder.rename",
        ("ui.explorer.removeRow", ExplorerTarget::Graph { .. }) => "graph.delete",
        ("ui.explorer.removeRow", ExplorerTarget::Folder { .. }) if !target.is_resources_root() => "folder.remove",
        _ => return None,
    };
    Some((target.clone(), action))
}

pub(crate) fn package_shortcut(id: &str) -> Option<&'static str> {
    match id {
        "ui.explorer.close" => Some("package.close"),
        "ui.explorer.reload" => Some("file.reload"),
        _ => None,
    }
}

/// Close a selected graph's tab without activating its package. The last view of the active graph
/// retains the normal guarded package close when it is the only tab.
pub(crate) fn run_package_shortcut(app: &mut MaterialCraftApp, action: &str) {
    let selected = app.ui.explorer.selected.as_ref();
    let document = selected.map_or(app.session.document_id, ExplorerTarget::document);
    if app.session.package(document).is_err() {
        return;
    }

    if action == "package.close"
        && let Some(ExplorerTarget::Graph { index, .. }) = selected
    {
        let target = materialcraft_engine::GraphTarget { document, graph: *index };
        if crate::graph::view_tabs::multiple(app) && crate::graph::view_tabs::has_target(app, target) {
            if app.run("graph.tab.close", json!({"document":document, "graph":index})).is_some() {
                app.toast_only(tr("Graph tab closed").to_owned(), false);
            }
            return;
        }
    }

    if action == "file.reload" && !app.session.open_packages().iter().any(|(id, _, path, _)| *id == document && path.is_some()) {
        app.toast(tr("Save the package before reloading it"), true);
        return;
    }

    actions::invoke(app, ExplorerTarget::Package { document }, action);
}

/// Save the highlighted package and offer the working export commands.
fn toolbar(app: &MaterialCraftApp, ui: &mut Ui) {
    let has_package = app.session.has_package();

    crate::toolbar::section(ui, "Explorer tools").show(ui, |ui, _| {
        let (document, save) = inactive_package_save(app).unwrap_or_else(|| (app.session.document_id, craft_keymap::CommandRef::new("file.save")));
        let saveable = has_package && !bundled(app, ui.ctx(), document);

        IconButton::command(IconSpec::svg(IconId::new("save")), save).tooltip(tr("Save selected element")).enabled(saveable).show(ui);
        export_menu(ui, has_package);
    });
}

/// The Export button and its menu of the ways to export the open package's material.
fn export_menu(ui: &mut Ui, has_package: bool) {
    let name = tr("Export menu");
    let export = IconButton::new(IconSpec::svg(IconId::new("export"))).label(name).tooltip(name).enabled(has_package);
    let button = if has_package { crate::toolbar::menu_tool(ui, export) } else { export.popup(PopupKind::Menu).popup_mark(PopupMark::Menu) };
    let opener = button.show(ui);

    // Measurement must preserve the open menu and its shortcuts
    if !craft_ui::runtime::measure::effect(ui.ctx(), "Explorer export menu") {
        return;
    }

    crate::toolbar::dropdown::show(ui, name, &opener.response, |ui| {
        for command in EXPORT_COMMANDS {
            MenuItem::command(command).show(ui);
        }
    });
}

/// What the Export menu lists: the commands of the File menu's export rows.
const EXPORT_COMMANDS: [&str; 3] = ["ui.export", "file.exportMaterial", "file.sendToTextureCraft"];

/// Draw open packages and dispatch selection, resource and context-menu actions.
pub fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let mut output = None;
    Stack::new().fill().gap(Gap::None).show(ui, |ui, _| {
        toolbar(app, ui);
        crate::toolbar::content_divider(ui, ui.available_rect_before_wrap());
        output = Stack::new()
            .fill()
            .command_scope(crate::commands::EXPLORER_SCOPE)
            .show(ui, |ui, _| crate::docking::list_body(ui, |ui| explorer_tree::show(app, ui)))
            .inner;
    });

    let Some(output) = output else { return };

    if let Some(target) = output.inspected_graph {
        inspect_graph(app, target);
    }
    if let Some(target) = output.inspected_folder {
        inspect_folder(app, target);
    }
    if let Some(target) = output.inspected_resource {
        inspect_resource(app, target);
    }
    if let Some(document) = output.inspected_package {
        inspect_package(app, document);
    }
    if let Some((document, index, node)) = output.picked_node
        && !pick_node(app, document, index, node)
    {
        return;
    }

    if let Some((document, index, node)) = output.opened_node {
        if !select_node(app, document, index, node) {
            return;
        }

        app.run("view.2d", json!({"node": node.0}));
        app.ui.dock.focus(crate::docking::Panel::View2d);

        if app.session.graph().is_ok_and(|graph| graph.node(node).is_ok_and(|graph_node| graph_node.def == "output")) {
            app.graph.center_output = Some((materialcraft_engine::GraphTarget::active(&app.session), node));
            app.ui.dock.focus(crate::docking::Panel::Graph);
            ui.ctx().request_repaint();
        }
    }

    if let Some((target, parent)) = output.movement
        && actions::activate(app, target.document())
    {
        let mut parameters = target.parameters();
        parameters["parent"] = json!(parent);
        app.run("explorer.move", parameters);
    }
    if let Some((target, name)) = output.renamed {
        actions::rename(app, &target, &name);
    }

    if let Some((target, command)) = output.action {
        if command == "activate" {
            actions::activate(app, target.document());
        } else {
            actions::invoke(app, target, command);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{MaterialCraftApp, UiState};
    use egui::accesskit::Role;
    use egui_kittest::kittest::{By, NodeT as _, Queryable as _};
    use serde_json::json;

    /// The Explorer's row of the graph named `name`.
    fn row(name: &str) -> By<'_> {
        By::new().role(Role::TreeItem).label(name)
    }

    /// The menu row whose name starts with `label`; the name may go on with the row's shortcut text.
    fn menu_row<'h>(harness: &'h egui_kittest::Harness<'static, MaterialCraftApp>, label: &'h str) -> egui_kittest::Node<'h> {
        harness
            .query_all_by_label_contains(label)
            .find(|node| node.accesskit_node().role() == Role::MenuItem && node.accesskit_node().label().is_some_and(|name| name.starts_with(label)))
            .unwrap_or_else(|| panic!("no menu row named {label}"))
    }

    #[test]
    fn picking_the_same_graph_or_folder_replaces_a_camera_inspection() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let target = materialcraft_engine::GraphTarget::active(&app.session);
        super::inspect_graph(&mut app, target);
        crate::view3d::inspect(&mut app, crate::view3d::Subject::Camera);
        super::inspect_graph(&mut app, target);
        assert!(crate::view3d::inspected(&app).is_none());
        assert_eq!(app.inspected_graph, Some(target));
        let folder = (target.document, "Materials".to_owned());
        super::inspect_folder(&mut app, folder.clone());
        crate::view3d::inspect(&mut app, crate::view3d::Subject::Camera);
        super::inspect_folder(&mut app, folder.clone());
        assert!(crate::view3d::inspected(&app).is_none());
        assert_eq!(app.inspected_folder, Some(folder));
    }

    #[test]
    fn explorer_selection_fills_the_entire_tree_row() {
        fn full_row(shape: &egui::Shape, bounds: egui::Rect, accent: egui::Color32) -> bool {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| full_row(shape, bounds, accent)),
                egui::Shape::PaintChunk(shapes) => shapes.iter().any(|part| full_row(&part.shape, bounds, accent)),
                egui::Shape::Rect(r) => r.rect == bounds && r.fill == accent && r.corner_radius == egui::CornerRadius::ZERO,
                _ => false,
            }
        }

        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default());
        let graph = app.session.pkg.graphs[0].name.clone();
        app.run("file.new", json!({"folder": "", "kind": "material", "name": "Second", "template": "empty"})).unwrap();
        let mut harness = egui_kittest::Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
            app
        });
        harness.run_steps(4);

        harness.get(row(&graph)).click();
        harness.run_steps(3);

        let item = harness.get(row(&graph));
        assert_eq!(item.accesskit_node().is_selected(), Some(true));
        let accent = craft_ui::style::rgba_color(crate::appearance::graphite::ACCENT);
        assert!(harness.output().shapes.iter().any(|part| full_row(&part.shape, item.rect(), accent)));
    }

    /// A row of a graph's menu fires its command through the board with the right-clicked graph, not the open one, and
    /// its enabled state comes from the command states for that graph.
    #[test]
    fn an_explorer_menu_row_acts_on_the_right_clicked_row() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default());
        app.run("file.new", json!({"folder": "", "kind": "material", "name": "Second", "template": "empty"})).unwrap();
        let first = app.session.pkg.graphs[0].name.clone();
        let open = app.session.graph().unwrap().name.clone();
        assert_ne!(first, open, "the new graph is the open one");
        let mut harness = egui_kittest::Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
            app
        });
        harness.run();

        harness.get(row(&first)).click_secondary();
        harness.run_steps(3);
        assert!(menu_row(&harness, "Paste").accesskit_node().is_disabled(), "Paste waits for something copied");
        menu_row(&harness, "Remove").click();
        harness.run_steps(3);
        let names: Vec<String> = harness.state().session.pkg.graphs.iter().map(|graph| graph.name.clone()).collect();
        assert!(!names.contains(&first), "the right-clicked graph is removed");
        assert!(names.contains(&open), "the open graph stays");
    }

    #[test]
    fn explorer_ctrl_f4_closes_only_the_selected_graph_tab() {
        use crate::graph::view_tabs;
        use craft_host::target::Os;
        use egui::{Key, Modifiers};

        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
            craft_ui::testing::windows::set_os(&cc.egui_ctx, Os::Windows);
            let mut app = MaterialCraftApp::for_platform(materialcraft_engine::new_session(), UiState::default(), Os::Windows);
            app.run("graph.rename", json!({"name":"First"})).unwrap();
            // First and Third share a graph index in different packages
            for name in ["Second", "Third"] {
                assert!(view_tabs::duplicate_current(&mut app));
                app.run("file.new", json!({"name":name, "template":"empty", "newPackage":name == "Third"})).unwrap();
            }
            app
        });
        h.run_steps(6);
        let document = h.state().session.document_id;
        let first = By::new().role(Role::Tab).label("First - Graph");
        let second = By::new().role(Role::Tab).label("Second - Graph");
        let third = By::new().role(Role::Tab).label("Third - Graph");

        h.get(row("First")).click();
        h.run_steps(4);
        assert!(h.ctx.memory(|memory| memory.has_focus(super::explorer_tree::list_id())));
        assert_eq!(h.get(row("First")).accesskit_node().is_selected(), Some(true));
        assert_eq!(h.get(first.clone()).accesskit_node().is_selected(), Some(false));
        assert_eq!(h.get(third.clone()).accesskit_node().is_selected(), Some(true));

        h.key_press_modifiers(Modifiers::CTRL | Modifiers::COMMAND, Key::F4);
        h.run_steps(4);

        assert!(h.query(first).is_none());
        assert_eq!(h.get(second.clone()).accesskit_node().is_selected(), Some(false));
        assert_eq!(h.get(third.clone()).accesskit_node().is_selected(), Some(true));
        assert_eq!(h.state().session.document_id, document);
        assert!(h.state().unsaved.is_none());

        h.get(row("Third")).click();
        h.run_steps(4);
        h.key_press_modifiers(Modifiers::CTRL | Modifiers::COMMAND, Key::F4);
        h.run_steps(4);

        assert!(h.query(third).is_none());
        assert_eq!(h.get(second).accesskit_node().is_selected(), Some(true));
        assert!(h.state().unsaved.is_none());
        let session = &h.state().session;
        assert_eq!(session.package(document).unwrap().graph(0).unwrap().name, "Third");
        assert_eq!(session.pkg.graphs.iter().map(|graph| graph.name.as_str()).collect::<Vec<_>>(), ["First", "Second"]);
    }

    #[test]
    fn closing_from_the_explorer_asks_before_discarding_edits() {
        use craft_host::target::Os;
        use egui::{Key, Modifiers};
        for (os, key, modifiers) in [
            (Os::Mac, Key::W, Modifiers::MAC_CMD | Modifiers::COMMAND),
            (Os::Windows, Key::F4, Modifiers::CTRL | Modifiers::COMMAND),
            (Os::Linux, Key::F4, Modifiers::CTRL | Modifiers::COMMAND),
        ] {
            let mut harness = egui_kittest::Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(|cc| {
                MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
                craft_ui::testing::windows::set_os(&cc.egui_ctx, os);
                let mut app = MaterialCraftApp::for_platform(materialcraft_engine::new_session(), UiState::default(), os);
                app.run("graph.node.add", json!({"def": "uniform"})).unwrap();
                app
            });
            harness.run_steps(6);
            let graph = harness.state().session.pkg.graphs[0].name.clone();
            harness.get(row(&graph)).click();
            harness.run_steps(4);
            if os == Os::Mac {
                harness.key_press_modifiers(Modifiers::CTRL, key);
                harness.run_steps(3);
                assert!(harness.state().unsaved.is_none(), "Physical Control must not close a package");
            }
            harness.key_press_modifiers(modifiers, key);
            harness.run_steps(3);
            assert!(harness.state().unsaved.is_some(), "Close should prompt on {os:?}");
            assert!(harness.state().session.has_package());
        }
    }

    #[test]
    fn creating_a_folder_replaces_the_package_inspection() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let document = app.session.document_id;
        super::inspect_package(&mut app, document);

        super::actions::invoke(&mut app, super::ExplorerTarget::Package { document }, "folder.create");

        assert!(app.inspected_folder.is_some());
        assert!(app.inspected_package.is_none(), "ui.inspect must report only the current Explorer target");
    }

    #[test]
    fn explorer_input_and_output_rows_have_no_context_menu() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        for (def, label) in [("input_grayscale", "Mask input"), ("output", "Mask output")] {
            let id = app.run("graph.node.add", json!({"def":def})).unwrap()["id"].clone();
            app.run("graph.node.rename", json!({"id":id,"label":label})).unwrap();
        }
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
            app
        });
        h.run_steps(4);
        let menu_items = |h: &egui_kittest::Harness<'_, MaterialCraftApp>| h.query_all(By::new().role(Role::MenuItem)).count();
        let menu_bar = menu_items(&h);
        for label in ["Mask input", "Mask output"] {
            h.get(row(label)).click_secondary();
            h.run_steps(3);

            assert_eq!(menu_items(&h), menu_bar, "{label} opened a menu");
        }
    }

    #[test]
    fn explorer_row_override_leaves_enter_on_a_port() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let id = app.run("graph.node.add", json!({"def": "output", "at": [0, 0]})).unwrap()["id"].as_u64().unwrap();
        app.run("graph.node.rename", json!({"id": id, "label": "Port to preview"})).unwrap();
        app.run("graph.select", json!({"ids": []})).unwrap();
        app.ui.shortcut_overrides.insert("ui.explorer.openRow", vec!["F7".into()]);
        app.apply_prefs();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
            app
        });
        h.run_steps(4);
        let previous_preview = h.state().session.view2d.node;
        let node = materialcraft_engine::core::NodeId(id);

        h.get(row("Port to preview")).click();
        h.run_steps(4);

        assert_eq!(h.state().session.selection, [node], "picking the port selects its node");
        assert_eq!(h.state().session.view2d.node, previous_preview, "picking does not pin the 2D view");

        h.key_press(egui::Key::Enter);
        h.run_steps(4);

        assert_eq!(h.state().session.selection, [node]);
        assert_eq!(h.state().session.view2d.node, Some(node), "Enter activates the port even with the row shortcut overridden");
    }

    #[test]
    fn a_row_shortcut_after_a_click_in_one_batch_acts_on_the_clicked_graph() {
        use egui::{Event, Key, Modifiers, PointerButton};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.run("file.new", json!({"kind": "material", "name": "Second", "template": "empty"})).unwrap();
        let first = app.session.pkg.graphs[0].name.clone();
        let second = app.session.pkg.graphs[1].name.clone();
        app.ui.shortcut_overrides.insert("ui.explorer.removeRow", vec!["F10".into()]);
        app.apply_prefs();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
            app
        });
        h.run_steps(4);
        h.get(row(&first)).click();
        h.run_steps(8);
        let pos = h.get(row(&second)).rect().center();
        h.hover_at(pos);
        h.run_steps(2);
        let modifiers = Modifiers::NONE;
        h.input_mut().events.extend([
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers },
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers },
            Event::Key { key: Key::F10, physical_key: None, pressed: true, repeat: false, modifiers },
            Event::Key { key: Key::F10, physical_key: None, pressed: false, repeat: false, modifiers },
        ]);
        h.run_steps(8);
        let graphs = &h.state().session.pkg.graphs;
        assert!(graphs.iter().any(|graph| graph.name == first));
        assert!(!graphs.iter().any(|graph| graph.name == second));
    }

    #[test]
    fn explorer_row_overrides_replace_the_list_keys() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.run("file.new", json!({"kind": "material", "name": "Second", "template": "empty"})).unwrap();
        let first = app.session.pkg.graphs[0].name.clone();
        let count = app.session.pkg.graphs.len();
        let keys = &mut app.ui.shortcut_overrides;
        keys.insert("ui.explorer.openRow", vec!["F7".into()]);
        keys.insert("ui.explorer.renameRow", vec!["F8".into()]);
        keys.insert("ui.explorer.removeRow", vec!["F10".into()]);
        app.apply_prefs();
        let mut harness = egui_kittest::Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
            app
        });
        harness.run_steps(4);
        harness.get(row(&first)).click();
        harness.run_steps(8);

        let fields = |harness: &egui_kittest::Harness<'_, MaterialCraftApp>| harness.query_all(By::new().role(Role::TextInput)).count();
        let before = fields(&harness);
        for key in [egui::Key::Enter, egui::Key::F2, egui::Key::Delete] {
            harness.key_press(key);
            harness.run_steps(4);
        }
        assert_ne!(harness.state().session.graph, 0);
        assert_eq!(fields(&harness), before);
        assert_eq!(harness.state().session.pkg.graphs.len(), count);

        harness.key_press(egui::Key::F7);
        harness.run_steps(8);
        assert_eq!(harness.state().session.graph, 0);
    }

    /// A Remove the row menu fired on a graph removes that graph when an earlier graph went before the command ran,
    /// and nothing once the graph is gone.
    #[test]
    fn a_deferred_remove_follows_its_graph() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default());
        for name in ["Second", "Third"] {
            app.run("file.new", json!({"folder": "", "kind": "material", "name": name, "template": "empty"})).unwrap();
        }
        let names = |app: &MaterialCraftApp| app.session.pkg.graphs.iter().map(|graph| graph.name.clone()).collect::<Vec<_>>();
        let index = names(&app).iter().position(|name| name == "Second").unwrap();
        assert!(index > 0, "a graph comes before Second");
        let target = super::ExplorerTarget::Graph { document: app.session.document_id, index };
        let remove = super::row_commands(&app, &target).into_iter().find(|command| command.id == "graph.delete").unwrap();

        app.run("graph.delete", json!({"graph": 0})).unwrap();
        let count = app.session.pkg.graphs.len();
        let ctx = egui::Context::default();
        crate::menus::dispatch(&mut app, &ctx, &remove.id, &remove.params);
        assert!(!names(&app).contains(&"Second".to_owned()), "the clicked graph is removed");
        assert!(names(&app).contains(&"Third".to_owned()), "the graph that moved to its index stays");
        assert_eq!(app.session.pkg.graphs.len(), count - 1);

        crate::menus::dispatch(&mut app, &ctx, &remove.id, &remove.params);
        assert_eq!(app.session.pkg.graphs.len(), count - 1, "a gone graph removes nothing");
    }
}

use super::ExplorerTarget;
use crate::MaterialCraftApp;
use serde_json::json;

/// Activate the target package before dispatching its Explorer action.
pub(super) fn activate(app: &mut MaterialCraftApp, document: u64) -> bool {
    if document == app.session.document_id {
        return true;
    }

    app.run("package.activate", json!({"document": document})).is_some()
}

/// Dispatch an Explorer action using the selected item and its owning package.
pub(super) fn invoke(app: &mut MaterialCraftApp, target: ExplorerTarget, command: &str) {
    // Let Create activate the chosen package so Cancel leaves the current graph alone
    if let ("ui.newGraph", ExplorerTarget::Package { document }) = (command, &target) {
        crate::new_graph_dialog::open(app, materialcraft_engine::core::GraphKind::Material);
        app.ui.new_graph_package = Some(*document);
        return;
    }

    if command == "graph.resource.add" {
        let mut parameters = target.parameters();
        parameters["document"] = json!(target.document());
        if app.run(command, parameters).is_some() {
            app.clear_inspection();
        }
        return;
    }

    if !activate(app, target.document()) {
        return;
    }

    let Some(folder) = target.folder(&app.session.pkg) else { return };
    match command {
        "file.importBitmap" | "file.importVector" => {
            let folder = if target.is_resources() { folder.as_str() } else { "Resources" };
            crate::windows::import_resource_into(app, command == "file.importVector", folder);
        }
        "ui.newGraph" | "ui.newFunctionGraph" => {
            let (kind, name) = if command == "ui.newFunctionGraph" { ("function", "Untitled_Function_Graph_1") } else { ("material", "Untitled_Graph_1") };
            if app.run("file.new", json!({"folder": folder, "kind": kind, "name": name, "template": "empty"})).is_some() {
                app.ui.explorer.selected = Some(ExplorerTarget::Graph { document: target.document(), index: app.session.graph });
            }
        }
        "folder.create" => {
            if let Some(path) = app
                .run(command, json!({"parent": folder, "name": "Untitled_Folder_1"}))
                .and_then(|result| result.get("folder").and_then(|path| path.as_str()).map(str::to_string))
            {
                super::inspect_folder(app, (target.document(), path.clone()));
                app.ui.explorer.selected = Some(ExplorerTarget::Folder { document: target.document(), path });
            }
        }
        "explorer.paste" => {
            app.run(command, json!({"folder": folder}));
        }
        "package.close" | "file.reload" => {
            crate::unsaved::guard(app, crate::unsaved::Guarded::Package { document: target.document(), reload: command == "file.reload" })
        }
        "file.save" | "file.saveAs" | "file.saveCopyAs" | "file.exportMaterial" | "file.sendToTextureCraft" => {
            crate::windows::file_action(app, command);
        }
        crate::menus::EXPLORER_COMPUTE => compute_outputs(app, &target),
        crate::menus::EXPLORER_VIEW_OUTPUTS => {
            if let ExplorerTarget::Graph { index, .. } = target
                && app.run("view.3d.outputs", json!({"graph": index})).is_some()
            {
                app.ui.dock.focus(crate::docking::Panel::View3d);
            }
        }
        crate::menus::EXPLORER_EXPORT_OUTPUTS | crate::menus::EXPLORER_EXPORT_MATERIAL | crate::menus::EXPLORER_EXPORT_MATERIALX => {
            if let ExplorerTarget::Graph { index, .. } = target
                && (index == app.session.graph || app.run("graph.open", json!({"graph": index})).is_some())
            {
                let tab = match command {
                    crate::menus::EXPLORER_EXPORT_MATERIAL => crate::export::ExportTab::Mcmat,
                    crate::menus::EXPLORER_EXPORT_MATERIALX => crate::export::ExportTab::MaterialX,
                    _ => crate::export::ExportTab::FromGraph,
                };
                crate::export::open(app, tab);
            }
        }
        crate::menus::EXPLORER_SHOW_IN_FOLDER => show_in_folder(app),
        crate::menus::EXPLORER_OPEN_DEPENDENCIES => open_dependencies(app),
        _ => {
            app.run(command, target.parameters());
        }
    }
}

/// A dependency that is another package file on disk (not a library package or an unsaved one)
pub(crate) fn is_package_file(path: &str) -> bool {
    !path.starts_with("sbs://") && !path.starts_with("unsaved:") && !path.is_empty()
}

/// Cook the graph's outputs, or every graph of the package with outputs, at full size
fn compute_outputs(app: &mut MaterialCraftApp, target: &ExplorerTarget) {
    let graphs: Vec<usize> = match target {
        ExplorerTarget::Graph { index, .. } => vec![*index],
        _ => app.session.pkg.graphs.iter().enumerate().filter(|(_, graph)| graph.function.is_none()).map(|(index, _)| index).collect(),
    };
    let (mut milliseconds, mut errors) = (0.0, 0);
    for index in &graphs {
        let Some(result) = app.run("graph.cook", json!({"graph": index, "full": true})) else { return };
        milliseconds += result["ms"].as_f64().unwrap_or(0.0);
        errors += result["nodes"].as_array().map_or(0, |nodes| nodes.iter().filter(|node| !node["error"].is_null()).count());
    }
    let summary = crate::i18n::trf("Computed {count} graph(s) in {ms} ms", &[("count", &graphs.len()), ("ms", &format!("{milliseconds:.0}"))]);
    if errors > 0 {
        app.toast(format!("{summary}; {}", crate::i18n::trf("{count} node(s) failed: see the graph", &[("count", &errors)])), true);
    } else {
        app.toast(summary, false);
    }
}

/// Return the active package path for native file actions.
#[cfg(not(target_arch = "wasm32"))]
fn package_path(app: &MaterialCraftApp) -> Option<String> {
    app.session.open_packages().into_iter().find(|entry| entry.0 == app.session.document_id).and_then(|entry| entry.2.map(str::to_string))
}

/// Reveal the active package file when supported by the platform.
#[cfg(not(target_arch = "wasm32"))]
fn show_in_folder(app: &mut MaterialCraftApp) {
    let Some(path) = package_path(app) else { return };
    if let Err(error) = craft_update::process::reveal(std::path::Path::new(&path)) {
        app.toast(format!("{}: {error}", crate::i18n::tr("Could not show the package file")), true);
    }
}

/// Reveal the active package file when supported by the platform.
#[cfg(target_arch = "wasm32")]
fn show_in_folder(_: &mut MaterialCraftApp) {}

/// Open every package file the active package links, next to it in the Explorer
#[cfg(not(target_arch = "wasm32"))]
fn open_dependencies(app: &mut MaterialCraftApp) {
    let document = app.session.document_id;
    let paths: Vec<String> = app.session.pkg.dependencies.keys().filter(|path| is_package_file(path)).cloned().collect();
    for path in paths {
        crate::windows::open_path(app, &path);
    }
    activate(app, document);
}

/// Native dependency-file actions are unavailable in the browser.
#[cfg(target_arch = "wasm32")]
fn open_dependencies(_: &mut MaterialCraftApp) {}

/// Apply a graph or folder rename the in-place editor committed, then select the renamed row.
pub(super) fn rename(app: &mut MaterialCraftApp, target: &ExplorerTarget, name: &str) {
    if !activate(app, target.document()) {
        return;
    }
    let mut parameters = target.parameters();
    parameters["name"] = json!(name);
    let command = if matches!(target, ExplorerTarget::Folder { .. }) { "folder.rename" } else { "graph.rename" };
    if let Some(result) = app.run(command, parameters) {
        app.ui.explorer.selected = if let Some(path) = result.get("folder").and_then(|path| path.as_str()) {
            Some(ExplorerTarget::Folder { document: target.document(), path: path.into() })
        } else {
            Some(target.clone())
        };
    }
}

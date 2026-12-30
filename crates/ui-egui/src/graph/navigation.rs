use crate::MaterialCraftApp;
use crate::graph::NODE_W;
use egui::{Pos2, pos2};
use serde_json::json;

pub(super) fn view_center(app: &mut MaterialCraftApp) -> Option<Pos2> {
    let center = app.ui.graph_camera.view(app.graph.view).center;
    let point = pos2(center.x as f32, center.y as f32);
    if point.is_finite() {
        Some(point)
    } else {
        app.toast(crate::i18n::tr("The view center is outside the range for placing a node"), true);
        None
    }
}

/// Add library entry `id` (a comment, frame, pin or graph instance) in the middle of the view
pub fn add_entry_in_view(app: &mut MaterialCraftApp, id: &str) {
    let Some(c) = view_center(app) else { return };
    app.run("library.add", json!({"entry": id, "at": [c.x - NODE_W * 0.5, c.y - 60.0], "snapToGrid": app.ui.prefs.snap_to_grid}));
}

/// Add `def` right of the last selected node (wired from it when it fits), else mid-view
pub fn add_node_near_selection(app: &mut MaterialCraftApp, def: &str) {
    let sel = app.session.selection.last().copied();
    let has_inputs = materialcraft_engine::nodes::find(def).is_some_and(|d| !d.inputs.is_empty());
    let source = sel.filter(|_| has_inputs).and_then(|id| super::visible_node_outputs(app, id).next().map(|(_, port)| (id, port)));
    let params = match source {
        Some((id, port)) => json!({"def": def, "connectFrom": {"node": id.0, "port": port}}),
        _ => {
            let Some(c) = view_center(app) else { return };
            json!({"def": def, "at": [c.x - NODE_W * 0.5, c.y - 60.0]})
        }
    };

    if app.run("graph.node.add", params).is_some() && app.ui.dock.is_compact() {
        app.ui.frame_all = true;
    }
}

/// Import the resource and its graph node in one atomic undo entry
fn import_bitmap(app: &mut MaterialCraftApp, import: impl FnOnce(&mut materialcraft_engine::Session) -> materialcraft_engine::Result<String>) {
    let Some(center) = view_center(app) else { return };
    let snap = app.ui.prefs.snap_to_grid;
    let result = app.session.group("Import bitmap", |session| {
        let resource = import(session)?;
        let def = if session.pkg.resource(&resource).is_some_and(|resource| resource.file.to_ascii_lowercase().ends_with(".svg")) { "svg" } else { "bitmap" };
        materialcraft_engine::execute(
            session,
            "graph.node.add",
            &json!({
                "def": def, "at": [center.x - NODE_W * 0.5, center.y - 60.0],
                "snapToGrid": snap, "params": {"resource": resource}
            }),
        )?;
        Ok(resource)
    });
    match result {
        Ok(resource) => {
            if app.ui.dock.is_compact() {
                app.ui.frame_all = true;
            }
            app.toast(format!("{} {resource}", crate::i18n::tr("Imported")), false);
        }
        Err(error) => app.toast(error.to_string(), true),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn import_bitmap_file(app: &mut MaterialCraftApp, path: &str) {
    import_bitmap(app, |session| {
        let result = materialcraft_engine::execute(session, "file.importBitmap", &json!({"path": path}))?;
        Ok(result["name"].as_str().unwrap_or_default().to_string())
    });
}

/// Imports the SVG file at `path` as a resource and adds its SVG node, as [`import_bitmap_file`] does for a bitmap.
#[cfg(not(target_arch = "wasm32"))]
pub fn import_vector_file(app: &mut MaterialCraftApp, path: &str) {
    import_bitmap(app, |session| {
        let result = materialcraft_engine::execute(session, "file.importVector", &json!({"path": path}))?;
        Ok(result["name"].as_str().unwrap_or_default().to_string())
    });
}

pub fn import_bitmap_bytes(app: &mut MaterialCraftApp, name: &str, bytes: Vec<u8>) {
    import_bitmap(app, |session| materialcraft_engine::file_cmds::add_resource(session, name, bytes, None));
}

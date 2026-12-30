use crate::{MaterialCraftApp, properties::PinnedProperties};
use materialcraft_engine::GraphTarget;

/// Undo may release a renamed resource's pin. Redo still belongs to its document.
#[derive(Clone, Copy)]
pub(crate) struct PinnedHistory {
    document: u64,
    canvas: (GraphTarget, u64),
}

impl PinnedHistory {
    fn current(self, app: &MaterialCraftApp) -> bool {
        self.canvas == (GraphTarget::active(&app.session), app.session.revision()) && app.session.package(self.document).is_ok()
    }
}

fn pinned_document(app: &MaterialCraftApp) -> Option<u64> {
    match app.pinned_properties.as_ref()? {
        PinnedProperties::Graph { tab } | PinnedProperties::Owner(tab, _) | PinnedProperties::Pattern(tab, _) | PinnedProperties::Annotation(tab, _, _) => {
            Some(tab.target.document)
        }
        PinnedProperties::Resource(document, _) | PinnedProperties::Folder(document, _) | PinnedProperties::Package(document) => Some(*document),
        PinnedProperties::View3d { .. } => None,
    }
}

/// Edits on a background package do not advance the active canvas revision.
pub(crate) fn before_pinned_edit(app: &MaterialCraftApp, params: &serde_json::Value) -> Option<(u64, u64)> {
    let document = pinned_document(app)?;
    if document == app.session.document_id || params.get("document")?.as_u64()? != document {
        return None;
    }

    match app.pinned_properties.as_ref()? {
        PinnedProperties::Graph { tab } | PinnedProperties::Owner(tab, _) | PinnedProperties::Pattern(tab, _) | PinnedProperties::Annotation(tab, _, _) => {
            if params.get("graph").is_none() || GraphTarget::resolve(&app.session, params).ok()? != tab.target {
                return None;
            }
        }
        PinnedProperties::Resource(_, name) if params.get("resource")?.as_str()? != name => return None,
        PinnedProperties::Folder(_, path) if params.get("folder")?.as_str()? != path => return None,
        _ => {}
    }
    Some((document, app.session.document_edit_count(document)?))
}

pub(crate) fn after_pinned_edit(app: &mut MaterialCraftApp, before: Option<(u64, u64)>) {
    if let Some((document, count)) = before
        && app.session.document_edit_count(document).is_some_and(|current| current != count)
    {
        let canvas = (GraphTarget::active(&app.session), app.session.revision());
        app.pinned_history = Some(PinnedHistory { document, canvas });
    } else if app.pinned_history.is_some_and(|history| !history.current(app)) {
        app.pinned_history = None;
    }
}

pub(crate) fn document(app: &MaterialCraftApp) -> u64 {
    if let Some(history) = app.pinned_history.filter(|history| history.current(app)) {
        return history.document;
    }

    if pinned_document(app).is_some() {
        return app.session.document_id;
    }

    if let Some((document, _)) = &app.inspected_resource {
        return *document;
    }

    if let Some((document, _)) = &app.inspected_folder {
        return *document;
    }

    if let Some(document) = app.inspected_package {
        return document;
    }

    app.inspected_graph.filter(|target| target.get(&app.session).is_ok()).map_or(app.session.document_id, |target| target.document)
}

pub(crate) fn enabled(app: &MaterialCraftApp, command: &str) -> Option<bool> {
    match command {
        "edit.undo" => Some(app.session.can_undo_document(document(app))),
        "edit.redo" => Some(app.session.can_redo_document(document(app))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::properties::toggle_pin;
    use serde_json::json;

    #[test]
    fn a_control_rename_keeps_resource_inspection_and_redo_on_the_background_package() {
        use crate::explorer::{ExplorerTarget, select};
        let mut session = materialcraft_engine::new_session();
        session.pkg.resources.push(materialcraft_engine::core::Resource::new("Mark", "mark.svg", Default::default()));
        let source = session.document_id;
        let mut app = MaterialCraftApp::headless(session, crate::UiState::default());
        app.run("file.new", json!({"name": "Canvas", "template": "empty", "newPackage": true})).unwrap();
        let canvas = app.session.document_id;
        let node = app.session.graph_mut().unwrap().add_node("uniform", [0.0; 2]);
        app.session.pkg.resources.push(materialcraft_engine::core::Resource::new("Ink", "ink.svg", Default::default()));
        let row = |name: &str| ExplorerTarget::Resource { document: source, name: name.into() };
        for via_canvas in [true, false] {
            app.run("resource.attributes", json!({"document": canvas, "resource": "Ink", "identifier": "Paint"})).unwrap();
            select(&mut app, row("Mark"));
            assert!(toggle_pin(&mut app));

            let params = json!({"document": source, "resource": "Mark", "identifier": "Stamp"});
            let request = json!({"id":"resource.attributes", "params": params});
            let reply = crate::control::handle(&mut app, &egui::Context::default(), "command.run", &request);
            assert_eq!(reply["ok"], true, "{reply}");
            assert_eq!(app.inspected_resource, Some((source, "Stamp".into())));
            assert_eq!(app.ui.explorer.selected, Some(row("Stamp")));
            assert!(matches!(&app.pinned_properties, Some(PinnedProperties::Resource(owner, name)) if *owner == source && name == "Stamp"));

            app.run("graph.select", json!({"ids":[node]})).unwrap();
            assert_eq!(document(&app), source, "an active pin retains its history");
            app.run("edit.undo", json!({})).unwrap();
            assert!(app.pinned_properties.is_none());
            assert!(app.session.package(source).unwrap().resource("Mark").is_some());
            if !via_canvas {
                // An empty drag with the selection modifier keeps the previously selected node.
                let sweep = (vec![node], Default::default());
                let pick = crate::graph::node_selection::marquee(Some(&sweep), app.session.selection.iter().copied());
                crate::graph::node_selection::inspect_pick(&mut app, &[], &Default::default(), pick);
                app.run("graph.annotation.select", json!({})).unwrap();
                app.run("graph.select", json!({"ids":[], "add":true})).unwrap();
                app.run("graph.select", json!({"ids":[]})).unwrap();
                assert!(app.session.selection.is_empty());
            }
            assert_eq!(enabled(&app, "edit.redo"), Some(true));
            app.run("edit.redo", json!({})).unwrap();
            assert!(app.session.package(source).unwrap().resource("Stamp").is_some());
            assert_eq!(app.session.document_id, canvas);

            app.run("edit.undo", json!({})).unwrap();
            if via_canvas {
                app.run("graph.select", json!({"ids":[node]})).unwrap();
            } else {
                select(&mut app, ExplorerTarget::Resource { document: canvas, name: "Paint".into() });
            }
            app.run("edit.undo", json!({})).unwrap();
            assert!(app.session.pkg.resource("Ink").is_some());
            assert!(app.session.package(source).unwrap().resource("Mark").is_some());
        }
    }

    #[test]
    fn a_pinned_edit_owns_undo_until_the_canvas_changes_or_the_pin_is_released() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let target = GraphTarget::active(&app.session);
        app.inspected_graph = Some(target);
        assert!(toggle_pin(&mut app));
        app.run("file.new", json!({"name": "Canvas", "template": "empty", "newPackage": true})).unwrap();
        let canvas = app.session.document_id;
        let seed = app.session.graph().unwrap().seed;
        let edit = |value| json!({"document": target.document, "graph": target.graph, "value": value});

        app.run("graph.outputSize", edit([0, 0])).unwrap();
        assert_eq!(document(&app), canvas);
        app.run("graph.outputSize", edit([-1, 0])).unwrap();
        assert_eq!(document(&app), target.document);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(target.get(&app.session).unwrap().output_size_setting().1, [0; 2]);
        app.run("edit.redo", json!({})).unwrap();
        assert_eq!(target.get(&app.session).unwrap().output_size_setting().1, [-1, 0]);

        app.run("graph.seed", json!({"seed": seed + 1})).unwrap();
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.session.document_id, canvas);
        assert_eq!(app.session.graph().unwrap().seed, seed);
        assert_eq!(target.get(&app.session).unwrap().output_size_setting().1, [-1, 0]);

        app.run("graph.outputSize", edit([-1, -1])).unwrap();
        assert_eq!(document(&app), target.document);
        assert!(!toggle_pin(&mut app));
        assert_eq!(document(&app), canvas);
    }
}

use super::{OwnerProperties, breadcrumb_properties, folder, graph, inspect, package, pattern_graph, resource};
use crate::{
    MaterialCraftApp,
    graph::{editor_target::EditorTarget, node_selection},
    i18n::tr,
};
use materialcraft_engine::{AnnotationSelection, AnnotationTarget, GraphTab, GraphTarget, core::NodeId};

/// The inspector's explicit target while its title pin is set.
#[derive(Clone)]
pub(crate) enum PinnedProperties {
    Graph { tab: GraphTab },
    Owner(GraphTab, OwnerProperties),
    Pattern(GraphTab, NodeId),
    Annotation(GraphTab, AnnotationTarget, AnnotationSelection),
    Folder(u64, String),
    Resource(u64, String),
    Package(u64),
    View3d { subject: crate::view3d::Subject, material_index: usize },
}

impl PinnedProperties {
    pub(crate) fn capture(app: &MaterialCraftApp) -> Option<Self> {
        if let Some(subject) = crate::view3d::inspected(app) {
            return Some(Self::View3d { subject, material_index: app.view3d.material_index });
        }

        if let Some((document, path)) = &app.inspected_folder {
            return Some(Self::Folder(*document, path.clone()));
        }

        if let Some((document, name)) = &app.inspected_resource {
            app.session.package(*document).ok()?.resource(name)?;
            return Some(Self::Resource(*document, name.clone()));
        }

        if let Some(document) = app.inspected_package.filter(|document| app.session.package(*document).is_ok()) {
            return Some(Self::Package(document));
        }

        let target = app.inspected_graph.unwrap_or_else(|| GraphTarget::active(&app.session));
        let graph = GraphTab::new(target, target.package(&app.session).ok()?)?;
        if app.inspected_graph.is_some() {
            return Some(match breadcrumb_properties::owner(app) {
                Some(owner) => Self::Owner(graph, owner.clone()),
                None => Self::Graph { tab: graph },
            });
        }

        if EditorTarget::annotation_active(app) {
            return Some(Self::Annotation(graph, app.graph.annotation_target.clone(), app.session.annotation_selection?));
        }

        if let Some(editor) = &app.function_editor {
            if let Some(node) = node_selection::inspected(&editor.selection, editor.inspected_node) {
                return Some(Self::Owner(graph, OwnerProperties::Function { target: editor.command_target()?, node }));
            }
            if let crate::function::FunctionTarget::GraphBase(parameter) = &editor.target {
                return Some(Self::Owner(graph, OwnerProperties::GraphBase(*parameter)));
            }

            return Some(match editor.node {
                Some(owner) => Self::Owner(graph, OwnerProperties::Material(owner)),
                None => Self::Graph { tab: graph },
            });
        }

        if let Some(editor) = &app.pattern_editor {
            return Some(match node_selection::inspected(&editor.selection, editor.inspected_node) {
                Some(node) => Self::Owner(graph, OwnerProperties::Pattern { owner: editor.node, node }),
                None => Self::Pattern(graph, editor.node),
            });
        }

        Some(match node_selection::inspected(&app.session.selection, app.graph.inspected_node) {
            Some(id) => Self::Owner(graph, OwnerProperties::Material(id)),
            None => Self::Graph { tab: graph },
        })
    }

    pub(super) fn label(&self, app: &MaterialCraftApp) -> Option<String> {
        Some(match self {
            Self::Graph { tab } => tab.target.get(&app.session).ok()?.name.clone(),
            Self::Owner(tab, owner) => owner.label(tab.target.get(&app.session).ok()?)?,
            Self::Pattern(tab, owner) => {
                pattern_graph(tab.target.get(&app.session).ok()?, *owner)?;
                tr("FX-Map").into()
            }
            Self::Annotation(tab, canvas, selection) => crate::annotation::label_at(tab.target.get(&app.session).ok()?, canvas, *selection)?.into(),
            Self::Folder(_, path) => path.rsplit('/').next()?.into(),
            Self::Resource(document, name) => app.session.package(*document).ok()?.resource(name)?.name.clone(),
            Self::Package(document) => app.session.package(*document).ok()?.name.clone(),
            Self::View3d { subject, .. } => tr(subject.properties_label(app)).into(),
        })
    }

    pub(super) fn show(&self, app: &mut MaterialCraftApp, ui: &mut egui::Ui) {
        match self {
            Self::Graph { tab } => inspect(app, ui, tab.target, |app, ui| graph::show(app, ui, tab.target)),
            Self::Owner(tab, owner) => owner.show(app, ui, tab.target),
            Self::Pattern(tab, owner) => crate::pattern::properties::show_at(app, ui, tab.target, *owner, None),
            Self::Annotation(tab, canvas, selection) => inspect(app, ui, (tab.target, canvas, format!("{selection:?}")), |app, ui| {
                crate::annotation::show_at(app, ui, tab.target, canvas, *selection);
            }),
            Self::Folder(document, path) => inspect(app, ui, (*document, path), |app, ui| folder::show(app, ui, *document, path)),
            Self::Resource(document, name) => resource::show(app, ui, *document, name),
            Self::Package(document) => inspect(app, ui, (*document, "package"), |app, ui| package::show(app, ui, *document)),
            Self::View3d { subject, material_index } => crate::view3d::properties::show_subject(app, ui, *subject, *material_index),
        }
    }
}

pub(crate) fn is_pinned(app: &MaterialCraftApp) -> bool {
    app.pinned_properties.is_some()
}

pub(crate) fn toggle_pin(app: &mut MaterialCraftApp) -> bool {
    crate::edit_commit::flush_pending_text(app);
    app.pinned_history = None;
    if app.pinned_properties.take().is_none() {
        app.pinned_properties = PinnedProperties::capture(app);
    }
    is_pinned(app)
}

/// Keep the graph identity across structural edits, releasing the pin when its target disappears.
pub(crate) fn refresh_pin(app: &mut MaterialCraftApp, command: &str) {
    let Some(mut pin) = app.pinned_properties.take() else { return };

    let graph_only = matches!(pin, PinnedProperties::Graph { .. });
    match &mut pin {
        PinnedProperties::Graph { tab } | PinnedProperties::Owner(tab, _) | PinnedProperties::Annotation(tab, _, _) | PinnedProperties::Pattern(tab, _) => {
            if command == "file.reload" && tab.target.document == app.session.document_id {
                // Only a graph path identifies a target across reloads
                if !graph_only {
                    return;
                }

                tab.package_replaced();
            }

            let Some(updated) = tab.target.package(&app.session).ok().and_then(|package| tab.clone().follow(package)) else { return };
            *tab = updated;
        }
        PinnedProperties::Folder(document, path) if !app.session.package(*document).is_ok_and(|pkg| pkg.folder_paths().contains(path)) => return,
        PinnedProperties::Resource(document, _) if command == "file.reload" && *document == app.session.document_id => return,
        _ => {}
    }

    if pin.label(app).is_some() {
        app.pinned_properties = Some(pin);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reloading_the_pinned_graph_does_not_inspect_a_replacement_node() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("replacement.mcraft");
        let mut replacement = materialcraft_engine::new_session();
        let other = replacement.graph_mut().unwrap().add_node("blur", [0.0; 2]);
        materialcraft_engine::commands::execute_request(&mut replacement, "file.saveAs", &json!({"path": path})).unwrap();

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let original = app.session.graph_mut().unwrap().add_node("uniform", [0.0; 2]);
        assert_eq!(original, other);
        app.session.path = Some(path.display().to_string());
        app.run("graph.select", json!({"ids":[original]})).unwrap();

        assert!(toggle_pin(&mut app));

        app.run("file.reload", json!({})).unwrap();

        assert_eq!(app.session.graph().unwrap().node(other).unwrap().def, "blur");
        assert!(!is_pinned(&app));
    }
}

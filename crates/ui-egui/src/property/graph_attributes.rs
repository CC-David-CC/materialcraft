use super::{graph_port::metadata_table, section};
use crate::edit_commit::commit_only;
use crate::{MaterialCraftApp, i18n::tr};
use craft_ui::contract::{Bind, Entry, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing};
use craft_ui::display::Text;
use craft_ui::form::Field;
use craft_ui::pickers::Select;
use craft_ui::text::TextField;
use materialcraft_engine::GraphTarget;
use materialcraft_engine::core::GRAPH_TYPES;
use serde_json::json;

/// The attribute fields of a graph: identifier, the descriptive texts and whether the Library lists it; a material
/// graph also shows its type.
pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut egui::Ui, target: GraphTarget) {
    let Ok(graph) = target.get(&app.session).cloned() else { return };
    let function = graph.function.is_some();
    let name = ("name", "Identifier", &graph.name);
    let label = ("label", "Label", &graph.attributes.label);
    let description = ("description", "Description", &graph.attributes.description);
    let category = ("category", "Category", &graph.attributes.category);
    let author = ("author", "Author", &graph.attributes.author);
    let url = ("authorUrl", "Author URL", &graph.attributes.author_url);
    let tags = ("tags", "Tags", &graph.attributes.tags);
    let group = ("group", "Group", &graph.attributes.group);
    let user_data = ("userData", "User Data", &graph.attributes.user_data);
    let rows = if function {
        [name, description, category, label, author, url, tags, group, user_data]
    } else {
        [name, label, description, author, url, tags, category, user_data, group]
    };

    let graph_type = (!function).then_some(&graph.attributes.graph_type);
    let listed = !graph.attributes.hide_in_library;

    section(ui, "graph-attributes", tr("Attributes"), |ui| {
        for (key, label, current) in rows {
            let _ = crate::properties::caption::field(ui, tr(label)).id_salt(key).show(ui, |ui, _| {
                let mut field = TextField::new(tr(label), Bind::given(current.clone())).sizing(Sizing::FillWidth);
                if key == "description" {
                    field = field.lines(6);
                }
                let events = field.show(ui).events;
                let command = if key == "name" { "graph.rename" } else { "graph.attributes" };
                let _ = commit_only(app, &events, command, |text| json!({"document": target.document, "graph": target.graph, key: text}));
            });
        }
        if let Some(current) = graph_type {
            super::graph::physical_size(app, ui, target);
            show_type(app, ui, target, current.clone());
            let label = tr("Expose graph in MCMAT");
            let events = Field::new(label)
                .side(SideLabel::new().kind(LabelKind::Hidden))
                .tooltip(tr("Allows this graph to be the root of an MCMAT file. Use Export material to publish it."))
                .show(ui, |ui, _| super::caption::checkbox_control(ui, label, !graph.exclude_from_publication, true))
                .inner
                .unwrap_or_default();
            let _ = crate::edit_commit::send(
                app,
                &events,
                "graph.attributes",
                |allow| json!({"document":target.document,"graph":target.graph,"allowPublication":allow}),
            );
        }
        let events = crate::properties::caption::checkbox(ui, tr("Include in Library scans"), listed, true);
        let _ = crate::edit_commit::send(
            app,
            &events,
            "graph.attributes",
            |listed| json!({"document": target.document, "graph": target.graph, "hideInLibrary": !listed}),
        );
    });
    metadata_table::section(app, ui, metadata_table::Owner::Graph(target));
    section(ui, "graph-presentation", tr("Graph appearance"), |ui| {
        if !function {
            material_model(app, ui, target, &graph.material_model);
        }
        icon(app, ui, target, &graph.icon);
    });
    section(ui, "graph-template", tr("Template Data"), |ui| {
        let template = &graph.template;
        let events = super::caption::checkbox(ui, tr("Offer in New while this package is open"), template.enabled, true);
        let _ = crate::edit_commit::send(
            app,
            &events,
            "graph.attributes",
            |enabled| json!({"document":target.document,"graph":target.graph,"template":{"enabled":enabled}}),
        );
        if template.enabled {
            for (key, label, text) in [("category", "Template category", &template.category), ("description", "Template description", &template.description)] {
                let _ = super::caption::field(ui, tr(label)).id_salt(("template", key)).show(ui, |ui, _| {
                    let mut field = TextField::new(tr(label), Bind::given(text.clone())).sizing(Sizing::FillWidth);
                    if key == "description" {
                        field = field.lines(3);
                    }
                    let events = field.show(ui).events;
                    let _ =
                        commit_only(app, &events, "graph.attributes", |text| json!({"document":target.document, "graph":target.graph, "template":{key:text}}));
                });
            }
            Text::new(tr("New copies include their own dependencies and stay separate from this graph.")).show(ui);
        }
    });
}

fn material_model(app: &mut MaterialCraftApp, ui: &mut egui::Ui, target: GraphTarget, current: &str) {
    use materialcraft_engine::geom::view::{PARAMETERS, Shader};
    let mut entries = vec![Entry::new(String::new(), tr("Use view shader"))];
    entries.extend(Shader::ALL.iter().map(|shader| Entry::new(shader.id().to_owned(), tr(shader.label()))));
    let model = Shader::from_id(current);
    if !current.is_empty() && model.is_none() {
        entries.push(Entry::new(current.to_owned(), current.to_owned()));
        Text::new(tr("Unknown model. The 3D view shader is used until you choose a supported model.")).show(ui);
    }
    let events = super::picker_field(
        ui,
        |ui| super::caption::field(ui, tr("Material model")).id_salt("materialModel"),
        || Select::new(tr("Material model"), Bind::given(current.to_owned()), &entries),
    );
    let _ =
        crate::edit_commit::send(app, &events, "graph.attributes", |model| json!({"document":target.document, "graph":target.graph, "materialModel":model}));
    if let Some(model) = model {
        let channels: Vec<_> = PARAMETERS.iter().filter(|p| p.applies_to(model) && p.usage.is_some()).map(|p| tr(p.label)).collect();
        let hint = if channels.is_empty() {
            tr("This model uses no image channels.").to_owned()
        } else {
            crate::i18n::trf("Image channels · {channels}", &[("channels", &channels.join(", "))])
        };
        Text::new(hint).show(ui);
        if !app.session.view3d.follow_graph_model {
            Text::new(tr("The default 3D material currently overrides the graph model.")).show(ui);
        }
    }
}

fn icon(app: &mut MaterialCraftApp, ui: &mut egui::Ui, target: GraphTarget, current: &str) {
    use materialcraft_engine::formats::{ResourceKind, resource_kind};
    let Ok(package) = target.package(&app.session) else { return };
    let mut entries = vec![Entry::new(String::new(), tr("Default icon"))];
    let mut found = current.is_empty();
    for resource in &package.resources {
        if !resource.bytes.is_empty() && matches!(resource_kind(&resource.file), ResourceKind::Bitmap | ResourceKind::Svg) {
            found |= current == resource.name;
            entries.push(Entry::new(resource.name.clone(), resource.sbs_path()));
        }
    }
    if !found {
        entries.push(Entry::new(current.to_owned(), current.to_owned()));
        Text::new(tr("Graph icon unavailable. Choose an image in this package.")).show(ui);
    }
    let events = super::picker_field(
        ui,
        |ui| super::caption::field(ui, tr("Graph icon")).id_salt("icon"),
        || Select::new(tr("Graph icon"), Bind::given(current.to_owned()), &entries),
    );
    let _ = crate::edit_commit::send(app, &events, "graph.attributes", |icon| json!({"document":target.document, "graph":target.graph, "icon":icon}));
}

/// The graph type picker. A type this version does not know stays selected under its id.
fn show_type(app: &mut MaterialCraftApp, ui: &mut egui::Ui, target: GraphTarget, current: String) {
    let mut entries: Vec<Entry<String>> = GRAPH_TYPES.iter().map(|(id, label)| Entry::new((*id).to_string(), tr(label).to_owned())).collect();
    if !GRAPH_TYPES.iter().any(|(id, _)| *id == current) {
        entries.push(Entry::new(current.clone(), current.clone()));
    }
    let events = super::picker_field(
        ui,
        |ui| super::caption::field(ui, tr("Type")).id_salt("graphType"),
        || Select::new(tr("Type"), Bind::given(current.clone()), &entries),
    );
    let _ = crate::edit_commit::send(app, &events, "graph.attributes", |id| json!({"document": target.document, "graph": target.graph, "type": id}));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{By, Queryable};
    use materialcraft_engine::{
        NodeLibrary, Session,
        core::{Graph, Package},
    };
    use std::{collections::BTreeMap, sync::Arc};

    #[test]
    fn library_checkbox_controls_whether_a_scan_finds_the_graph() {
        let mut package = Package::new("Tools");
        let mut graph = Graph::new("Surface");
        graph.add_node("output", [0.0; 2]);
        package.graphs.push(graph);
        let app = MaterialCraftApp::headless(Session::with_library(package, Arc::default()), crate::UiState::default());
        let mut harness = Harness::builder()
            .with_size(egui::vec2(460.0, 1200.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(
                |ui, app: &mut MaterialCraftApp| {
                    let target = GraphTarget::active(&app.session);
                    show(app, ui, target);
                },
                app,
            );

        harness.run();
        let listed = |session: &Session| {
            let packages = BTreeMap::from([("sbs://tools.sbs".to_string(), Arc::new(session.pkg.clone()))]);
            NodeLibrary::default().entries(&packages).iter().any(|entry| entry.id == "sbs://tools.sbs#Surface")
        };

        assert!(listed(&harness.state().session));
        harness.get_by_role_and_label(egui::Role::CheckBox, "Expose graph in MCMAT").focus();
        harness.run();
        harness.key_press(egui::Key::Space);
        harness.run();
        assert!(harness.state().session.graph().unwrap().exclude_from_publication);
        assert!(listed(&harness.state().session));
        for expected in [false, true] {
            harness.get(By::new().role(egui::Role::CheckBox).label("Include in Library scans")).click();
            harness.run();

            assert_eq!(listed(&harness.state().session), expected);
        }
    }
}

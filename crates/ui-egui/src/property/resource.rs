use super::{inspect, package::read_only_field, section};
use crate::{
    MaterialCraftApp, edit_commit,
    explorer::ExplorerTarget,
    i18n::{tr, trf},
};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Shade, Text};
use craft_ui::pickers::Select;
use craft_ui::text::TextField;
use egui::Ui;
use materialcraft_engine::{
    core::Resource,
    formats::{self, ResourceDetails, ResourceKind},
};
use serde_json::json;

/// The package owns the resource. Its graph instances have separate node parameters.
pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, document: u64, name: &str) {
    let Ok(package) = app.session.package(document) else { return };
    let Some(resource) = package.resource(name).cloned() else { return };
    let kind = formats::resource_kind(&resource.file);
    let kind_name = match kind {
        ResourceKind::Bitmap => "Bitmap",
        ResourceKind::Svg => "Vector graphics",
        ResourceKind::Mesh => "Mesh",
        ResourceKind::Font => "Font",
        ResourceKind::Unknown => "Unknown file type",
    };
    let owner = package.name.clone();
    let folders = package.folder_paths();
    let choices: Vec<_> = folders
        .iter()
        .filter(|path| ExplorerTarget::is_resource_folder(path) && !folders.contains(&format!("{path}/{name}")))
        .map(|path| Entry::new(path.clone(), path.clone()))
        .collect();
    let active = document == app.session.document_id;

    inspect(app, ui, ("resource", document, name), |app, ui| {
        section(ui, "resource-attributes", tr("Resource"), |ui| {
            attribute(app, ui, document, name, "identifier", "Identifier", name);
            read_only_field(ui, "type", "Type", tr(kind_name));
            if !active {
                read_only_field(ui, "owner", "Package", &owner);
            }

            if choices.iter().any(|option| option.value() != Some(&resource.folder)) {
                let label = tr(if active { "Folder" } else { "Move to" });
                let events = super::picker_field(
                    ui,
                    |ui| super::caption::field(ui, label).id_salt("folder"),
                    || Select::new(label, Bind::given(resource.folder.clone()), &choices),
                );
                let _ = edit_commit::send(app, &events, "explorer.move", |folder| json!({"document":document, "resource":name, "parent":folder}));
            } else {
                read_only_field(ui, "folder", "Folder", &resource.folder);
            }
            read_only_field(ui, "file", "File", &resource.file);
            if !resource.source.is_empty() {
                read_only_field(ui, "source", "Source", &resource.source);
            }
            if resource.bytes.is_empty() {
                let _ = Text::new(tr("Missing resource")).show(ui);
            } else {
                read_only_field(ui, "size", "File size", &trf("{count} bytes", &[("count", &resource.bytes.len())]));
            }
            if matches!(kind, ResourceKind::Mesh | ResourceKind::Bitmap | ResourceKind::Svg)
                && Button::new(tr(if resource.bytes.is_empty() { "Locate missing file…" } else { "Replace file…" })).show(ui).clicked()
            {
                let request = if kind == ResourceKind::Mesh {
                    craft_host::PickRequest::open("import").filter(tr("Meshes"), formats::mesh::MESH_EXTENSIONS)
                } else {
                    crate::windows::resource_dialog(kind == ResourceKind::Svg)
                };
                crate::native_dialogs::ask(app, request, crate::native_dialogs::Then::ReplaceResource { document, resource: Box::new(resource.clone()) });
            }
        });
        if !resource.bytes.is_empty() && matches!(kind, ResourceKind::Mesh | ResourceKind::Bitmap | ResourceKind::Svg) {
            details(ui, &resource);
        }
        let attributes = &resource.attributes;
        section(ui, "asset-attributes", tr("Attributes"), |ui| {
            for (field, label, value) in [
                ("label", "Label", &attributes.label),
                ("description", "Description", &attributes.description),
                ("author", "Author", &attributes.author),
                ("authorUrl", "Author URL", &attributes.author_url),
                ("category", "Category", &attributes.category),
                ("tags", "Tags", &attributes.tags),
                ("userData", "User Data", &attributes.user_data),
                ("group", "Group", &attributes.group),
            ] {
                attribute(app, ui, document, name, field, label, value);
            }
            if matches!(kind, ResourceKind::Bitmap | ResourceKind::Svg) {
                let events = super::caption::checkbox(ui, tr("Include in Library scans"), !attributes.hide_in_library, true);
                let _ = edit_commit::send(app, &events, "resource.attributes", |include| json!({"document":document,"resource":name,"hideInLibrary":!include}));
            }
        });
    });
}

fn attribute(app: &mut MaterialCraftApp, ui: &mut Ui, document: u64, name: &str, field: &'static str, label: &'static str, value: &str) {
    let _ = super::caption::field(ui, tr(label)).id_salt(field).show(ui, |ui, _| {
        let mut editor = TextField::new(tr(label), Bind::given(value.to_string())).sizing(Sizing::FillWidth);
        if field == "description" {
            editor = editor.lines(3);
        }
        let _ = edit_commit::commit_only(app, &editor.show(ui).events, "resource.attributes", |text| json!({"document":document,"resource":name,(field):text}));
    });
}

fn details(ui: &mut Ui, resource: &Resource) {
    use std::sync::{Arc, OnceLock};

    // Keep one summary, and at most one native decoder per UI. Rapidly
    // switching assets waits for the previous decode without queuing work.
    type Summary = Arc<OnceLock<Result<ResourceDetails, String>>>;
    let cache = egui::Id::unique("resource-details");
    let key = (resource.bytes.content_hash(), resource.file.clone());
    let previous = ui.data(|data| data.get_temp::<((u64, String), Summary)>(cache));
    let summary = match previous {
        Some((identity, summary)) if identity == key => summary,
        Some((_, summary)) if summary.get().is_none() => {
            Text::new(tr("Reading resource details")).shade(Shade::Muted).show(ui);
            return;
        }
        _ => {
            let summary = Summary::default();
            ui.data_mut(|data| data.insert_temp(cache, (key, summary.clone())));
            #[cfg(not(target_arch = "wasm32"))]
            {
                let resource = resource.clone();
                let result = summary.clone();
                let context = ui.ctx().clone();
                let viewport = context.viewport_id();
                let task = std::thread::Builder::new().name("materialcraft-resource".into()).spawn(move || {
                    let details = formats::resource_details(&resource).map_err(|error| error.to_string());
                    let _ = result.set(details);
                    context.request_repaint_of(viewport);
                });
                if let Err(error) = task {
                    let _ = summary.set(Err(error.to_string()));
                }
            }
            #[cfg(target_arch = "wasm32")]
            let _ = summary.set(formats::resource_details(resource).map_err(|error| error.to_string()));
            summary
        }
    };
    let Some(details) = summary.get() else {
        Text::new(tr("Reading resource details")).shade(Shade::Muted).show(ui);
        return;
    };
    match details {
        Err(error) => {
            let _ = Text::new(trf("Details unavailable ({error})", &[("error", error)])).show(ui);
        }
        Ok(ResourceDetails::Image { width, height, format, mode }) => {
            section(ui, "resource-image", tr("Image"), |ui| {
                read_only_field(ui, "width", "Width", &width.to_string());
                read_only_field(ui, "height", "Height", &height.to_string());
                read_only_field(ui, "format", "Format", tr(format));
                read_only_field(ui, "mode", "Color mode", tr(mode));
                let _ = Text::new(tr("Set the color space on the bitmap node or the input preview.")).shade(Shade::Muted).show(ui);
            });
        }
        Ok(ResourceDetails::Mesh { vertices, triangles, uvs, parts, materials }) => {
            section(ui, "resource-mesh", tr("Mesh"), |ui| {
                read_only_field(ui, "vertices", "Vertices", &vertices.to_string());
                read_only_field(ui, "triangles", "Triangles", &triangles.to_string());
                read_only_field(ui, "uvs", "Preview UV coordinates", &uvs.to_string());
                read_only_field(ui, "parts", "Parts", &parts.len().to_string());
                read_only_field(ui, "materials", "Materials", &materials.len().to_string());
                let _ = Text::new(tr("The preview generates UV coordinates when needed.")).shade(Shade::Muted).show(ui);
            });
            for (key, title, names) in [("mesh-parts", "Parts", parts), ("mesh-materials", "Materials", materials)] {
                if !names.is_empty() {
                    super::section_closed(ui, key, tr(title), |ui| {
                        for name in names {
                            let _ = Text::new(if name.is_empty() { tr("Unnamed").to_string() } else { name.clone() }).show(ui);
                        }
                    });
                }
            }
        }
        Ok(ResourceDetails::Other) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{UiState, explorer, properties};
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};
    use materialcraft_engine::core::Resource;

    #[test]
    fn picking_a_resource_moves_its_folder_with_undo_and_releases_a_deleted_pin() {
        let mut session = materialcraft_engine::new_session();
        session.pkg.resources.push(Resource::new("Grain", "grain.png", Default::default()));
        session.pkg.folders.push("Resources/Maps".into());
        let mut harness = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
            MaterialCraftApp::headless(session, UiState::default())
        });
        harness.run_steps(6);
        harness.get_by_role_and_label(Role::TreeItem, "Grain").click();
        harness.run_steps(4);

        assert_eq!(harness.get_by_role_and_label(Role::TextInput, "File").value().as_deref(), Some("grain.png"));
        harness.get_by_role_and_label(Role::ComboBox, "Folder").click();
        harness.run_steps(4);
        harness.get_by_role_and_label(Role::ListBoxOption, "Resources/Maps").click();
        harness.run_steps(4);

        let app = harness.state_mut();
        assert_eq!(app.session.pkg.resource("Grain").unwrap().folder, "Resources/Maps");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.session.pkg.resource("Grain").unwrap().folder, "Resources");
        app.run("edit.redo", json!({})).unwrap();
        assert!(properties::toggle_pin(app));
        app.run("folder.remove", json!({"folder": "Resources/Maps"})).unwrap();

        assert!(!properties::is_pinned(app));
        assert!(app.inspected_resource.is_none());
        assert!(app.ui.explorer.selected.is_none());
    }

    #[test]
    fn a_pinned_resource_never_edits_the_same_name_in_another_package() {
        let mut session = materialcraft_engine::new_session();
        session.pkg.resources.push(Resource::new("Mark", "mark.svg", Default::default()));
        session.pkg.folders.push("Resources/Marks".into());
        let source = session.document_id;
        let mut app = MaterialCraftApp::headless(session, UiState::default());
        app.run("file.newPackage", json!({"name": "Other"})).unwrap();
        app.session.pkg.resources.push(Resource::new("Mark", "other.png", Default::default()));
        let active = app.session.document_id;

        let row = ExplorerTarget::Resource { document: source, name: "Mark".into() };
        explorer::select(&mut app, row.clone());
        assert_eq!(app.session.document_id, active);
        assert!(properties::toggle_pin(&mut app));
        explorer::select(&mut app, ExplorerTarget::Resource { document: active, name: "Mark".into() });
        let mut harness = Harness::builder()
            .with_size(egui::vec2(460.0, 800.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            })
            .build_ui_state(|ui, app| properties::show(app, ui), app);
        harness.run_steps(4);

        assert_eq!(harness.get_by_role_and_label(Role::TextInput, "File").value().as_deref(), Some("mark.svg"));
        assert!(harness.query_by_role_and_label(Role::ComboBox, "Folder").is_none());
        harness.get_by_role_and_label(Role::ComboBox, "Move to").click();
        harness.run_steps(4);
        harness.get_by_role_and_label(Role::ListBoxOption, "Resources/Marks").click();
        harness.run_steps(4);
        let app = harness.state_mut();
        assert_eq!(app.session.package(source).unwrap().resource("Mark").unwrap().folder, "Resources/Marks");
        assert_eq!(app.session.pkg.resource("Mark").unwrap().folder, "Resources");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.session.package(source).unwrap().resource("Mark").unwrap().folder, "Resources");
        app.run("folder.create", json!({"name": "NewFolder"})).unwrap();
        app.run("edit.undo", json!({})).unwrap();
        assert!(!app.session.pkg.folder_paths().contains("NewFolder"));
        assert!(properties::is_pinned(app));

        app.run("package.close", json!({"document":source, "discard":true})).unwrap();
        assert!(!properties::is_pinned(app));
        assert!(!explorer::exists(app, &row));
        assert_eq!(app.session.document_id, active);
    }
}

use super::{graph_port::metadata_table, section};
use crate::{MaterialCraftApp, edit_commit::commit_only, i18n::tr};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::Text;
use craft_ui::text::TextField;
use egui::Ui;
use serde_json::json;

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, document: u64) {
    let Some((_, package, path, modified)) = app.session.open_packages().into_iter().find(|(id, ..)| *id == document) else { return };
    let name = package.name.clone();
    let description = package.description.clone();
    let location = path.map_or_else(|| tr("Not saved yet").to_string(), str::to_string);
    let version = package.version.to_string();
    let format = materialcraft_engine::formats::sbs::output_format_version(package.format_version.as_deref()).to_string();
    let imported = package.format_version.clone();
    section(ui, "package-information", tr("Package"), |ui| {
        read_only_field(ui, "location", "Location", &location);
        read_only_field(ui, "status", "Status", tr(if modified { "Modified" } else { "Unmodified" }));
        read_only_field(ui, "version", "Package version", &version);
        read_only_field(ui, "format", "Save format version", &format);
        if let Some(imported) = imported.as_deref().filter(|header| *header != format) {
            read_only_field(ui, "original", "Loaded format version", imported);
        }
    });
    section(ui, "package-attributes", tr("Attributes"), |ui| {
        for (key, label, current) in [("name", "Name", &name), ("description", "Description", &description)] {
            let _ = super::caption::field(ui, tr(label)).id_salt(key).show(ui, |ui, _| {
                let mut field = TextField::new(tr(label), Bind::given(current.clone())).sizing(Sizing::FillWidth);
                if key == "description" {
                    field = field.lines(6);
                }
                let _ = commit_only(app, &field.show(ui).events, "package.attributes", |text| json!({"document":document,(key):text}));
            });
        }
    });
    metadata_table::section(app, ui, metadata_table::Owner::Package(document));

    super::section_closed(ui, "package-dependencies", tr("Dependencies"), |ui| {
        let Ok(dependencies) = app.session.package_references(document) else { return };
        if dependencies.is_empty() {
            let _ = Text::new(tr("None")).show(ui);
        }
        for path in dependencies {
            let _ = Text::new(path.to_string()).show(ui);
        }
    });
    let warnings = app.session.package_warnings(document);
    if !warnings.is_empty() {
        section(ui, "package-warnings", tr("Load warnings"), |ui| {
            for warning in warnings {
                let _ = Text::new(tr(warning).to_string()).show(ui);
            }
        });
    }
}

pub(super) fn read_only_field(ui: &mut Ui, key: &'static str, label: &'static str, value: &str) {
    let _ = crate::properties::caption::field(ui, tr(label)).id_salt(key).show(ui, |ui, _| {
        let _ = TextField::new(tr(label), Bind::given(value.to_owned())).sizing(Sizing::FillWidth).enabled(false).show(ui);
    });
}

//! Publish a procedural archive or bake its outputs for MaterialX.
use crate::toolbar::dropdown::Picker as _;
use craft_ui::contract::{Bind, Entry, Show as _, ShowContainer as _};
use craft_ui::form::Field;
use craft_ui::pickers::Select;
use craft_ui::text::NumberField;
use egui::Ui;

use super::{ExportSettings, ExportTab, TextureDepth, outputs, size_entries};
use crate::MaterialCraftApp;
use crate::i18n::tr;

/// The tab's fields and, on MaterialX, the outputs of the root graph; true when Browse was pressed on the destination
pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, settings: &mut ExportSettings, tab: ExportTab) -> bool {
    // Set only where the destination row exists (not in the browser)
    let browse = std::cell::Cell::new(false);
    let material = &mut settings.material;
    let roots: Vec<Entry<String>> = app
        .session
        .pkg
        .graphs
        .iter()
        .filter(|graph| graph.function.is_none())
        .map(|graph| {
            let path = graph.sbs_path();
            Entry::new(path.clone(), path)
        })
        .collect();
    let sizes = size_entries();
    let depths: Vec<Entry<TextureDepth>> = TextureDepth::ALL.iter().map(|&depth| Entry::new(depth, tr(depth.label()))).collect();
    let conventions = [Entry::new(None, tr("Automatic")), Entry::new(Some(false), tr("OpenGL (Y+)")), Entry::new(Some(true), tr("DirectX (Y-)"))];
    let mut scale = Some(f64::from(material.displacement_scale));
    super::options(ui, tr("Export options")).show(ui, |ui, _| {
        Field::new(tr("Root graph")).show(ui, |ui, _| {
            let _ = Select::new(tr("Root graph"), Bind::bound(&mut material.root), &roots).show_picker(ui);
        });
        #[cfg(not(target_arch = "wasm32"))]
        Field::new(tr("Destination")).show(ui, |ui, _| {
            let path = if tab == ExportTab::Mcmat { &mut material.archive } else { &mut material.folder };
            browse.set(
                craft_ui::patterns::form_dialogs::PathRow::new(tr("Destination"), Bind::bound(path))
                    .browse_look(craft_ui::patterns::form_dialogs::BrowseLook::Icon)
                    .show(ui)
                    .browse,
            );
        });
        if tab == ExportTab::MaterialX {
            Field::new(tr("Resolution")).show(ui, |ui, _| {
                let _ = Select::new(tr("Resolution"), Bind::bound(&mut material.size), &sizes).show_picker(ui);
            });

            // Not "Textures": that names the window's first tab
            Field::new(tr("Texture depth")).show(ui, |ui, _| {
                let _ = Select::new(tr("Texture depth"), Bind::bound(&mut material.texture_depth), &depths).show_picker(ui);
            });
            Field::new(tr("Source normals")).show(ui, |ui, _| {
                let _ = Select::new(tr("Source normals"), Bind::bound(&mut material.normal_y_down), &conventions).show_picker(ui);
            });
            Field::new(tr("Displacement scale")).show(ui, |ui, _| {
                let _ = NumberField::new(tr("Displacement scale"), Bind::bound(&mut scale)).range(0.0..=100.0).step(0.01).show(ui);
            });
        }
    });
    if let Some(scale) = scale {
        material.displacement_scale = scale as f32;
    }

    if tab == ExportTab::MaterialX {
        let graph = app.session.pkg.graph_by_name(&settings.material.root).map(|(_, graph)| graph);
        if crate::appearance::is_graphite(&craft_ui::runtime::env::Env::of(ui)) {
            super::outputs_section(ui, settings, &mut app.ui.export_closed, graph.as_slice());
        } else {
            outputs::table(ui, settings, &mut app.ui.export_closed, graph.as_slice());
        }
    }
    browse.get()
}

/// A folder for MaterialX, an archive path for MCMAT
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn ask_destination(app: &mut MaterialCraftApp, tab: ExportTab, root: &str) {
    use materialcraft_engine::formats::material::MATERIAL_EXT;

    let dialog = if tab == ExportTab::Mcmat {
        let graph = root.rsplit('/').next().unwrap_or(root);
        let file = format!("{}.{MATERIAL_EXT}", materialcraft_engine::formats::safe_file_name(graph));
        craft_host::PickRequest::save("export").file_name(file).filter("MaterialCraft material", &[MATERIAL_EXT])
    } else {
        craft_host::PickRequest::folder("export")
    };
    crate::native_dialogs::ask(app, dialog, crate::native_dialogs::Then::ExportDestination(tab));
}

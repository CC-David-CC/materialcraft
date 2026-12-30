//! Materials ▸ Add: the dialog that names a new material of the 3D view's scene

use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::dialog::HeldAnswer;
use craft_ui::form::Field;
use craft_ui::patterns::form_dialogs::FormDialog;
use craft_ui::text::TextField;
use serde_json::json;

use super::material_name::MaterialName;
use crate::{MaterialCraftApp, i18n::tr};

/// The open dialog: the draft name and the answer to OK while the command runs
#[derive(Default)]
pub(super) struct MaterialNameDialog {
    document: u64,
    draft: MaterialName,
    held: HeldAnswer<MaterialName>,
}

/// Opens the dialog
pub(super) fn open(app: &mut MaterialCraftApp) {
    app.view3d.naming_material = Some(MaterialNameDialog { document: app.session.document_id, ..MaterialNameDialog::default() });
}

pub(crate) fn is_open(app: &MaterialCraftApp) -> bool {
    app.view3d.naming_material.as_ref().is_some_and(|dialog| dialog.document == app.session.document_id)
}

/// Shows the dialog while it is open; OK adds the material, on no mesh part yet
pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut egui::Ui) {
    let Some(MaterialNameDialog { document, mut draft, mut held }) = app.view3d.naming_material.take() else { return };
    if document != app.session.document_id {
        return;
    }

    let named = !draft.0.trim().is_empty();
    let mut open = true;
    let form = FormDialog::new(tr("Enter Material Name"), Bind::bound(&mut draft))
        .opened(Bind::bound(&mut open))
        .held(&mut held)
        .ok_enabled(named)
        .opens_on_field(true);
    let output = crate::appearance::dialog::show_form(
        ui,
        form,
        |dialog| dialog.id_salt("material-name"),
        None,
        None,
        |ui, draft| {
            crate::appearance::dialog::form(ui, |ui| {
                Field::new(tr("Name")).show(ui, |ui, _| {
                    TextField::new(tr("Name"), Bind::bound(&mut draft.0)).sizing(Sizing::FillWidth).show(ui);
                });
            });
            !draft.0.trim().is_empty()
        },
    );

    if !open || output.closed.is_some() {
        return;
    }

    if let Some(filed) = held.take() {
        if app.run("view.3d.material.add", json!({"name": filed.0.trim()})).is_some() {
            held.answer(Ok(()));
            if held.finish().is_some() {
                return;
            }
        } else {
            // `app.run` already showed the engine's reason
            held.refuse(tr("The material could not be added.").into(), filed);
        }
    }

    app.view3d.naming_material = Some(MaterialNameDialog { document, draft, held });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::modality::{Blocker, Modality};

    #[test]
    fn opening_focuses_the_name_and_escape_keeps_the_scene_unchanged() {
        use egui_kittest::kittest::{By, Queryable};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        open(&mut app);
        let mut harness = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            })
            .build_ui_state(|ui, app| show(app, ui), app);
        harness.run_steps(4);
        assert!(harness.get(By::new().role(egui::accesskit::Role::TextInput).label("Name")).is_focused());
        harness.key_press(egui::Key::Escape);
        harness.run_steps(3);
        assert!(!is_open(harness.state()));
        assert!(harness.state().session.view3d.materials.is_empty());
    }

    #[test]
    fn naming_a_material_blocks_menus_and_the_draft_does_not_follow_a_document_switch() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let context = egui::Context::default();
        let document = app.session.document_id;
        open(&mut app);

        let modality = Modality::capture(&app, &context);
        assert_eq!(modality, Modality::Blocked(Blocker::Dialog));
        assert!(!modality.allows("file.newPackage"));

        app.run("file.newPackage", json!({"name": "Other"})).unwrap();
        let mut frame = context.run_ui(Default::default(), |ui| show(&mut app, ui));
        frame.textures_delta.clear();

        assert_ne!(app.session.document_id, document);
        assert!(app.view3d.naming_material.is_none());
        assert!(app.session.view3d.materials.is_empty());
    }
}

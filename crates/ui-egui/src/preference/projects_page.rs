//! Preferences ▸ Projects: the 3D view a new package and a reset start from

use craft_ui::buttons::Button;
use craft_ui::contract::{Gap, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::Row;
use craft_ui::patterns::preferences::{GroupSpec, PageSpec, PrefValue, RowKind, RowSpec};
use egui::Ui;
use materialcraft_engine::geom::view::{ENVIRONMENTS, environment_asset};

use super::edit_view;
use super::preferences_page::{PROJECTS, PROJECTS_TITLE};
use crate::i18n::tr;
use crate::state::Prefs;

const STATUS: &str = "projects.status";
const ENVIRONMENT: &str = "projects.environment";
const AMBIENT: &str = "projects.ambient";
const LIGHT_1: &str = "projects.light1";
const LIGHT_2: &str = "projects.light2";

fn default_view(prefs: &Prefs) -> std::borrow::Cow<'_, materialcraft_engine::View3d> {
    match &prefs.default_view3d {
        Some(view) => std::borrow::Cow::Borrowed(view),
        None => std::borrow::Cow::Owned(prefs.initial_view3d()),
    }
}

pub(super) fn page() -> PageSpec<'static> {
    let mut page = PageSpec::new(PROJECTS, tr(PROJECTS_TITLE), Vec::new());
    page.groups = vec![
        GroupSpec::new(
            Some(tr("Default 3D view")),
            vec![
                RowSpec::new(STATUS, tr("Default 3D view"), RowKind::CustomRows)
                    .keywords(tr("Use the built-in default"))
                    .help(tr("Save Current State As Default, in the 3D view's Scene menu, saves the whole view here")),
                RowSpec::new(ENVIRONMENT, tr("Default environment"), RowKind::Custom),
            ],
        ),
        GroupSpec::new(
            Some(tr("Default lighting state")),
            vec![
                RowSpec::new(AMBIENT, tr("Ambient Light"), RowKind::CustomRows),
                RowSpec::new(LIGHT_1, tr("Point Light 1"), RowKind::CustomRows),
                RowSpec::new(LIGHT_2, tr("Point Light 2"), RowKind::CustomRows),
            ],
        ),
    ];
    page
}

pub(super) fn set(prefs: &mut Prefs, key: &str, value: PrefValue) {
    match (key, value) {
        (AMBIENT, PrefValue::Bool(on)) => edit_view(prefs, |view| view.ambient.enabled = on),
        (LIGHT_1, PrefValue::Bool(on)) => edit_view(prefs, |view| view.lights[0].enabled = on),
        (LIGHT_2, PrefValue::Bool(on)) => edit_view(prefs, |view| view.lights[1].enabled = on),
        _ => {}
    }
}

pub(super) fn custom_row(prefs: &mut Prefs, ui: &mut Ui, key: &str) -> bool {
    match key {
        AMBIENT | LIGHT_1 | LIGHT_2 => {
            let view = default_view(prefs);
            let (label, mut on) = match key {
                AMBIENT => (tr("Ambient Light"), view.ambient.enabled),
                LIGHT_1 => (tr("Point Light 1"), view.lights[0].enabled),
                _ => (tr("Point Light 2"), view.lights[1].enabled),
            };
            let changed = super::check(ui, label, &mut on);
            if changed {
                set(prefs, key, PrefValue::Bool(on));
            }
            changed
        }
        ENVIRONMENT => {
            let current = &default_view(prefs).environment;
            let mut selected = environment_asset(current).map_or_else(|| current.clone(), |(id, _)| id.to_owned());
            let options = ENVIRONMENTS.iter().map(|&(id, file)| (id.to_owned(), file));
            let changed = super::choice(ui, tr("Default environment"), &mut selected, options);
            if changed {
                edit_view(prefs, |view| view.environment = selected);
            }
            changed
        }
        STATUS => {
            let custom = prefs.default_view3d.is_some();
            let mut pressed = false;
            Row::new().wrap(true).gap(Gap::Section).show(ui, |ui, _| {
                let status = if custom { tr("A saved default is in use") } else { tr("The built-in default is in use") };
                Text::new(status).shade(Shade::Muted).show(ui);
                if custom {
                    pressed = clicked(&Button::new(tr("Use the built-in default")).show(ui));
                }
            });
            if pressed {
                prefs.default_view3d = None;
            }
            pressed
        }
        _ => false,
    }
}

pub(super) fn reset(prefs: &mut Prefs, defaults: &Prefs) {
    prefs.default_view3d = defaults.default_view3d.clone();
}

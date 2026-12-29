//! Preferences ▸ 3D View: what a new 3D view shows and how its camera moves

use craft_ui::patterns::preferences::{GroupSpec, PageSpec, PrefValue, RowKind, RowSpec};
use egui::Ui;
use materialcraft_engine::geom::view::Background;

use super::preferences_page::{VIEW3D, VIEW3D_TITLE};
use super::{choice, edit_view, slider};
use crate::i18n::tr;
use crate::state::Prefs;

const BACKGROUND: &str = "view3d.environmentBackground";
const SAMPLES: &str = "view3d.samples";
const PAN_LIMIT: &str = "view3d.panLimit";
const PAN_SPEED: &str = "view3d.panSpeed";

/// The renderer's rays per pixel side and the labels in the sample count list.
const SAMPLE_COUNTS: [(u32, &str); 4] = [(1, "Low (1 spp)"), (2, "Medium (4 spp)"), (3, "9 spp"), (4, "High (16 spp)")];
/// The furthest the 3D camera's target may move from the mesh, in mesh radii
const MAX_PAN_LIMIT: f64 = 20.0;

pub(super) fn page() -> PageSpec<'static> {
    let mut page = PageSpec::new(VIEW3D, tr(VIEW3D_TITLE), Vec::new());
    page.groups = vec![
        GroupSpec::new(
            Some(tr("Display")),
            vec![
                RowSpec::new(BACKGROUND, tr("Background"), RowKind::Custom).keywords(tr("Environment shown behind the mesh by default")),
                RowSpec::new(SAMPLES, tr("Sample count"), RowKind::Custom),
            ],
        ),
        GroupSpec::new(
            Some(tr("Camera")),
            vec![RowSpec::new(PAN_LIMIT, tr("3D pan limit (mesh radii)"), RowKind::Custom), RowSpec::new(PAN_SPEED, tr("3D pan speed"), RowKind::Custom)],
        ),
    ];
    page
}

pub(super) fn set(prefs: &mut Prefs, key: &str, value: PrefValue) {
    if let (BACKGROUND, PrefValue::Bool(shown)) = (key, value) {
        edit_view(prefs, |view| view.background = if shown { Background::Environment } else { materialcraft_engine::View3d::default().background });
    }
}

pub(super) fn custom_row(prefs: &mut Prefs, ui: &mut Ui, key: &str) -> bool {
    if key == BACKGROUND {
        let mut shown = prefs.initial_view3d().background == Background::Environment;
        let changed = super::check(ui, tr("Environment shown behind the mesh by default"), &mut shown);
        if changed {
            set(prefs, key, PrefValue::Bool(shown));
        }
        return changed;
    }
    if key == SAMPLES {
        let mut samples = prefs.initial_view3d().samples;
        let options = SAMPLE_COUNTS.into_iter().map(|(count, label)| (count, tr(label)));
        let changed = choice(ui, tr("Sample count"), &mut samples, options);
        if changed {
            edit_view(prefs, |view| view.samples = samples);
        }
        return changed;
    }
    let (label, value, range, step, decimals) = match key {
        PAN_LIMIT => (tr("3D pan limit (mesh radii)"), &mut prefs.camera.pan_limit, 0.0..=MAX_PAN_LIMIT, 0.1, 1),
        PAN_SPEED => (tr("3D pan speed"), &mut prefs.camera.pan_speed, 0.1..=4.0, 0.01, 2),
        _ => return false,
    };
    let mut shown = f64::from(*value);
    let changed = slider(ui, label, &mut shown, range, step, decimals);
    if changed {
        *value = shown as f32;
    }
    changed
}

pub(super) fn reset(prefs: &mut Prefs, defaults: &Prefs) {
    prefs.camera = defaults.camera;
    if let Some(view) = &mut prefs.default_view3d {
        let built_in = materialcraft_engine::View3d::default();
        view.background = built_in.background;
        view.samples = built_in.samples;
    }
}

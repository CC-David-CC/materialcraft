//! Preferences ▸ General: recent packages, history, language, appearance, views, autosave and previews

use craft_theme::{ModeChoice, ThemePair};
use craft_ui::contract::Entry;
use craft_ui::patterns::preferences::{GroupSpec, PageSpec, PrefValue, RowKind, RowSpec};
use egui::Ui;

use super::preferences_page::{GENERAL, GENERAL_TITLE};
use super::{Texts, slider, whole};
use crate::i18n::tr;
use crate::state::{AppearanceChoice, Prefs};
use crate::theme::Accent;

const RECENT: &str = "general.recent";
const UNDO: &str = "general.undo";
const LANGUAGE: &str = "general.language";
const BRIGHTNESS: &str = "general.brightness";
const SCALE: &str = "general.scale";
const INVERT_ZOOM: &str = "general.invertZoom";
#[cfg(not(target_arch = "wasm32"))]
const AUTOSAVE: &str = "general.autosave";
#[cfg(not(target_arch = "wasm32"))]
const VERSIONS: &str = "general.autosaveVersions";
const COOK_CACHE: &str = "general.cookCache";
#[cfg(not(target_arch = "wasm32"))]
const GPU_FILTERS: &str = "general.gpuFilters";

fn cook_cache_range() -> std::ops::RangeInclusive<i64> {
    0..=i64::from(materialcraft_engine::CookResources::MAX_CACHE_MIB)
}
/// The Brightness options' ids: the index of each `appearance::brightness_choices` entry.
const BRIGHTNESS_IDS: [&str; 4] = ["0", "1", "2", "3"];
const ACCENT: &str = "general.accent";
/// The Accent color options' ids, in the order of `Accent::ALL`: the names the settings file stores.
const ACCENT_IDS: [&str; 8] = ["cyan", "copper", "coral", "blue", "violet", "green", "amber", "pink"];

/// The most undo steps the history slider reaches
const MAX_UNDO_STEPS: f64 = 10_000.0;
/// The longest autosave interval the slider reaches, in minutes
#[cfg(not(target_arch = "wasm32"))]
const MAX_AUTOSAVE_MINUTES: f64 = 60.0;
/// The interface scale the slider spans
const SCALES: std::ops::RangeInclusive<f64> = 0.75..=2.0;

fn recent_range() -> std::ops::RangeInclusive<i64> {
    1..=Prefs::MAX_RECENT as i64
}

#[cfg(not(target_arch = "wasm32"))]
fn versions_range() -> std::ops::RangeInclusive<i64> {
    1..=i64::from(Prefs::MAX_AUTOSAVE_VERSIONS)
}

/// Give `appearance` the theme and mode of the Brightness entry at `at`. An index past the last entry changes nothing.
pub(crate) fn set_brightness(appearance: &mut AppearanceChoice, at: usize) {
    if let Some((theme, mode)) = crate::appearance::brightness_choices().get(at).cloned() {
        appearance.theme = Some(theme);
        appearance.mode = Some(mode);
    }
}

/// The Brightness entry `appearance` shows: the one equal to its theme and mode, with the app defaults where it
/// chooses nothing; a choice none of the entries equals shows the app-default entry.
pub(crate) fn brightness(appearance: &AppearanceChoice) -> usize {
    let defaults = crate::appearance::app_defaults();
    let choices = crate::appearance::brightness_choices();
    let at = |theme: &ThemePair, mode: ModeChoice| choices.iter().position(|(t, m)| t == theme && *m == mode);
    at(appearance.theme.as_ref().unwrap_or(&defaults.theme), appearance.mode.unwrap_or(defaults.mode))
        .or_else(|| at(&defaults.theme, defaults.mode))
        .unwrap_or(0)
}

pub(super) fn page<'a>(prefs: &'a Prefs, _texts: &'a Texts) -> PageSpec<'a> {
    let languages = crate::i18n::offered().iter().map(|language| Entry::new(language.code, language.name)).collect();
    let brightness_value = BRIGHTNESS_IDS.get(brightness(&prefs.appearance)).copied().unwrap_or(BRIGHTNESS_IDS[0]);
    let brightness_options = BRIGHTNESS_IDS.iter().zip(crate::appearance::brightness_labels()).map(|(id, label)| Entry::new(*id, tr(label))).collect();
    let accent_value = Accent::ALL.iter().position(|accent| *accent == prefs.accent).and_then(|at| ACCENT_IDS.get(at)).copied().unwrap_or(ACCENT_IDS[0]);
    let accent_options = ACCENT_IDS.iter().zip(Accent::ALL).map(|(id, accent)| Entry::new(*id, tr(accent.label()))).collect();
    let mut groups = vec![
        GroupSpec::new(
            Some(tr("Recent documents")),
            vec![RowSpec::new(RECENT, tr("Recent packages list contains"), RowKind::int(prefs.recent_limit as i64, recent_range()).unit_text(tr("packages")))],
        ),
        GroupSpec::new(Some(tr("History")), vec![RowSpec::new(UNDO, tr("Undo history (steps)"), RowKind::Custom)]),
        GroupSpec::new(Some(tr("Language")), vec![RowSpec::new(LANGUAGE, tr("Language"), RowKind::choice(prefs.language.as_str(), languages))]),
        GroupSpec::new(
            Some(tr("Appearance")),
            vec![
                RowSpec::new(BRIGHTNESS, tr("Brightness"), RowKind::choice(brightness_value, brightness_options)),
                RowSpec::new(ACCENT, tr("Accent color"), RowKind::choice(accent_value, accent_options)),
                RowSpec::new(SCALE, tr("Interface scale"), RowKind::Custom),
            ],
        ),
        GroupSpec::new(Some(tr("Views")), vec![RowSpec::new(INVERT_ZOOM, tr("Invert zoom in views"), RowKind::Bool(prefs.invert_zoom))]),
    ];
    #[cfg(not(target_arch = "wasm32"))]
    groups.push(GroupSpec::new(
        Some(tr("Auto backup")),
        vec![
            RowSpec::new(AUTOSAVE, tr("Autosave every (minutes, 0 = off)"), RowKind::Custom),
            RowSpec::new(VERSIONS, tr("Keep up to"), RowKind::int(i64::from(prefs.autosave_versions), versions_range()).unit_text(tr("versions")))
                .help(&_texts.autosave_help),
        ],
    ));
    groups.push(GroupSpec::new(
        Some(tr("Cooker")),
        vec![
            RowSpec::new(COOK_CACHE, tr("Cook cache limit (MiB, 0 = off)"), RowKind::int(i64::from(prefs.cook_resources.cache_mib), cook_cache_range()))
                .help(tr("Memory for reusing previous node outputs. Open previews also hold their displayed images.")),
            #[cfg(not(target_arch = "wasm32"))]
            RowSpec::new(GPU_FILTERS, tr("Allow GPU filters"), RowKind::Bool(prefs.cook_resources.gpu_filters))
                .help(tr("Eligible filters can use the GPU. Other filters run on the CPU.")),
        ],
    ));

    let mut page = PageSpec::new(GENERAL, tr(GENERAL_TITLE), Vec::new());
    page.groups = groups;
    page
}

pub(super) fn set(prefs: &mut Prefs, key: &str, value: PrefValue) {
    match (key, value) {
        (COOK_CACHE, PrefValue::Int(mib)) => {
            if let Some(value) = whole(mib, cook_cache_range()) {
                prefs.cook_resources.cache_mib = value;
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        (GPU_FILTERS, PrefValue::Bool(on)) => prefs.cook_resources.gpu_filters = on,
        (RECENT, PrefValue::Int(count)) => {
            if let Some(count) = whole(count, recent_range()) {
                prefs.recent_limit = count;
            }
        }
        (LANGUAGE, PrefValue::Choice(code)) => prefs.language = code,
        (BRIGHTNESS, PrefValue::Choice(id)) => {
            if let Ok(at) = id.parse() {
                set_brightness(&mut prefs.appearance, at);
            }
        }
        (ACCENT, PrefValue::Choice(id)) => {
            if let Some(accent) = ACCENT_IDS.iter().position(|known| *known == id).and_then(|at| Accent::ALL.get(at)) {
                prefs.accent = *accent;
            }
        }
        (INVERT_ZOOM, PrefValue::Bool(on)) => prefs.invert_zoom = on,
        #[cfg(not(target_arch = "wasm32"))]
        (VERSIONS, PrefValue::Int(count)) => {
            if let Some(count) = whole(count, versions_range()) {
                prefs.autosave_versions = count;
            }
        }
        _ => {}
    }
}

pub(super) fn custom_row(prefs: &mut Prefs, ui: &mut Ui, key: &str) -> bool {
    match key {
        UNDO => {
            let mut steps = f64::from(prefs.history.undo_limit);
            let changed = slider(ui, tr("Undo history (steps)"), &mut steps, 1.0..=MAX_UNDO_STEPS, 1.0, 0);
            if changed {
                prefs.history.undo_limit = steps.round() as u32;
            }
            changed
        }
        SCALE => {
            let mut scale = f64::from(prefs.ui_scale);
            let changed = slider(ui, tr("Interface scale"), &mut scale, SCALES, 0.01, 2);
            if changed {
                prefs.ui_scale = scale as f32;
            }
            changed
        }
        #[cfg(not(target_arch = "wasm32"))]
        AUTOSAVE => {
            let mut minutes = f64::from(prefs.autosave_minutes);
            let changed = slider(ui, tr("Autosave every (minutes, 0 = off)"), &mut minutes, 0.0..=MAX_AUTOSAVE_MINUTES, 1.0, 0);
            if changed {
                prefs.autosave_minutes = minutes.round() as u32;
            }
            changed
        }
        _ => false,
    }
}

pub(super) fn reset(prefs: &mut Prefs, defaults: &Prefs) {
    prefs.recent_limit = defaults.recent_limit;
    prefs.history = defaults.history;
    prefs.language = defaults.language.clone();
    prefs.appearance.theme = defaults.appearance.theme.clone();
    prefs.appearance.mode = defaults.appearance.mode;
    prefs.accent = defaults.accent;
    prefs.ui_scale = defaults.ui_scale;
    prefs.invert_zoom = defaults.invert_zoom;
    prefs.autosave_minutes = defaults.autosave_minutes;
    prefs.autosave_versions = defaults.autosave_versions;
    prefs.cook_resources = defaults.cook_resources;
}

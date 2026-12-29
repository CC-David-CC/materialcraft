//! Preferences ▸ General: recent packages, history, language, appearance, views, autosave, previews and CPU resources.

use craft_theme::{ModeChoice, ThemePair};
use craft_ui::patterns::preferences::{GroupSpec, PageSpec, PrefValue, RowKind, RowSpec};
use egui::Ui;

use super::preferences_page::{GENERAL, GENERAL_TITLE};
use super::{Texts, choice, slider, whole};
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
#[cfg(not(target_arch = "wasm32"))]
const WORK_THREADS: &str = "general.workThreads";
#[cfg(not(target_arch = "wasm32"))]
const RESERVED_CORES: &str = "general.reservedCores";

fn cook_cache_range() -> std::ops::RangeInclusive<i64> {
    0..=i64::from(materialcraft_engine::CookResources::MAX_CACHE_MIB)
}
const ACCENT: &str = "general.accent";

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
    let mut groups = vec![
        GroupSpec::new(
            Some(tr("Documents and history")),
            vec![
                RowSpec::new(RECENT, tr("Recent packages list contains"), RowKind::int(prefs.recent_limit as i64, recent_range())),
                RowSpec::new(UNDO, tr("Undo history (steps)"), RowKind::Custom),
            ],
        ),
        GroupSpec::new(
            Some(tr("Appearance")),
            vec![
                RowSpec::new(LANGUAGE, tr("Language"), RowKind::Custom),
                RowSpec::new(BRIGHTNESS, tr("Brightness"), RowKind::Custom),
                RowSpec::new(ACCENT, tr("Accent color"), RowKind::Custom),
                RowSpec::new(SCALE, tr("Interface scale"), RowKind::Custom),
                RowSpec::new(INVERT_ZOOM, tr("Views"), RowKind::Custom).keywords(tr("Invert zoom in views")),
            ],
        ),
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
            RowSpec::new(GPU_FILTERS, tr("Acceleration"), RowKind::Custom)
                .keywords(tr("Allow GPU filters"))
                .help(tr("Eligible filters can use the GPU. Other filters run on the CPU.")),
        ],
    ));
    #[cfg(not(target_arch = "wasm32"))]
    groups.push(GroupSpec::new(
        Some(tr("Resources")),
        vec![
            RowSpec::new(WORK_THREADS, tr("CPU worker limit"), RowKind::Custom)
                .keywords("resources CPU threads cores parallelism")
                .enabled(materialcraft_engine::CookResources::available_threads() > 1)
                .help(tr("Limits the shared CPU worker pool after restart. The maximum uses the available thread count.")),
            RowSpec::new(RESERVED_CORES, tr("Cores reserved for the UI"), RowKind::Custom)
                .keywords("resources CPU threads save packages")
                .help(tr("Applies when preparing dependencies for a multi-package save. At least one worker stays active.")),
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
        INVERT_ZOOM => super::check(ui, tr("Invert zoom in views"), &mut prefs.invert_zoom),
        #[cfg(not(target_arch = "wasm32"))]
        GPU_FILTERS => super::check(ui, tr("Allow GPU filters"), &mut prefs.cook_resources.gpu_filters),
        LANGUAGE => {
            let languages = crate::i18n::offered().iter().map(|language| (language.code.to_owned(), language.name));
            choice(ui, tr("Language"), &mut prefs.language, languages)
        }
        BRIGHTNESS => {
            let mut index = brightness(&prefs.appearance);
            let changed = choice(ui, tr("Brightness"), &mut index, crate::appearance::brightness_labels().into_iter().enumerate());
            if changed {
                set_brightness(&mut prefs.appearance, index);
            }
            changed
        }
        ACCENT => {
            use crate::toolbar::dropdown::Picker as _;
            use craft_ui::contract::{Bind, Entry};
            use craft_ui::pickers::Select;
            let colors = crate::appearance::accent_swatches(ui, prefs);
            let entries = Accent::ALL.map(|accent| Entry::new(accent, tr(accent.label())));
            Select::new(tr("Accent color"), Bind::bound(&mut prefs.accent), &entries)
                .picture(move |accent, cx, rect| {
                    if let Some(i) = Accent::ALL.iter().position(|value| value == accent) {
                        let style = cx.style_cx();
                        let side = rect.width().min(rect.height()).min(style.tokens.size.icon.sm);
                        let square = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(side));
                        let edge = egui::Stroke::new(style.tokens.stroke.thin, craft_ui::style::rgba_color(style.tokens.color.text.muted));
                        cx.painter.rect(square, 0.0, colors[i], edge, egui::StrokeKind::Inside);
                    }
                })
                .show_picker(ui)
                .events
                .landed()
                .is_some()
        }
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
        #[cfg(not(target_arch = "wasm32"))]
        WORK_THREADS => {
            let available = materialcraft_engine::CookResources::available_threads();
            let limit = prefs.cook_resources.work_threads;
            let mut shown = f64::from(if limit == 0 { available } else { limit.min(available) });
            if !slider(ui, tr("CPU worker limit"), &mut shown, 1.0..=f64::from(available), 1.0, 0) {
                return false;
            }
            // The end of the slider follows available CPUs on the next machine too.
            let threads = shown.round() as u32;
            prefs.cook_resources.work_threads = if threads == available { 0 } else { threads };
            true
        }
        #[cfg(not(target_arch = "wasm32"))]
        RESERVED_CORES => {
            let available = materialcraft_engine::CookResources::available_threads();
            let mut shown = f64::from(prefs.cook_resources.reserved_cores.min(available));
            let changed = slider(ui, tr("Cores reserved for the UI"), &mut shown, 0.0..=f64::from(available), 1.0, 0);
            if changed {
                prefs.cook_resources.reserved_cores = shown.round() as u32;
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

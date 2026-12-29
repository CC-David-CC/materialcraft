//! Edit ▸ Preferences: the framework's preferences window over a staged copy of the preferences and the
//! shortcuts. Edits change only the copy; OK and Apply write it to `ui.prefs` and `ui.shortcut_overrides`
//! and push it into the session, Cancel (or closing the window) drops it. Language, theme and scale take effect on
//! Apply, never as a preview.

mod classic;
mod general_page;
mod gesture_rows;
mod graph_page;
mod library_page;
mod preferences_page;
mod preferences_state;
mod projects_page;
mod shortcut_edit;
mod shortcut_response;
mod shortcut_slots;
mod shortcut_tab;
mod shortcuts_page;
mod trackpad_capture;
mod view3d_page;

use std::ops::RangeInclusive;

use craft_ui::contract::{Bind, Entry};
use craft_ui::form::{SliderField, SliderFieldLayout};
use craft_ui::patterns::preferences::{PageSpec, PrefValue, PreferencesDraft, PreferencesModel};
use craft_ui::pickers::Select;
use egui::Ui;

#[cfg(any(target_os = "macos", test))]
pub(crate) use general_page::{brightness, set_brightness};
pub(crate) use preferences_page::PAGES;
pub(crate) use preferences_state::{Draft, State, merge_shortcuts};
pub(crate) use trackpad_capture::TrackpadCapture;

use crate::MaterialCraftApp;
use crate::i18n::tr;
use crate::state::Prefs;
use crate::toolbar::dropdown::Picker as _;

/// The Preferences window, shown on every pass while `ui.windows.preferences` is set: staged mode, where `apply`
/// writes `ui.prefs` and `ui.shortcut_overrides`. The draft is made when the window opens and dropped when it closes.
// The integration tests drive the window through this function with the component harness.
pub fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    if app.ui.preferences.draft.is_none() {
        app.ui.preferences.draft = Some(Draft::of(&app.ui.prefs, &app.ui.shortcut_overrides));
    }

    // The window's state is out of `app` for the call, so its binding and the model's `&mut app` do not overlap
    let mut window = std::mem::take(&mut app.ui.preferences.window);
    window.selected = app.ui.preferences_page.clone();
    let model = PrefsDraft::new(app, ui.ctx());
    let closed = classic::show(ui, &mut window, model);
    if window.selected != app.ui.preferences_page {
        app.ui.preferences.capturing = None;
        app.ui.preferences_page = window.selected.clone();
    }
    app.ui.preferences.window = window;

    if closed {
        app.ui.windows.preferences = false;
        discard(app);
    }
}

/// Drops the open window's staged edits, the AI Agents page's included, as closing the window does.
pub(crate) fn discard(app: &mut MaterialCraftApp) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(agents) = app.agents.as_mut() {
        agents.discard_draft();
    }
    app.ui.preferences.draft = None;
    app.ui.preferences.capturing = None;
}

/// Row texts the pages borrow that are made at run time, not English keys.
struct Texts {
    /// Where the autosaved copies go (desktop only).
    #[cfg(not(target_arch = "wasm32"))]
    autosave_help: String,
}

impl Texts {
    fn new() -> Texts {
        Texts {
            #[cfg(not(target_arch = "wasm32"))]
            autosave_help: format!("{} {}", tr("The copies are numbered files in"), crate::user_dir("autosave").display()),
        }
    }
}

/// The window's model for one call of `show`: the rows read and write the draft at `app.ui.preferences.draft`.
pub(crate) struct PrefsDraft<'a> {
    app: &'a mut MaterialCraftApp,
    ctx: egui::Context,
    // Row text includes preview names and an autosave folder path made at run time.
    texts: Texts,
}

impl<'a> PrefsDraft<'a> {
    fn new(app: &'a mut MaterialCraftApp, ctx: &egui::Context) -> PrefsDraft<'a> {
        PrefsDraft { app, ctx: ctx.clone(), texts: Texts::new() }
    }

    /// The staged preferences; the committed ones while no draft exists, as nothing has been edited then.
    fn prefs(&self) -> &Prefs {
        self.app.ui.preferences.draft.as_ref().map_or(&self.app.ui.prefs, |draft| &draft.prefs)
    }

    fn draft_mut(&mut self) -> &mut Draft {
        let ui = &mut self.app.ui;
        ui.preferences.draft.get_or_insert_with(|| Draft::of(&ui.prefs, &ui.shortcut_overrides))
    }
}

/// The page id a row key starts with (`"general.recent"` is on `"general"`).
fn page_of(key: &str) -> &str {
    key.split_once('.').map_or(key, |(page, _)| page)
}

impl PreferencesModel for PrefsDraft<'_> {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let prefs = self.prefs();
        vec![
            general_page::page(prefs, &self.texts),
            projects_page::page(prefs),
            graph_page::page(prefs),
            view3d_page::page(),
            library_page::page(prefs),
            shortcuts_page::page(self.app.ui.preferences.shortcut_tab),
        ]
        .into_iter()
        // The AI Agents page: on the desktop (with the suite's `AI-MCP` flag the launcher's view, without it Let AI agents
        // use this window, Allow Agent Control and Control Port)
        .chain(agents_page_shown(self.app).then(|| PageSpec::custom(preferences_page::AGENTS, tr(preferences_page::AGENTS_TITLE))))
        .collect()
    }

    fn set(&mut self, key: &str, value: PrefValue) {
        let prefs = &mut self.draft_mut().prefs;
        match page_of(key) {
            preferences_page::GENERAL => general_page::set(prefs, key, value),
            preferences_page::PROJECTS => projects_page::set(prefs, key, value),
            preferences_page::GRAPH => graph_page::set(prefs, key, value),
            preferences_page::VIEW3D => view3d_page::set(prefs, key, value),
            preferences_page::LIBRARY => library_page::set(prefs, key, value),
            _ => {}
        }
    }

    fn custom_row(&mut self, ui: &mut Ui, key: &str) -> bool {
        match page_of(key) {
            preferences_page::GENERAL => general_page::custom_row(&mut self.draft_mut().prefs, ui, key),
            preferences_page::PROJECTS => projects_page::custom_row(&mut self.draft_mut().prefs, ui, key),
            preferences_page::GRAPH => graph_page::custom_row(&mut self.draft_mut().prefs, ui, key),
            preferences_page::VIEW3D => view3d_page::custom_row(&mut self.draft_mut().prefs, ui, key),
            preferences_page::LIBRARY => library_page::custom_row(self, ui, key),
            preferences_page::SHORTCUTS => shortcuts_page::rows(self.app, ui),
            _ => false,
        }
    }

    fn custom_page(&mut self, ui: &mut Ui, page: &str) -> bool {
        if page == preferences_page::AGENTS {
            agents_page(self.app, ui);
        }
        false
    }

    fn reset_page(&mut self, page: &str) {
        if page == preferences_page::SHORTCUTS {
            shortcuts_page::reset(&mut self.app.ui.preferences, craft_ui::runtime::windows::os_of(&self.ctx));
            return;
        }
        let defaults = Prefs::default();
        let draft = self.draft_mut();
        match page {
            preferences_page::GENERAL => general_page::reset(&mut draft.prefs, &defaults),
            preferences_page::PROJECTS => projects_page::reset(&mut draft.prefs, &defaults),
            preferences_page::GRAPH => graph_page::reset(&mut draft.prefs, &defaults),
            preferences_page::VIEW3D => view3d_page::reset(&mut draft.prefs, &defaults),
            preferences_page::LIBRARY => library_page::reset(&mut draft.prefs, &defaults),
            _ => {}
        }
    }
}

impl PreferencesDraft for PrefsDraft<'_> {
    fn differs(&self) -> bool {
        let ui = &self.app.ui;
        ui.preferences.draft.as_ref().is_some_and(Draft::edited) || agent_settings_edited(self.app)
    }

    fn apply(&mut self) -> Result<(), String> {
        let Some(draft) = self.app.ui.preferences.draft.clone() else { return Ok(()) };
        let ui = &mut self.app.ui;
        let overrides = shortcuts_page::checked_overrides(&draft, &ui.shortcut_overrides, &self.ctx)?;
        ui.prefs = shortcuts_page::checked_prefs(&draft, &ui.prefs, &self.ctx)?;
        ui.shortcut_overrides = overrides;
        crate::i18n::set_language(&ui.prefs.language);
        self.app.apply_prefs();

        // `apply_prefs` bounds some values; the draft starts again from what was committed, so Apply disables itself
        let ui = &mut self.app.ui;
        ui.preferences.draft = Some(Draft::of(&ui.prefs, &ui.shortcut_overrides));
        // A failed agent-settings save keeps its edits on the AI Agents page and the window open with the message
        apply_agent_settings(self.app)
    }

    fn cancel(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(agents) = self.app.agents.as_mut() {
            agents.discard_draft();
        }
        let ui = &mut self.app.ui;
        ui.preferences.draft = Some(Draft::of(&ui.prefs, &ui.shortcut_overrides));
        ui.preferences.capturing = None;
    }
}

/// Preferences supplies the field and its label. Show the native choice through the same picker as Properties.
fn choice<T: craft_behavior::Value>(ui: &mut Ui, label: &'static str, value: &mut T, options: impl IntoIterator<Item = (T, &'static str)>) -> bool {
    let entries: Vec<_> = options.into_iter().map(|(value, name)| Entry::new(value, name)).collect();
    Select::new(label, Bind::bound(value), &entries).show_picker(ui).events.landed().is_some()
}

/// A labeled checkbox in the same field column as the page's other controls.
fn check(ui: &mut Ui, label: &'static str, value: &mut bool) -> bool {
    let before = *value;
    crate::toolbar::checkbox::bound(ui, label, value);
    *value != before
}

/// A slider and number field over `value` for a custom row, on one line under the row's label. Returns whether the
/// value changed this pass.
pub(super) fn slider(ui: &mut Ui, label: &str, value: &mut f64, range: RangeInclusive<f64>, step: f64, decimals: usize) -> bool {
    let before = *value;
    let field = SliderField::new(label.to_owned(), Bind::bound(value), range).layout(SliderFieldLayout::Inline).step(step).typed_decimals(decimals);
    let _ = crate::properties::show_slider(ui, field);
    *value != before
}

/// Edits the default 3D view through `edit`. Only an actual change makes a saved default out of the built-in one.
pub(super) fn edit_view(prefs: &mut Prefs, edit: impl FnOnce(&mut materialcraft_engine::View3d)) {
    let mut view = prefs.initial_view3d();
    let before = view.clone();
    edit(&mut view);
    if view != before {
        prefs.default_view3d = Some(view);
    }
}

/// `value` as a whole number held to `range`, for an integer row's edit.
pub(super) fn whole<T: TryFrom<i64>>(value: i64, range: RangeInclusive<i64>) -> Option<T> {
    T::try_from(value.clamp(*range.start(), *range.end())).ok()
}

/// Whether Preferences shows the AI Agents page: on the desktop, wherever the window keeps agent settings
#[cfg(not(target_arch = "wasm32"))]
fn agents_page_shown(app: &MaterialCraftApp) -> bool {
    app.agents.is_some()
}

#[cfg(target_arch = "wasm32")]
fn agents_page_shown(_: &MaterialCraftApp) -> bool {
    false
}

/// The AI Agents page: the shared page over the agent settings (with the suite's `AI-MCP` flag the launcher's switch,
/// the control port, the agent folders and what happens while MaterialCraft is closed; without it Let AI agents use this window,
/// Allow Agent Control and the control port)
#[cfg(not(target_arch = "wasm32"))]
fn agents_page(app: &mut MaterialCraftApp, ui: &mut Ui) {
    if let Some(agents) = app.agents.as_mut() {
        agents.page(ui);
    }
}

#[cfg(target_arch = "wasm32")]
fn agents_page(_: &mut MaterialCraftApp, _: &mut Ui) {}

/// Whether the AI Agents page holds edits that are not saved yet.
#[cfg(not(target_arch = "wasm32"))]
fn agent_settings_edited(app: &MaterialCraftApp) -> bool {
    app.agents.as_ref().is_some_and(|agents| agents.edited().is_some())
}

#[cfg(target_arch = "wasm32")]
fn agent_settings_edited(_: &MaterialCraftApp) -> bool {
    false
}

/// Apply or OK: the agent settings saved where `materialcraft-cli mcp` reads them and applied to the agent link; `Err`
/// when they were not saved. Only the person changes them: while an agent drives the window (its clicks may have
/// reached this button) nothing is saved, and a window started with `--control` (whose client may click it too) never
/// changes Let AI agents use this window, so no client grants itself agent access that outlives its run. Either way
/// the settings in use stay, the edits stay on the page and the window stays open with the reason, so the person can
/// press it again.
#[cfg(not(target_arch = "wasm32"))]
fn apply_agent_settings(app: &mut MaterialCraftApp) -> Result<(), String> {
    let driven = app.agent_driven();
    let Some(agents) = app.agents.as_mut() else { return Ok(()) };
    let Some(next) = agents.edited() else { return Ok(()) };
    let not_saved = tr("The AI agent settings were not saved");
    if driven {
        return Err(format!("{not_saved}: {}", tr("an AI agent is using the window; press the button again once it has finished")));
    }
    if agents.launched_with_control_flag() && next.connect_agents != agents.settings().connect_agents {
        let why = tr("MaterialCraft was started with --control; start it normally to change Let AI agents use this window");
        return Err(format!("{not_saved}: {why}"));
    }
    agents.set(next).map_err(|error| format!("{not_saved}: {error}"))
}

#[cfg(target_arch = "wasm32")]
fn apply_agent_settings(_: &mut MaterialCraftApp) -> Result<(), String> {
    Ok(())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use craft_automation::agents::AgentSwitch;
    use materialcraft_automation::agents::{AgentPrefs, read_settings, write_settings};

    fn app_with_agents(dir: &std::path::Path, control: bool) -> MaterialCraftApp {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        let save_dir = dir.to_path_buf();
        let save: crate::agents::SaveFn = Box::new(move |settings| write_settings(&save_dir, settings));
        let agents =
            crate::agents::Agents::new(Some(dir.to_path_buf()), "MaterialCraft test".into(), AgentSwitch::fixed(false, false), AgentPrefs::default(), save);
        app.agents = Some(if control { agents.launched_with_control(7) } else { agents });
        app
    }

    /// Ticks Let AI agents use this window on the AI Agents page and presses Apply.
    fn tick_allow_and_apply(app: &mut MaterialCraftApp) -> bool {
        let Some(agents) = app.agents.as_mut() else { return false };
        let mut shown = agents.settings().clone();
        shown.connect_agents = true;
        agents.stage_page(&shown);
        apply_agent_settings(app).is_ok()
    }

    /// An agent can't grant itself access: Let AI agents use this window ticked and applied by an agent's
    /// request (or the input it queued), or by a `--control` client, is not saved and stays off; the
    /// person's own Apply turns it on.
    #[test]
    fn only_the_person_gives_agents_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();

        let mut agent = app_with_agents(dir, false);
        agent.agent_request = true;
        assert!(!tick_allow_and_apply(&mut agent), "an agent's request saved its own consent");
        agent.agent_request = false;
        agent.agent_input = true;
        assert!(!tick_allow_and_apply(&mut agent), "an agent's queued clicks saved its own consent");
        assert!(!agent.agents.as_ref().unwrap().settings().connect_agents);

        let mut control = app_with_agents(dir, true);
        assert!(!tick_allow_and_apply(&mut control), "a --control client saved agent consent");
        assert!(!control.agents.as_ref().unwrap().settings().connect_agents);
        assert!(!read_settings(dir).connect_agents, "the consent reached the settings file");

        let mut person = app_with_agents(dir, false);
        assert!(tick_allow_and_apply(&mut person));
        assert!(person.agents.as_ref().unwrap().settings().connect_agents);
        assert!(read_settings(dir).connect_agents, "the person's choice is saved where the CLI reads it");
    }
}

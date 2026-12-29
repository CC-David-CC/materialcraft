//! Pointer events for the preferences recorder are consumed before widgets see the click.
//! The draft has the same per-alternative editing model as application and node shortcuts.

use super::TrackpadCapture;
use super::shortcut_edit::ShortcutEdit as Edit;
use super::shortcut_response::ShortcutResponse as Response;
use super::shortcut_slots::ShortcutSlots as Slots;
use craft_behavior::ColumnWidth;
use craft_keymap::{Key, Platform};
use craft_ui::contract::{Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Elide, Shade, Text};
use craft_ui::layout_components::Grid;
use craft_ui::style::TypeRole;
use egui::Ui;

use super::preferences_state::State;
use crate::gesture::Gesture;
use crate::i18n::tr;

pub(super) type Capture = (String, usize);

pub(super) fn rows(ui: &mut Ui, state: &mut State, platform: Platform) -> bool {
    const COLUMNS: [ColumnWidth; 3] = [ColumnWidth::fill(3.6), ColumnWidth::fill(2.0), ColumnWidth::fill(1.1)];
    if let Some(edit) = TrackpadCapture::take(ui.ctx(), state) {
        state.recorded = Some(edit);
    }

    let Some(draft) = &mut state.draft else { return false };
    let prefs = &mut draft.prefs;
    let search = state.shortcut_search.to_lowercase();
    let filter = state.shortcut_key_search.to_lowercase();
    let mut changed = false;
    let mut found = false;
    for (group, actions) in Gesture::GROUPS {
        let mut first = true;
        for &action in actions {
            let keys = action.bindings(prefs).iter().map(|key| key.display(platform)).collect::<Vec<_>>();
            let name = tr(action.label());
            if state.only_assigned && keys.is_empty()
                || !search.is_empty() && ![name, tr(group)].iter().any(|s| s.to_lowercase().contains(&search))
                || !filter.is_empty() && !keys.iter().any(|key| key.to_lowercase().contains(&filter))
            {
                continue;
            }
            if first {
                first = false;
                found = true;
                Grid::new(&COLUMNS).fill_width().id_salt(group).show(ui, |ui, _| {
                    for title in [tr(group).to_uppercase(), tr("SHORTCUT").into()] {
                        let _ = Text::new(title).role(TypeRole::BodyStrong).show(ui);
                    }
                });
            }
            let waiting = state.capturing.as_ref().filter(|(id, _)| id == action.label()).map(|(_, slot)| *slot);
            let slots = Slots { label: name, keys: &keys, customized: prefs.gestures.contains_key(&action), waiting, recorded: state.recorded, mouse: true };
            let mut response = Response::default();
            for slot in 0..slots.count() {
                Grid::new(&COLUMNS).fill_width().id_salt((action, slot)).show(ui, |ui, _| {
                    let _ = Text::new(if slot == 0 { name } else { "" }).elide(Elide::End).tooltip(name).show(ui);
                    slots.draw(ui, slot, &mut response);
                });
            }
            if let Some(slot) = response.start {
                state.capturing = Some((action.label().into(), slot));
                state.recorded = None;
            }
            if let Some((slot, edit)) = response.edit {
                match edit {
                    Edit::Reset => action.reset(prefs, platform),
                    Edit::Key(key) if key.key == Key::Escape => {
                        state.capturing = None;
                        state.recorded = None;
                        continue;
                    }
                    Edit::Key(_) | Edit::Clear => action.assign(prefs, platform, slot, None),
                    Edit::Pointer(input) => action.assign(prefs, platform, slot, Some(input)),
                    Edit::TooMany => {
                        state.recorded = Some(edit);
                        continue;
                    }
                }
                state.capturing = None;
                state.recorded = None;
                changed = true;
            }
        }
    }
    if !found {
        let _ = Text::new(tr("No matching shortcuts")).shade(Shade::Muted).show(ui);
    }
    TrackpadCapture::listen(ui.ctx(), state);
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MaterialCraftApp;
    use crate::gesture::{Button, Pointer};
    use crate::preferences::{Draft, shortcut_tab::ShortcutTab};
    use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, RawInput, TouchPhase, ViewportId, ViewportInfo, pos2, vec2};

    #[test]
    fn only_input_in_the_preferences_viewport_records_a_gesture() {
        let click = Event::PointerButton { pos: pos2(10.0, 10.0), button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::SHIFT };
        let scroll = Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0.0, 1.0),
            phase: TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: MouseWheelSource::Trackpad,
        };
        let cases = [
            (Gesture::Pan, click, Pointer { button: Button::Right, key: None, mods: craft_keymap::Mods::SHIFT }),
            (Gesture::Pan, scroll, Pointer::plain(Button::Scroll)),
            (Gesture::Zoom, Event::Zoom(1.1), Pointer::plain(Button::Pinch)),
        ];

        for (action, event, expected) in cases {
            let ctx = egui::Context::default();
            MaterialCraftApp::install_headless_runtime(&ctx, None).unwrap();
            let preferences = ViewportId::from_hash_of("preferences");
            let mut draft = Draft::of(&Default::default(), &Default::default());
            draft.prefs.gestures.insert(action, Vec::new());
            let mut state =
                State { shortcut_tab: ShortcutTab::Mouse, capturing: Some((action.label().to_owned(), 0)), draft: Some(draft), ..Default::default() };
            let frame = |state: &mut State, viewport_id, events| {
                let mut input = RawInput { viewport_id, events, ..Default::default() };
                input.viewports.insert(preferences, ViewportInfo { parent: Some(ViewportId::ROOT), ..Default::default() });
                let mut output = ctx.run_ui(input, |ui| {
                    if viewport_id == preferences {
                        rows(ui, state, Platform::current());
                    }
                });
                output.textures_delta.clear();
            };

            for _ in 0..3 {
                frame(&mut state, preferences, vec![]);
            }
            frame(&mut state, ViewportId::ROOT, vec![event.clone()]);
            frame(&mut state, preferences, vec![]);
            assert!(state.capturing.is_some(), "the main window must not assign {expected:?}");

            frame(&mut state, preferences, vec![event]);
            let prefs = &state.draft.as_ref().unwrap().prefs;
            assert!(action.matches(prefs, Platform::current(), expected), "the child should assign {expected:?}");
            assert!(state.capturing.is_none());
        }
    }
}

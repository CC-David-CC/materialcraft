use crate::state::Prefs;

/// The staged preferences and shortcut overrides the open window edits until OK or Apply.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Draft {
    /// The staged preferences.
    pub(super) prefs: Prefs,
    /// The staged shortcut overrides.
    pub(super) overrides: craft_keymap::Overrides,
    /// The committed preferences the draft started from, which tell the user's edits apart.
    pub(super) base_prefs: Prefs,
    /// The committed shortcut overrides the draft started from.
    pub(super) base_overrides: craft_keymap::Overrides,
}

impl Draft {
    /// A draft equal to the committed `prefs` and `overrides`.
    pub(super) fn of(prefs: &Prefs, overrides: &craft_keymap::Overrides) -> Draft {
        Draft { prefs: prefs.clone(), overrides: overrides.clone(), base_prefs: prefs.clone(), base_overrides: overrides.clone() }
    }

    /// Whether the user changed anything in the draft.
    pub(super) fn edited(&self) -> bool {
        self.prefs != self.base_prefs || self.overrides != self.base_overrides
    }

    /// `committed` with the fields the user changed in the draft, down to nested fields, so Apply keeps what a command
    /// changed meanwhile in the fields the user left alone. A field both changed takes the draft's value.
    pub(super) fn merged_prefs(&self, committed: &Prefs) -> Prefs {
        let values = (serde_json::to_value(&self.base_prefs), serde_json::to_value(&self.prefs), serde_json::to_value(committed));
        let (Ok(base), Ok(draft), Ok(mut merged)) = values else { return self.prefs.clone() };
        merge_changed(&base, draft, &mut merged);
        serde_json::from_value(merged).unwrap_or_else(|_| self.prefs.clone())
    }

    /// `committed` with the shortcut entries the user added, changed or reset in the draft, so Apply keeps a shortcut
    /// a command changed meanwhile that the user left alone.
    pub(super) fn merged_overrides(&self, committed: &craft_keymap::Overrides) -> craft_keymap::Overrides {
        merge_shortcuts(&self.base_overrides, &self.overrides, committed)
    }
}

pub(crate) fn merge_shortcuts(base: &craft_keymap::Overrides, draft: &craft_keymap::Overrides, committed: &craft_keymap::Overrides) -> craft_keymap::Overrides {
    let mut merged = committed.clone();
    let keys = base.iter().chain(draft.iter()).map(|(key, _)| key);
    for key in keys.collect::<std::collections::BTreeSet<_>>() {
        match (base.get(key), draft.get(key)) {
            (base, draft) if base == draft => {}
            (_, Some(texts)) => {
                merged.insert(key, texts.to_vec());
            }
            (_, None) => {
                merged.remove(key);
            }
        }
    }
    merged
}

/// Writes into `merged` each part of `draft` that differs from `base`, going into objects present in all three so a
/// nested field the user left alone keeps its value in `merged`.
fn merge_changed(base: &serde_json::Value, draft: serde_json::Value, merged: &mut serde_json::Value) {
    use serde_json::Value;
    if *base == draft {
        return;
    }
    match (base, draft, merged) {
        (Value::Object(base), Value::Object(draft), Value::Object(merged)) => {
            for key in base.keys().filter(|key| !draft.contains_key(*key)) {
                merged.remove(key);
            }
            for (key, value) in draft {
                match (base.get(&key), merged.get_mut(&key)) {
                    (Some(base), Some(merged)) => merge_changed(base, value, merged),
                    _ => {
                        merged.insert(key, value);
                    }
                }
            }
        }
        (_, draft, merged) => *merged = draft,
    }
}

/// What the open Preferences window keeps between frames (the open page is `UiState::preferences_page`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct State {
    /// The Shortcuts page's search over command names.
    pub(super) shortcut_search: String,
    /// The Shortcuts page's search over keys.
    pub(super) shortcut_key_search: String,
    /// The Shortcuts page lists only entries with a shortcut.
    pub(super) only_assigned: bool,
    /// The active list on the Shortcuts page.
    pub(super) shortcut_tab: super::shortcut_tab::ShortcutTab,
    pub(super) shortcut_graph: crate::graph::editor_target::EditorTarget,
    /// The command whose shortcut field waits for keys.
    pub(super) capturing: Option<super::gesture_rows::Capture>,
    pub(super) recorded: Option<super::shortcut_edit::ShortcutEdit>,
    /// The staged copy, while the window is open.
    pub(super) draft: Option<Draft>,
    /// The framework preferences window's own state.
    pub(super) window: craft_ui::patterns::preferences::PreferencesState,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A nested field a command changed while the window was open survives Apply of a sibling field the user changed.
    #[test]
    fn apply_merges_nested_fields() {
        let open = Prefs::default();
        let mut draft = Draft::of(&open, &craft_keymap::Overrides::new());
        draft.prefs.camera.pan_speed = open.camera.pan_speed + 1.0;
        let mut committed = open.clone();
        committed.camera.pan_limit = open.camera.pan_limit + 2.0;

        let merged = draft.merged_prefs(&committed);

        assert_eq!(merged.camera.pan_speed, open.camera.pan_speed + 1.0, "the user's edit applied");
        assert_eq!(merged.camera.pan_limit, open.camera.pan_limit + 2.0, "the command's edit stayed");
    }

    /// Apply writes the shortcuts the user changed or reset and keeps one a command changed meanwhile.
    #[test]
    fn apply_merges_shortcut_entries() {
        let mut open = craft_keymap::Overrides::new();
        open.insert("node.add.blur", vec!["F2".into()]);
        let mut draft = Draft::of(&Prefs::default(), &open);
        draft.overrides.insert("node.add.blend", vec!["F3".into()]);
        draft.overrides.remove("node.add.blur");
        let mut committed = open.clone();
        committed.insert("node.add.levels", vec!["F4".into()]);

        let merged = draft.merged_overrides(&committed);

        assert_eq!(merged.get("node.add.blend"), Some(&["F3".to_owned()][..]), "the user's new shortcut applied");
        assert_eq!(merged.get("node.add.blur"), None, "the user's reset applied");
        assert_eq!(merged.get("node.add.levels"), Some(&["F4".to_owned()][..]), "the command's shortcut stayed");
    }
}

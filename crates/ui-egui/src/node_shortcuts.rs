//! Each editor binds library entries independently. Keep saved compositing shortcuts under their original ids.

use std::collections::BTreeMap;

use crate::graph::editor_target::EditorTarget;
use craft_keymap::{Chord, Overrides, Platform};

pub(crate) const NODE_ADD: &str = "node.add.";

pub(crate) fn creation(id: &str) -> Option<(EditorTarget, &str)> {
    EditorTarget::ALL.into_iter().find_map(|editor| id.strip_prefix(editor.node_prefix()).map(|entry| (editor, entry)))
}

/// The saved node-shortcut map (entry id to shortcut text, `Ctrl` meaning Command on macOS) as overrides for
/// `node.add.<id>`. A chord the app catalog already holds on `platform`, at app scope or on the graph canvas, is
/// dropped, as the Preferences refused it when it was set; so is a text that does not parse.
pub(crate) fn migrate(old: &BTreeMap<String, String>, platform: Platform) -> Overrides {
    // Only reject keys that were already taken when those maps were written. Later defaults
    // (export, find, alignment and zoom reset) must not silently discard an existing node key
    let app = crate::menus::shortcut_table().into_iter().filter(|(id, _)| *id != "ui.export").map(|(_, text)| text);
    let graph = crate::commands::GRAPH_DEFAULTS
        .iter()
        .filter(|key| matches!(key.id, "graph.wire.swap" | "ui.graph.frame" | "ui.graph.nodeSearch"))
        .map(|key| key.chord);
    let held: Vec<Chord> = app.chain(graph).filter_map(crate::menus::parse_shortcut).map(|chord| chord.effective(platform)).collect();

    let mut overrides = Overrides::new();
    for (entry, text) in old {
        let Some(chord) = crate::menus::parse_shortcut(text) else { continue };
        if held.contains(&chord.effective(platform)) {
            continue;
        }
        overrides.insert(format!("{NODE_ADD}{entry}"), vec![chord.to_string()]);
    }
    overrides
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_keymap::{Key, Mods};

    #[test]
    fn a_shortcut_reads_back_as_the_keys_that_made_it() {
        let saved: BTreeMap<String, String> = [
            ("node:blur".to_owned(), "Ctrl+B".to_owned()),
            ("node:levels".to_owned(), "Control+Shift+L".to_owned()),
            ("node:blend".to_owned(), "Ctrl+S".to_owned()),
            ("node:uniform".to_owned(), "H".to_owned()),
        ]
        .into();

        for platform in [Platform::Mac, Platform::Windows, Platform::Linux] {
            let overrides = migrate(&saved, platform);
            let bound = |entry: &str| {
                let texts = overrides.get(&format!("{NODE_ADD}{entry}"))?;
                Chord::parse(texts.first()?).ok().map(|chord| chord.effective(platform))
            };

            assert_eq!(bound("node:blur"), Some(Chord::new(Mods::CMD, Key::B).effective(platform)), "Ctrl in the saved text is Command on {platform:?}");
            let control_shift = Chord::new(Mods { ctrl: true, shift: true, ..Mods::NONE }, Key::L);
            assert_eq!(bound("node:levels"), Some(control_shift.effective(platform)), "Control stays the Control key on {platform:?}");
            assert_eq!(bound("node:uniform"), Some(Chord::plain(Key::H)));
            assert_eq!(bound("node:blend"), None, "Save already holds Ctrl+S on {platform:?}");
        }
    }
}

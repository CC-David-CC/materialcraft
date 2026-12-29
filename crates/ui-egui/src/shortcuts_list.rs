//! Help ▸ Shortcuts. Keep edits in the dialog until OK, just as Preferences stages them.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use craft_keymap::{CommandDef, Keymap};
use craft_menu::shortcuts::{DialogState, FixedRow, Options, Outcome, ShortcutsDialog};
use craft_ui::runtime::env::Env;
use egui::Ui;

use crate::MaterialCraftApp;
use crate::i18n::tr;

pub(crate) struct Editor {
    state: DialogState,
    base: craft_keymap::Overrides,
    map: Keymap,
    options: Options,
}

/// The shortcut editors inspect every command, including the engine catalog, on each draw.
pub(crate) fn action_menu(id: &str) -> Option<&'static str> {
    static MENUS: OnceLock<BTreeMap<&str, &str>> = OnceLock::new();
    MENUS.get_or_init(|| crate::menus::CATALOG.iter().filter(|row| row.label != "-").map(|row| (row.id, row.menu)).collect()).get(id).copied()
}

/// Offer keyboard actions and callable menu items. A bare engine id may need parameters.
/// The framework owns Quit, including in a text field.
pub(crate) fn application_action(def: &CommandDef) -> bool {
    let id = def.command.id.as_str();
    if id == "ui.graph.nodeSearch" && def.command.params.get("via").is_some() {
        // Graph preferences own the optional Tab behavior.
        return false;
    }
    !def.defaults.is_empty()
        || id.starts_with("view2d.channel.")
        || id.starts_with("view3d.tool.")
        || matches!(id, "window.quit" | "edit.pasteWithoutLinks" | "edit.selectNone" | "graph.selectUpstream" | "graph.selectDownstream")
        || id == "graph.align" && def.command.params.get("mode").is_some()
        || (crate::node_shortcuts::creation(id).is_none() && !matches!(id, "ui.quit" | "ui.view.graph") && action_menu(id).is_some())
}

/// Shared reference rows, translated by the view that presents them.
pub(crate) fn fixed() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    [("Navigation", "Zoom the graph and the views", "Wheel")].into_iter()
}

impl Editor {
    fn new(map: Keymap, prefs: &crate::state::Prefs) -> Self {
        let mut options = Options::default();
        options.title = Some(tr("Shortcuts").to_owned());
        options.allow_keep = false;
        options.summary = false;
        options.backspace_clears = true;
        options.visible = Some(|def| application_action(def) || crate::node_shortcuts::creation(&def.command.id).is_some());
        options.fixed = fixed().map(|(group, label, keys)| FixedRow::new(tr(group), tr(label), tr(keys))).collect();
        for (group, actions) in crate::gesture::Gesture::GROUPS {
            for &action in actions {
                let bindings = action.bindings(prefs);
                let keys = if bindings.is_empty() {
                    tr("Unassigned").into()
                } else {
                    bindings.iter().map(|binding| binding.display(map.platform())).collect::<Vec<_>>().join(", ")
                };
                options.fixed.push(FixedRow::new(tr(group), tr(action.label()), keys));
            }
        }
        Self { state: DialogState::new(), base: map.overrides().clone(), map, options }
    }
}

pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    if app.shortcuts.is_none() {
        let Some(map) = craft_ui::runtime::commands::keymap(ui.ctx()) else {
            app.ui.windows.shortcuts = false;
            return;
        };
        let mut editor = Editor::new((*map).clone(), &app.ui.prefs);
        let env = Env::of(ui);
        if crate::appearance::is_graphite(&env) {
            // Leave room for the binding column. Craft fits the list to the window and remembers user resizes.
            editor.options.size = Some(egui::vec2(env.tokens.size.dialog.wide, ui.ctx().content_rect().height()));
        }
        app.shortcuts = Some(editor);
    }
    let Some(editor) = app.shortcuts.as_mut() else { return };
    let out = ShortcutsDialog::new(&mut editor.map).options(&editor.options).show(ui, &mut editor.state);
    if matches!(out.outcome, Some(Outcome::Ok)) {
        app.ui.shortcut_overrides = crate::preferences::merge_shortcuts(&editor.base, editor.map.overrides(), &app.ui.shortcut_overrides);
        app.apply_prefs();
    }
    if app.shortcuts.as_ref().is_some_and(|editor| !editor.state.is_open()) {
        app.shortcuts = None;
        app.ui.windows.shortcuts = false;
    }
}

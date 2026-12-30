//! The macOS menu bar, built from the same commands and preferences as the in-window menus.

use craft_keymap::CommandRef;
use craft_menu::{Gate, Item, ItemRole, ItemState, LanguageChoice, LanguageMenu, LanguageRow, Layout, LayoutOptions, MenuRole, Node};
use craft_ui::runtime::{
    commands::keymap_generation,
    windows::{KeyEquivalent, WindowHost},
};
use serde_json::json;

use crate::i18n::{self, tr};
use crate::shell::modality::Modality;
use crate::{MaterialCraftApp, appearance, commands, preferences};

fn language() -> Node {
    let rows = i18n::offered().iter().map(|lang| LanguageRow::new(lang.code, lang.name)).collect();
    LanguageMenu::new(rows, LanguageChoice::Code(i18n::current().code.into())).automatic(false).submenu(&Default::default())
}

fn brightness(app: &MaterialCraftApp) -> Node {
    let selected = preferences::brightness(&app.ui.prefs.appearance);
    let rows = appearance::brightness_labels()
        .into_iter()
        .enumerate()
        .map(|(index, label)| Item::new(CommandRef::with_params("ui.brightness", json!({"index": index})), label).radio(index == selected).into())
        .collect();
    Node::submenu(tr("Appearance"), rows).role(ItemRole::Appearance)
}

pub(crate) fn layout(app: &MaterialCraftApp, ctx: &egui::Context) -> Layout {
    let mut bar = app.menu.clone();
    // AppKit keeps the individual saves next to Save all. Include them before applying
    // the live keymap and command state, just like any other menu action.
    if let Some(file) = bar.menus.iter_mut().find(|menu| menu.title == tr("File"))
        && let Some(at) = file.children.iter().position(|node| matches!(node, Node::Item(item) if item.command.id == "file.saveAll"))
    {
        let saves = crate::menus::SAVES.iter().map(|row| Node::Item(Item::new(row.id, tr(row.label)).english(row.label)));
        file.children.splice(at..at, saves);
    }
    let map = craft_ui::runtime::commands::keymap(ctx);
    if let Some(keys) = &map {
        craft_menu::apply_keymap(&mut bar, keys);
    }
    let typing = WindowHost::of(ctx).typing();
    craft_menu::apply_state(&mut bar, |command| {
        // A text field can use the system clipboard even when the graph clipboard is empty
        if typing && matches!(command.id.as_str(), "edit.cut" | "edit.copy" | "edit.paste") {
            return ItemState::default().enabled(true);
        }

        app.command_states.get(command).map_or_else(ItemState::default, |state| ItemState::default().enabled(state.is_enabled()).checked(state.is_checked()))
    });
    for (name, role) in [("File", MenuRole::File), ("Edit", MenuRole::Edit), ("Windows", MenuRole::Window), ("Help", MenuRole::Help)] {
        bar.tag_menu(tr(name), role);
    }
    bar.tag_item(&CommandRef::new("ui.about"), ItemRole::About);
    bar.tag_item(&CommandRef::new("ui.preferences"), ItemRole::Settings);
    bar.tag_item(&CommandRef::new("window.quit"), ItemRole::Quit);

    let mut links = Vec::new();
    for menu in &mut bar.menus {
        match menu.role {
            MenuRole::Window => menu.title = tr("Window").into(),
            MenuRole::Edit => menu.children.extend([language(), brightness(app)]),
            MenuRole::Help => {
                // Keep each command's effective shortcut and enabled state when moving it next to About.
                for (id, label) in [("ui.help.checkForUpdates", "Check for Updates…"), ("ui.help.discord", "Join the ArtCraft Discord…")] {
                    if let Some(at) = menu.children.iter().position(|n| matches!(n, Node::Item(item) if item.command.id == id))
                        && let Node::Item(mut item) = menu.children.remove(at)
                    {
                        item.label = tr(label).into();
                        links.push(Node::Item(item.english(label)));
                    }
                }
            }
            _ => {}
        }
    }
    let name = crate::os_window::name_for(crate::os_window::identity());
    let label = |s| tr(s).to_owned();
    let keys = |chord: &craft_keymap::Chord| map.as_ref().and_then(|map| map.holder(chord));
    let mut layout = craft_menu::mac_layout(&bar, &LayoutOptions::new(name).label(&label).keys(&keys));
    if let Some(menu) = layout.bar.menus.first_mut() {
        // Keep an explicit replacement or removal of a system shortcut, including a mouse binding.
        if let Some(map) = &map {
            for node in &mut menu.children {
                if let Node::Item(item) = node
                    && matches!(item.role, Some(ItemRole::Quit | ItemRole::Settings))
                    && (map.overrides().get(&item.command.id).is_some() || app.ui.prefs.pointer_shortcuts.contains_key(&item.command.id))
                {
                    item.shortcut = map.shown_chord(&item.command);
                    item.layout_shortcut = false;
                }
            }
        }
        if let Some(at) = menu.children.iter().position(|n| matches!(n, Node::Item(item) if item.role == Some(ItemRole::About))) {
            menu.children.splice(at + 1..at + 1, links);
        }
    }
    layout
}

fn gate(app: &MaterialCraftApp, ctx: &egui::Context, modality: Modality) -> Gate {
    Gate::default().modal(modality.is_blocked()).recording_shortcut(app.ui.windows.preferences).text_editing(WindowHost::of(ctx).typing())
}

pub(crate) fn clicks(app: &mut MaterialCraftApp, ctx: &egui::Context) {
    let Some(native) = &mut app.native_menu else { return };
    for command in native.take_clicks(ctx) {
        if !Modality::capture(app, ctx).allows(&command.id) {
            continue;
        }

        // Without a standard shortcut the menu driver delivers a click instead of a text editing key
        let host = WindowHost::of(ctx);
        match command.id.as_str() {
            "edit.cut" if host.typing() => host.key_equivalent(host.key_window(), KeyEquivalent::Cut),
            "edit.copy" if host.typing() => host.key_equivalent(host.key_window(), KeyEquivalent::Copy),
            "edit.paste" if host.typing() => ctx.send_viewport_cmd_to(host.key_window(), egui::ViewportCommand::RequestPaste),
            craft_menu::LANGUAGE_COMMAND => {
                if let Some(LanguageChoice::Code(code)) = LanguageChoice::from_command(&command) {
                    i18n::set_language(&code);
                    app.ui.prefs.language = code;
                }
            }
            "ui.brightness" => {
                if let Some(index) = command.params.get("index").and_then(serde_json::Value::as_u64).and_then(|n| usize::try_from(n).ok()) {
                    preferences::set_brightness(&mut app.ui.prefs.appearance, index);
                }
            }
            "window.quit" => crate::menus::invoke(app, ctx, "ui.quit"),
            _ => commands::run(app, ctx, &command),
        }
    }
}

pub(crate) fn sync(app: &mut MaterialCraftApp, ctx: &egui::Context) {
    let Some(mut native) = app.native_menu.take() else { return };
    let gate = gate(app, ctx, Modality::capture(app, ctx));
    native.set_gate(gate);
    let appearance = &app.ui.prefs.appearance;
    let themes = appearance.theme.as_ref().map(|pair| (pair.dark.as_str(), pair.light.as_str()));
    let inputs = (
        app.menu.revision(),
        app.command_states.revision(),
        gate.text_editing,
        keymap_generation(ctx),
        i18n::current().code,
        themes,
        appearance.mode.map(|mode| mode as u8),
    );
    native.sync_with(&inputs, || layout(app, ctx));
    app.native_menu = Some(native);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_file_menu_survives_recent_package_changes() {
        let ctx = egui::Context::default();
        let mut app = MaterialCraftApp::for_platform(materialcraft_engine::new_session(), crate::UiState::default(), craft_keymap::Platform::Mac);
        for recent in [None, Some("recent.mcraft")] {
            app.ui.recent = recent.into_iter().map(String::from).collect();
            commands::menu_bar(&mut app, Modality::Free);
            let bar = layout(&app, &ctx).bar;
            // AppKit consumes the first menu as the app menu. File must be a separate sibling.
            let [application, file, ..] = &bar.menus[..] else { panic!("missing menu") };
            assert_eq!(application.role, MenuRole::App);
            assert_eq!(file.role, MenuRole::File);
            let file = craft_menu::MenuBar::new(vec![file.clone()]);
            for id in ["ui.newGraph", "file.open", "file.save"] {
                assert!(file.find(&CommandRef::new(id)).is_some(), "{id}");
            }
            assert_eq!(file.items().iter().any(|item| item.command.id == "ui.openRecent"), recent.is_some());
            for id in ["ui.about", "ui.help.checkForUpdates", "ui.help.discord", "ui.preferences", "window.quit"] {
                assert!(application.children.iter().any(|n| matches!(n, Node::Item(item) if item.command.id == id)), "{id}");
                assert_eq!(bar.items().iter().filter(|item| item.command.id == id).count(), 1, "{id}");
            }
        }
    }
}

#[cfg(test)]
#[path = "native_menu/menu_backend.rs"]
mod menu_backend;

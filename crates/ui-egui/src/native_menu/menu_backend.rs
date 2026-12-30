//! Exercise native clicks through the same dispatch and runtime as AppKit

use std::cell::Cell;
use std::rc::Rc;

use craft_keymap::{CommandRef, Mods, Platform};
use craft_menu::{Backend, Dispatch, Event, MenuBar, NativeMenu};
use egui::{Key, Modifiers, OutputCommand, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::{MaterialCraftApp, UiState};

#[derive(Default)]
struct MenuBackend {
    bar: MenuBar,
    dispatch: Dispatch,
    click: Rc<Cell<Option<&'static str>>>,
}

impl Backend for MenuBackend {
    fn attach(&mut self, dispatch: Dispatch) {
        self.dispatch = dispatch;
    }

    fn sync(&mut self, bar: &MenuBar) {
        self.bar = bar.clone();
    }

    fn drain(&mut self) -> Vec<Event> {
        let Some(id) = self.click.take() else { return Vec::new() };
        let item = self.bar.find(&CommandRef::new(id)).expect("native menu item");
        assert!(item.enabled, "{id} is disabled");

        vec![self.dispatch.chosen(&item.command, item.shortcut.as_ref(), item.layout_shortcut, false, Mods::NONE, None)]
    }
}

fn harness(backend: MenuBackend) -> Harness<'static, MaterialCraftApp> {
    let mut harness = Harness::builder().with_size(vec2(1600.0, 960.0)).build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
        craft_ui::testing::windows::set_os(&cc.egui_ctx, Platform::Mac);
        let mut app = MaterialCraftApp::for_platform(materialcraft_engine::new_session(), UiState::default(), Platform::Mac);
        app.session.graph_mut().unwrap().size = [5; 2];
        let node = app.run("graph.node.add", json!({"def": "output", "label":"Map"})).unwrap()["id"].clone();
        app.run("graph.select", json!({"ids": [node]})).unwrap();
        app.native_menu = Some(NativeMenu::new(Box::new(backend)));
        app
    });
    harness.run_steps(6);
    harness
}

fn clipboard(harness: &mut Harness<'static, MaterialCraftApp>) -> Option<String> {
    // A key equivalent and a command can reach the clipboard on different frames
    for _ in 0..3 {
        harness.step();
        for command in &harness.output().platform_output.commands {
            if let OutputCommand::CopyText(text) = command {
                return Some(text.clone());
            }
        }
    }
    None
}

#[test]
fn native_copy_and_cut_offer_the_graph_selection_to_the_desktop_clipboard() {
    let backend = MenuBackend::default();
    let click = backend.click.clone();
    let mut harness = harness(backend);

    click.set(Some("edit.copy"));
    let text = clipboard(&mut harness).expect("Copy offers the node");
    let payload = serde_json::from_str::<serde_json::Value>(&text).unwrap();

    assert_eq!(payload["nodes"].as_array().unwrap().len(), 1);
    assert!(harness.state().session.clipboard.is_some());

    click.set(Some("edit.cut"));
    assert!(clipboard(&mut harness).is_some());
    assert!(harness.state().session.graph().unwrap().nodes.is_empty());
}

#[test]
fn native_copy_and_cut_act_on_the_label_while_typing() {
    let backend = MenuBackend::default();
    let click = backend.click.clone();
    let mut harness = harness(backend);
    let label = harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "Label").value().unwrap();

    assert!(!label.is_empty());
    harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "Label").click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::MAC_CMD | Modifiers::COMMAND, Key::A);
    harness.run_steps(2);

    for id in ["edit.copy", "edit.cut"] {
        click.set(Some(id));
        let copied = clipboard(&mut harness);

        assert_eq!(harness.state().session.graph().unwrap().nodes.len(), 1, "{id} removed the node");
        assert!(harness.state().session.clipboard.is_none(), "{id} copied the node");
        assert_eq!(copied.as_deref(), Some(label.as_str()), "{id}");
    }
    assert!(harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "Label").value().unwrap_or_default().is_empty());
}

#[test]
fn mac_shortcuts_render_in_preferences() {
    let mut harness = harness(MenuBackend::default());
    harness.state_mut().ui.preferences_page = "shortcuts".into();
    harness.state_mut().ui.windows.preferences = true;
    harness.run_steps(4);

    assert!(harness.query_by_label("⌘N").is_some() || harness.query_by_label("Cmd+N").is_some());
}

#[test]
fn native_paste_into_a_label_uses_the_system_clipboard_without_a_graph_binding() {
    let backend = MenuBackend::default();
    let click = backend.click.clone();
    let mut harness = harness(backend);
    harness.state_mut().ui.shortcut_overrides.insert("edit.paste", Vec::new());
    harness.state_mut().apply_prefs();
    harness.run_steps(3);
    harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "Label").click();
    harness.run_steps(3);
    harness.key_press_modifiers(Modifiers::MAC_CMD | Modifiers::COMMAND, Key::A);
    harness.run_steps(2);

    assert!(harness.state().session.clipboard.is_none());

    click.set(Some("edit.paste"));
    let requested = (0..3).any(|_| {
        harness.step();
        harness.output().viewport_output.get(&egui::ViewportId::ROOT).is_some_and(|root| root.commands.contains(&egui::ViewportCommand::RequestPaste))
    });

    assert!(requested);
    harness.event(egui::Event::Paste("Pasted label".into()));
    harness.run_steps(3);

    assert_eq!(harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "Label").value().as_deref(), Some("Pasted label"));
    assert_eq!(harness.state().session.graph().unwrap().nodes.len(), 1);
}

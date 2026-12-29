use super::shortcut_edit::ShortcutEdit as Edit;
use super::shortcut_response::ShortcutResponse as Response;
use crate::gesture::{Button, Pointer, fits};
use crate::i18n::{tr, trf};
use craft_behavior::IconId;
use craft_keymap::{Chord, Key};
use craft_menu::shortcuts::ChordRecorder;
use craft_ui::contract::{Props as _, Show as _, Sizing};
use craft_ui::display::{Elide, Shade, Text};
use craft_ui::layout::empty_cell;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::pointer::RecordedClick;
use egui::Ui;

/// One control strip for each alternative. The plus and reset affect the whole row.
pub(super) struct ShortcutSlots<'a> {
    pub label: &'a str,
    pub keys: &'a [String],
    pub customized: bool,
    pub waiting: Option<usize>,
    pub recorded: Option<Edit>,
    pub mouse: bool,
}

// A plain command click cancels recording and still reaches the control beneath it
fn pointer_edit(click: &RecordedClick) -> Option<Edit> {
    if click.passed_on {
        return Some(Edit::Key(Chord::plain(Key::Escape)));
    }

    let button = match click.button {
        craft_keymap::Button::Primary => Button::Left,
        craft_keymap::Button::Secondary => Button::Right,
        craft_keymap::Button::Middle => Button::Middle,
        _ => return None,
    };
    if click.held.len() > 1 || !fits(click.mods, 1 + click.held.len()) {
        return Some(Edit::TooMany);
    }

    Some(Edit::Pointer(Pointer { button, mods: click.mods, key: click.held.first().copied() }))
}

impl ShortcutSlots<'_> {
    pub fn count(&self) -> usize {
        self.keys.len().max(1).max(self.waiting.map_or(0, |slot| slot + 1))
    }

    pub fn draw(&self, ui: &mut Ui, slot: usize, response: &mut Response) {
        let label = self.label;
        let edit = if slot == 0 {
            trf("Shortcut for {label}", &[("label", &label)])
        } else {
            trf("Shortcut {number} for {label}", &[("number", &(slot + 1).to_string()), ("label", &label)])
        };
        if self.waiting == Some(slot) {
            let prompt = if self.recorded == Some(Edit::TooMany) {
                "Up to 3 inputs"
            } else if self.mouse {
                "Press a button…"
            } else {
                "Press keys…"
            };
            let out = ChordRecorder::new(edit.clone(), true, tr(prompt)).clicks(self.mouse).sizing(Sizing::FillWidth).show(ui);
            if let Some(Edit::Pointer(input)) = self.recorded {
                response.edit = Some((slot, Edit::Pointer(input)));
            } else if let Some(click) = out.clicks.iter().find_map(pointer_edit) {
                response.edit = Some((slot, click));
            } else if let Some(&key) = out.chords.first()
                && (!self.mouse || key.mods.is_none() && matches!(key.key, Key::Backspace | Key::Delete | Key::Escape))
            {
                response.edit = Some((slot, if fits(key.mods, 1) { Edit::Key(key) } else { Edit::TooMany }));
            }
        } else if let Some(key) = self.keys.get(slot) {
            let _ = Text::new(key.clone()).elide(Elide::End).tooltip(key.clone()).show(ui);
        } else {
            let _ = Text::new("—").shade(Shade::Muted).tooltip(tr("Unassigned")).show(ui);
        }
        let button =
            |ui: &mut Ui, icon: IconSpec<'static>, title: String| crate::toolbar::option_button(icon).label(title.clone()).tooltip(title).show(ui).clicked();
        if button(ui, IconSpec::svg(IconId::new("pencil")), edit) {
            response.start = Some(slot);
        }
        if slot > 0 && slot < self.keys.len() {
            let remove = trf("Remove shortcut {number} for {label}", &[("number", &(slot + 1).to_string()), ("label", &label)]);
            if button(ui, IconSpec::svg(IconId::new("mc-close")), remove) {
                response.edit = Some((slot, Edit::Clear));
            }
        } else if slot == 0 && !self.keys.is_empty() && self.keys.len() < craft_keymap::MAX_BINDINGS {
            let plus = crate::app_icons::add_icon(ui, "mc-plus");
            if button(ui, plus, trf("Add shortcut for {label}", &[("label", &label)])) {
                response.start = Some(self.keys.len());
            }
        } else {
            empty_cell(ui);
        }
        if slot == 0 && self.customized && button(ui, IconSpec::svg(IconId::new("mc-undo")), trf("Reset shortcut for {label}", &[("label", &label)])) {
            response.edit = Some((slot, Edit::Reset));
        }
    }
}

#[test]
fn editing_and_resetting_are_aligned_with_or_without_an_add_button() {
    use super::shortcut_tab::ShortcutTab;
    use super::shortcuts_page::grid;
    use craft_ui::contract::ShowContainer as _;
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable as _};

    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            crate::MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            craft_ui::shell::embed::before_input(ctx, |_| craft_ui::runtime::frame::FrameInput::new(crate::appearance::root_env(&Default::default())));
        })
        .build_ui(|ui| {
            for (label, keys) in [("Save", vec!["Ctrl+S".into()]), ("Open", Vec::new())] {
                grid(ShortcutTab::Application).id_salt(label).show(ui, |ui, _| {
                    Text::new(label).show(ui);
                    Text::new("File").show(ui);
                    ShortcutSlots { label, keys: &keys, customized: true, waiting: None, recorded: None, mouse: false }.draw(ui, 0, &mut Response::default());
                });
            }
        });

    for width in [900.0, 390.0] {
        h.set_size(egui::vec2(width, 180.0));
        h.run_steps(4);
        let button = |label| h.get_by_role_and_label(Role::Button, label).rect();
        let edit = button("Shortcut for Save");
        let add = button("Add shortcut for Save");
        let reset = button("Reset shortcut for Save");

        assert!(edit.right() < add.left() && add.right() < reset.left() && reset.right() <= width);
        assert_eq!(button("Shortcut for Open").x_range(), edit.x_range());
        assert_eq!(button("Reset shortcut for Open").x_range(), reset.x_range());
    }
}

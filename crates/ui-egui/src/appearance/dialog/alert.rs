//! Brief messages use the same title, body and action row as longer dialogs.
use craft_ui::contract::{Bind, Props as _, RowAlign, Show as _, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::display::Text;
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::Env;
use craft_ui::runtime::focus::Initial;
use craft_ui::sections::{DialogRole, FooterButton};
use egui::Ui;

/// Buttons are in display order. Only an explicit choice can confirm a
/// destructive action. The close glyph and Escape always cancel.
pub(crate) fn alert(ui: &mut Ui, title: &'static str, message: String, buttons: Vec<FooterButton>) -> Option<DialogRole> {
    let env = Env::of(ui);
    let captions: Vec<_> = buttons.iter().map(|button| button.label().as_str()).collect();
    let letters = craft_keymap::mnemonic::assign(&captions, &env.folder());
    let actions: Vec<_> =
        buttons.into_iter().zip(letters).map(|(button, letter)| if let Some((ch, _)) = letter { button.letter(ch) } else { button }).collect();
    let mut open = true;
    let mut choice = None;
    let shown = Dialog::prompt(title)
        .id_salt(title)
        .description(message.clone())
        .initial_focus(Initial::Default)
        .opened(Bind::bound(&mut open))
        .footer(|ui, cx| {
            super::actions::inset(ui, cx.dialog().rect, |ui| {
                Row::new().fill_width().align(RowAlign::End).show(ui, |ui, _| {
                    choice = super::actions::button_group(ui, &actions, true).map(FooterButton::role);
                });
            });
            if choice.is_some() {
                cx.request_close();
            }
        })
        .show(ui, |ui, _| {
            super::body().show(ui, |ui, _| {
                Text::new(message.clone()).show(ui);
            });
        });
    ui.ctx().accesskit_node_builder(shown.output.response.id, |node| node.set_role(egui::accesskit::Role::AlertDialog));
    choice.or_else(|| (!open || shown.output.closed.is_some()).then_some(DialogRole::Cancel))
}

//! Keep the dialog's native, wrapping action bar inside the same margins as its fields.

use craft_behavior::Proposal;
use craft_host::target::Os;
use craft_ui::buttons::{Button, DialogButtonSize};
use craft_ui::contract::{Container, Gap, LeastWidth, Props as _, RowAlign, Show as _, ShowContainer as _, Sizing, drafts_parse};
use craft_ui::dialog::Dialog;
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::{Env, InDialogButtonRow, with_values};
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::runtime::{focus, measure};
use craft_ui::sections::{DialogRole, FooterBar, FooterButton};
use egui::{Rect, Ui};

/// The shell already supplies the section gap above the actions.
pub(crate) fn inset(ui: &mut Ui, room: Rect, mut content: impl FnMut(&mut Ui)) {
    let env = Env::of(ui);
    if !super::is_graphite(&env) {
        return content(ui);
    }
    let stack = super::inset_sides().gap(Gap::None);
    if ui.is_sizing_pass() || craft_ui::runtime::measure::active(ui.ctx()) {
        stack.show(ui, |ui, _| {
            content(ui);
            ui.expand_to_include_y(ui.min_rect().bottom() + env.tokens.space.pad.regular);
        });
    } else {
        // A content-sized window end-aligns its footer at the measured width.
        // Let the leading actions use the full width once the window is placed.
        stack.show_at_taking_room(ui, room, |ui, _| content(ui));
    }
}

/// Run only the configured footer hook in the existing dialog's context. This
/// keeps validation, close reasons, focus and platform order with the kit.
/// Use `on_pick` on the bar for actions that leave the dialog open.
pub(crate) fn with_buttons<'a>(
    ui: &Ui,
    dialog: Dialog<'a>,
    buttons: impl IntoIterator<Item = FooterButton>,
    configure: impl FnOnce(Dialog<'a>) -> Dialog<'a>,
) -> Dialog<'a> {
    if !super::is_graphite(&Env::of(ui)) {
        return configure(dialog.buttons(buttons));
    }
    let mut bar = configure(Dialog::new("").buttons(buttons));
    dialog.close_on_enter(false).footer(move |ui, cx| {
        inset(ui, cx.dialog().rect, |ui| Container::footer(&mut bar, ui, cx.dialog()));
    })
}

/// Preferences and Export group Cancel and Accept after an optional Apply.
/// Windows presents those actions in reverse order.
pub(crate) fn grouped<'a, const N: usize>(
    ui: &Ui,
    dialog: Dialog<'a>,
    mut buttons: [FooterButton; N],
    enter: bool,
    mut leading: impl FnMut(&mut Ui) + 'a,
    mut apply: impl FnMut(&FooterButton) -> bool + 'a,
) -> Dialog<'a> {
    let env = Env::of(ui);
    if !super::is_graphite(&env) {
        return dialog.buttons(buttons).close_on_enter(enter).footer(move |ui, _| leading(ui)).close_guard(move |button, _| apply(button));
    }
    if env.os == Os::Windows {
        buttons.reverse();
    }
    dialog.close_on_enter(false).footer(move |ui, cx| {
        let mut picked = None;
        inset(ui, cx.dialog().rect, |ui| {
            let row = Row::new().fill_width().gap(Gap::Section).align(RowAlign::SpaceBetween).wrap(true);
            row.show(ui, |ui, _| {
                with_values(
                    ui,
                    |values| {
                        values.set(InDialogButtonRow(true));
                    },
                    |ui| leading(ui),
                );
                picked = button_group(ui, &buttons, enter);
            });
        });
        if let Some(button) = picked {
            if button.role() == DialogRole::Cancel {
                cx.request_close();
            } else if apply(button) && button.closes() {
                cx.request_close_as(CloseReason::Activated);
            }
        }
    })
}

/// FooterBar fixes the gap between its own buttons. Give each action its own
/// bar so a wrapping Row can space them while the kit handles submit and focus.
/// Pass the buttons in display order. Share the widest translated caption
/// only within this group, without widening the leading command.
pub(super) fn button_group<'a>(ui: &mut Ui, buttons: &'a [FooterButton], enter: bool) -> Option<&'a FooterButton> {
    let parses = focus::open_scope(ui.ctx()).is_none_or(|scope| drafts_parse(ui.ctx(), scope));
    let env = Env::of(ui);
    let width = measure::run(ui.ctx(), || {
        buttons
            .iter()
            .map(|button| Button::new(button.label().clone()).least_width(LeastWidth::DialogButton).measure_in(ui, Proposal::Ideal).x)
            .fold(env.tokens.size.dialog.button, f32::max)
    });
    let mut picked = None;
    let size = DialogButtonSize::new(width, env.get::<DialogButtonSize>().height());
    with_values(
        ui,
        |values| {
            values.set(size);
        },
        |ui| {
            Row::new().gap(Gap::Section).align(RowAlign::EndEachLine).wrap(true).show(ui, |ui, _| {
                for (index, button) in buttons.iter().enumerate() {
                    let accept = button.role() == DialogRole::Accept;
                    let action = button.clone().enabled(button.is_enabled() && (!accept || parses));
                    let bar = FooterBar::buttons([action]).id_salt(("dialog-action", index)).sizing(Sizing::Content).enter_activates(enter && accept);
                    if bar.show_footer(ui).picked.is_some() {
                        picked = Some(button);
                    }
                }
            });
        },
    );
    picked
}

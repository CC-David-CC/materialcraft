//! A pinned action group for forms that validate and submit a draft.

use craft_behavior::Value;
use craft_host::target::Os;
use craft_ui::contract::{Remember as _, RowAlign, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::layout_components::Row;
use craft_ui::patterns::form_dialogs::{FormDialog, FormOutput, ResetFooter};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use egui::Ui;

#[derive(Clone, Default)]
struct Actions<T> {
    opened: Option<T>,
    changed: bool,
    enabled: bool,
    picked: Option<DialogRole>,
}

/// FormDialog owns the draft, validation, undo and held answers. Its fixed footer
/// runs after the body, so route a pick back through FormCx on the next pass.
pub(crate) fn show_form<'a, T: Value + Default>(
    ui: &mut Ui,
    form: FormDialog<'a, T>,
    shape: impl FnOnce(Dialog<'a>) -> Dialog<'a> + 'a,
    label: Option<Label>,
    disabled_reason: Option<Label>,
    mut body: impl FnMut(&mut Ui, &mut T) -> bool,
) -> FormOutput<T> {
    let env = Env::of(ui);
    if !super::is_graphite(&env) {
        return form.shaped(shape).show(ui, |ui, _, draft| body(ui, draft));
    }
    let ok = label.unwrap_or_else(|| env.words::<CommonWords>().ok.clone());
    let reset = ResetFooter::new(ui, None, true);
    let windows = env.os == Os::Windows;
    let form = form.shaped(move |dialog| {
        shape(dialog).buttons([]).close_on_enter(false).footer(move |ui, cx| {
            let room = cx.dialog().rect;
            let state = cx.dialog().memory::<Actions<T>>();
            let mut accept = FooterButton::new(ok.clone(), DialogRole::Accept).enabled(state.enabled).key("ok");
            if let Some(message) = disabled_reason.clone() {
                accept = accept.disabled_reason(message);
            }
            let mut buttons = reset.buttons(accept, state.changed);
            if !windows {
                buttons.reverse();
            }
            let mut picked = None;
            super::actions::inset(ui, room, |ui| {
                Row::new().fill_width().align(RowAlign::End).show(ui, |ui, _| {
                    picked = super::actions::button_group(ui, &buttons, true).map(FooterButton::role);
                });
            });
            if picked == Some(DialogRole::Cancel) {
                cx.request_close();
            } else if picked.is_some() {
                state.picked = picked;
                ui.ctx().request_repaint();
            }
        })
    });

    form.show(ui, |ui, cx, draft| {
        let measuring = ui.is_sizing_pass() || craft_ui::runtime::measure::active(ui.ctx());
        if !measuring {
            if cx.first() {
                *cx.memory::<Actions<T>>() = Actions { opened: Some(draft.clone()), ..Default::default() };
            }
            match cx.memory::<Actions<T>>().picked.take() {
                Some(DialogRole::Accept) => cx.accept(),
                Some(DialogRole::Other) => {
                    if let Some(original) = &cx.memory::<Actions<T>>().opened {
                        draft.clone_from(original);
                    }
                }
                _ => {}
            }
        }
        let valid = body(ui, draft);
        if !measuring {
            let state = cx.memory::<Actions<T>>();
            state.changed = state.opened.as_ref().is_some_and(|original| draft != original);
            state.enabled = valid;
        }
        valid
    })
}

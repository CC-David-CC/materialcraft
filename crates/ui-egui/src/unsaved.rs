//! Ask before unsaved work is thrown away
//!
//! Closing the window asks once for all modified packages. Close All asks about each package separately.
//! A prompt about a single package makes that package active.
//! Opening or creating another package retains the existing documents without asking
//! Engine commands run by the control channel, MCP, the CLI and scripts never open a dialog
//!
//! The order of the questions and what each answer leads to is the framework's [`CloseGuard`]; this module holds
//! the guard with the [`Guarded`] action at `app.unsaved`, carries out its steps on the session and runs the action
//! once the guard finishes

use craft_quit::{CloseAnswer, CloseGuard, CloseScope, GuardStep};
use craft_ui::contract::Bind;
use craft_ui::dialog::UnsavedChangesDialog;
use craft_ui::shell::embed::CloseDecision;
use serde_json::{Value, json};

use crate::MaterialCraftApp;

mod guarded;
pub use guarded::Guarded;

/// The held action and where its prompt stands, kept at `app.unsaved` while the unsaved-changes prompt is open.
pub(crate) struct Pending {
    /// The documents the prompt asks about.
    pub(crate) guard: CloseGuard<u64>,
    /// A window close asks once for all modified packages.
    all_packages: bool,
    /// The action the prompt holds.
    pub(crate) then: Guarded,
    /// Where the guard stands.
    pub(crate) step: GuardStep<u64>,
    /// The action waits for a Save dialog.
    pub(crate) saving: bool,
}

/// The window's close decision: `Hold` (starting a quit guard) while unsaved work or a held save exists, `Close` once
/// the quit is confirmed.
pub fn close_requested(app: &mut MaterialCraftApp) -> CloseDecision {
    #[cfg(not(target_arch = "wasm32"))]
    if app.material_export.busy() {
        if !app.material_export.quit_after_export {
            app.material_export.quit_after_export = true;
            app.toast(crate::i18n::tr("Finishing the export before closing"), false);
        }
        return CloseDecision::Hold;
    }

    if app.quit_confirmed {
        return CloseDecision::Close;
    }

    crate::edit_commit::flush_pending_text(app);
    if app.unsaved.is_none() {
        let documents = modified_documents(app);
        if documents.is_empty() {
            return CloseDecision::Close;
        }

        let all_packages = documents.len() > 1;
        start(app, Guarded::Quit, CloseGuard::new(CloseScope::Quit, documents), all_packages);
    }

    // An existing prompt or save keeps its own action
    CloseDecision::Hold
}

/// What the prompt holds, for readers outside the crate.
pub fn held(app: &MaterialCraftApp) -> Option<&Guarded> {
    app.unsaved.as_ref().map(|pending| &pending.then)
}

/// Does throwing this session away lose work?
pub fn needs_confirmation(session: &materialcraft_engine::Session) -> bool {
    session.open_packages().iter().any(|entry| entry.3)
}

/// Whether a held action waits for a Save dialog or a download to answer.
pub(crate) fn saving(app: &MaterialCraftApp) -> bool {
    app.unsaved.as_ref().is_some_and(|pending| pending.saving)
}

/// The prompt's Save started a save that answers later: the held action waits for [`finish_save_dialog`].
pub(crate) fn wait_for_save(app: &mut MaterialCraftApp) {
    if let Some(pending) = &mut app.unsaved {
        pending.saving = true;
    }
}

/// Run `action`, asking first about each modified package it would close. An action already held keeps the prompt
pub fn guard(app: &mut MaterialCraftApp, action: Guarded) {
    if app.unsaved.is_some() {
        return;
    }

    // Typed attribute text belongs to the document before the guard asks whether it is modified
    crate::edit_commit::flush_pending_text(app);
    let (scope, documents) = match &action {
        Guarded::Package { document, reload } => {
            let scope = if *reload { CloseScope::Revert } else { CloseScope::Close };
            (scope, if modified(app, *document) { vec![*document] } else { Vec::new() })
        }
        Guarded::Quit => (CloseScope::Quit, modified_documents(app)),
        // Close All asks the close question, not the quit one
        Guarded::Menu { .. } | Guarded::OpenPath { .. } | Guarded::LoadBytes { .. } => (CloseScope::Close, modified_documents(app)),
    };
    start(app, action, CloseGuard::new(scope, documents), false);
}

fn start(app: &mut MaterialCraftApp, action: Guarded, guard: CloseGuard<u64>, all_packages: bool) {
    let step = guard.current().copied().map_or(GuardStep::Finished, GuardStep::Ask);
    advance(app, Pending { guard, all_packages, then: action, step, saving: false });
}

fn modified(app: &MaterialCraftApp, document: u64) -> bool {
    app.session.open_packages().iter().any(|entry| entry.0 == document && entry.3)
}

fn modified_documents(app: &MaterialCraftApp) -> Vec<u64> {
    app.session.open_packages().into_iter().filter(|entry| entry.3).map(|entry| entry.0).collect()
}

fn activate(app: &mut MaterialCraftApp, document: u64) -> bool {
    // Reactivating the current package would reset the graph camera and close its sub-editors
    document == app.session.document_id || app.run("package.activate", json!({"document": document})).is_some()
}

/// Carry out the guard's steps until one needs the user (a question, a Save dialog, a download) or the guard ends
fn advance(app: &mut MaterialCraftApp, mut pending: Pending) {
    loop {
        pending.step = match pending.step {
            GuardStep::Ask(document) => {
                // Leave the current package active when the question covers the entire window
                if pending.all_packages || activate(app, document) {
                    app.unsaved = Some(pending);
                } else {
                    app.pending_load = None;
                }
                return;
            }

            GuardStep::Discard(document) => {
                if activate(app, document) {
                    let reload = matches!(pending.then, Guarded::Package { reload: true, .. });

                    // A refused command leaves the document open, so cancel the held action
                    if app.run(if reload { "file.reload" } else { "package.close" }, json!({"discard": true})).is_none() {
                        app.pending_load = None;
                        return;
                    }
                }

                pending.guard.discarded()
            }
            GuardStep::Save(document) => {
                if !activate(app, document) {
                    pending.guard.save_failed()
                } else {
                    match save(app, pending, document) {
                        Some(next) => {
                            pending = next;
                            pending.step
                        }
                        None => return,
                    }
                }
            }
            GuardStep::Cancelled => {
                app.pending_load = None;
                return;
            }

            GuardStep::Finished => {
                perform(app, pending.then);
                return;
            }
        };
    }
}

/// Save the active package for the prompt. Returns the guard with its next step when the save finished at once;
/// `None` when it answers later, with the prompt held at `app.unsaved` until [`finish_save_dialog`]
fn save(app: &mut MaterialCraftApp, mut pending: Pending, document: u64) -> Option<Pending> {
    if app.host.files().browser_saves() {
        app.unsaved = Some(pending);
        crate::web_files::PackageSave::save_then(app);
        return None;
    }

    if crate::windows::writable_package_path(app).is_some() {
        crate::windows::file_action(app, "file.save");

        // A save that leaves the package modified did not save it
        pending.step = if modified(app, document) { pending.guard.save_failed() } else { pending.guard.saved() };
        return Some(pending);
    }

    // One file dialog at a time: a Save that cannot ask stops the action with the package open
    if crate::native_dialogs::pending(app) {
        pending.step = pending.guard.save_failed();
        return Some(pending);
    }

    pending.saving = true;
    app.unsaved = Some(pending);
    let then = crate::native_dialogs::Then::SavePackage { document, copy: false, before_action: true };
    crate::native_dialogs::ask(app, crate::native_dialogs::save_dialog(app), then);
    None
}

/// Run an allowed action
pub(crate) fn perform(app: &mut MaterialCraftApp, action: Guarded) {
    match action {
        Guarded::Package { document, reload } => {
            if activate(app, document) {
                // The completed close guard does not need permission to discard a clean package
                app.run(if reload { "file.reload" } else { "package.close" }, json!({"discard": reload}));
            }
        }
        action @ (Guarded::Menu { .. } | Guarded::Quit) => {
            // A package a script modified while the prompt was open is asked about too
            if needs_confirmation(&app.session) {
                guard(app, action);
            } else if action == Guarded::Quit {
                app.quit_confirmed = true;
            } else {
                app.run("package.closeAll", Value::Null);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        Guarded::OpenPath { path } => crate::windows::open_path_now(app, &path),
        #[cfg(target_arch = "wasm32")]
        Guarded::OpenPath { .. } => {}
        Guarded::LoadBytes { .. } => {
            if let Some((name, bytes)) = app.pending_load.take() {
                crate::web_files::load_now(app, &name, &bytes);
            }
        }
    }
}

/// The Save / Don't Save / Cancel question for the held action
pub fn show(app: &mut MaterialCraftApp, ui: &mut egui::Ui) {
    let Some(pending) = &app.unsaved else { return };

    // While a save runs, the question is not open
    let GuardStep::Ask(document) = pending.step else { return };
    let (scope, remaining, all_packages) = (pending.guard.scope(), pending.guard.remaining(), pending.all_packages);
    if !all_packages && !activate(app, document) {
        app.unsaved = None;
        app.pending_load = None;
        return;
    }

    let message = (all_packages && scope == CloseScope::Quit).then(|| {
        crate::i18n::trf(
            "Save changes to all {count} modified packages before quitting?\n“Don't Save” discards changes in all of them.",
            &[("count", &remaining)],
        )
    });
    if let Some(answer) = question(ui, scope, &app.session.pkg.name, message) {
        answer_prompt(app, answer);
    }
}

fn question(ui: &mut egui::Ui, scope: CloseScope, name: &str, message: Option<String>) -> Option<CloseAnswer> {
    if crate::appearance::is_graphite(&craft_ui::runtime::env::Env::of(ui)) {
        return graphite_question(ui, scope, name, message);
    }

    let mut dialog = UnsavedChangesDialog::new(scope, name).title(crate::i18n::tr("Unsaved Changes"));
    if let Some(message) = message {
        dialog = dialog.message(message);
    }

    // `app.unsaved`'s Ask step is the open state
    let mut open = true;
    let question = craft_ui::runtime::env::with_values(ui, crate::appearance::dialog::prompt_style, |ui| dialog.opened(Bind::bound(&mut open)).show(ui));
    crate::appearance::dialog::prompt_band(ui, question.response.layer_id);

    question.answer.map(|answer| answer.answer)
}

fn graphite_question(ui: &mut egui::Ui, scope: CloseScope, name: &str, message: Option<String>) -> Option<CloseAnswer> {
    use craft_keymap::{Chord, Key, Mods};
    use craft_ui::dialog::DialogWords;
    use craft_ui::runtime::{env::Env, words::CommonWords};
    use craft_ui::sections::{DialogRole, FooterButton};

    let env = Env::of(ui);
    let words = env.words::<DialogWords>();
    let cancel = FooterButton::new(env.words::<CommonWords>().cancel.clone(), DialogRole::Cancel).key("cancel");
    let message = message.unwrap_or_else(|| {
        let template = match scope {
            CloseScope::Close => &words.unsaved_closing,
            CloseScope::Quit => &words.unsaved_quitting,
            CloseScope::Revert => &words.unsaved_reverting,
        };
        template.fill(&[("name", name)])
    });
    let actions = if scope == CloseScope::Revert {
        vec![cancel.focus_without_enter(), FooterButton::new(words.unsaved_revert.clone(), DialogRole::Destructive).key("dontSave")]
    } else {
        vec![
            FooterButton::new(words.unsaved_dont_save.clone(), DialogRole::Alternate).key("dontSave").chord(Chord::new(Mods::CMD, Key::D)),
            cancel,
            FooterButton::new(words.unsaved_save.clone(), DialogRole::Accept).key("save"),
        ]
    };
    crate::appearance::dialog::alert(ui, crate::i18n::tr("Unsaved Changes"), message, actions).map(|role| match role {
        DialogRole::Accept => CloseAnswer::Save,
        DialogRole::Alternate | DialogRole::Destructive => CloseAnswer::DontSave,
        _ => CloseAnswer::Cancel,
    })
}

fn answer_prompt(app: &mut MaterialCraftApp, answer: CloseAnswer) {
    let Some(mut pending) = app.unsaved.take() else { return };
    pending.step = if pending.all_packages { pending.guard.answer_all(answer) } else { pending.guard.answer(answer) };
    advance(app, pending);
}

/// The Save dialog or download of a held action has answered: the guard moves on when `saved`, otherwise the action
/// stops with the package open
pub(crate) fn finish_save_dialog(app: &mut MaterialCraftApp, saved: bool) {
    if !app.unsaved.as_ref().is_some_and(|pending| pending.saving) {
        return;
    }

    let Some(mut pending) = app.unsaved.take() else { return };
    pending.saving = false;

    // A save that leaves the package modified did not save it
    let saved = saved && matches!(pending.step, GuardStep::Save(document) if !modified(app, document));
    pending.step = if saved { pending.guard.saved() } else { pending.guard.save_failed() };
    advance(app, pending);
}

#[cfg(test)]
#[path = "unsaved.test.rs"]
mod tests;

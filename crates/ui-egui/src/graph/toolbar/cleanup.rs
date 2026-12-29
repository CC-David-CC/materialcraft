//! The cleanup report stays on the window's dialog stack so it restores focus
//! and answers automation like the standard hosted alert.

use craft_ui::dialog::{Alert, DialogId, DialogResult, DialogStack, HostedAlert, StackDialog, dialog_id};
use craft_ui::runtime::env::{Env, WindowKey};
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::shell::WindowDialogs;
use egui::{Context, Ui};
use serde_json::{Value, json};

use crate::{appearance, i18n::tr};

const KEY: &str = "alert";

pub(super) fn report(ui: &Ui, count: u64) {
    let title = tr("Clean Graph(s)");
    let message = format!("{count} {}", tr("node(s) removed from this graph. See Console for details."));
    let graphite = appearance::is_graphite(&Env::of(ui));
    WindowDialogs::of(ui.ctx(), &WindowKey::main()).with(|host| {
        if graphite {
            host.open(Report { title, message });
        } else {
            host.key_env(KEY, appearance::dialog::prompt_style);
            host.open(HostedAlert::new(Alert::new(title, message)));
        }
    });
}

struct Report {
    title: &'static str,
    message: String,
}

impl StackDialog for Report {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id(KEY)
    }

    fn key(&self) -> Option<&str> {
        Some(KEY)
    }

    // A standard alert opened before a theme switch may have a saved header override.
    fn look_key(&self) -> Option<&str> {
        None
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let words = Env::of(ui).words::<CommonWords>();
        let ok = FooterButton::new(words.ok.clone(), DialogRole::Accept);
        appearance::dialog::alert(ui, self.title, self.message.clone(), vec![ok]).map(|_| DialogResult::Ok(()))
    }

    fn confirm(&mut self, _: &Context) -> Option<()> {
        Some(())
    }

    fn json_fields(&self) -> Option<Value> {
        Some(json!({"message": self.message}))
    }
}

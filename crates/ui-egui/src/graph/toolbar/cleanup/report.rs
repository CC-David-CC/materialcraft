use super::KEY;
use crate::appearance;
use craft_ui::dialog::{DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use egui::{Context, Ui};
use serde_json::{Value, json};

pub(super) struct Report {
    pub(super) title: &'static str,
    pub(super) message: String,
}

impl StackDialog for Report {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id(KEY)
    }

    fn key(&self) -> Option<&str> {
        Some(KEY)
    }

    // A theme switch can leave a saved header override from the standard alert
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

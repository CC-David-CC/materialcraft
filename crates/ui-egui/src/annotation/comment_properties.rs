use super::frame_properties::text_row;
use crate::{MaterialCraftApp, i18n::tr};
use egui::Ui;
use serde_json::json;

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, comment: &materialcraft_engine::core::Comment, owner: super::Owner<'_>) {
    crate::properties::section(ui, "comment-parameters", tr("Parameters"), |ui| {
        let events = text_row(ui, tr("Description"), "Comment description", &comment.text, 8, None);
        owner.send(app, ui, &events, |v| json!({"text":v}));
    });
}

use crate::view3d::property_colors::{self, Channels};
use crate::{MaterialCraftApp, i18n::tr};
use craft_behavior::{DocKey, value::EditEvents};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::text::TextField;
use egui::Ui;
use serde_json::json;

/// A caption above a text field that fills the width. The field keeps its own accessible `name`; the caption
/// describes it.
pub(super) fn text_row(ui: &mut Ui, caption: &'static str, name: &'static str, value: &str, lines: usize, doc_key: Option<DocKey>) -> EditEvents<String> {
    crate::properties::caption::field(ui, caption)
        .show(ui, |ui, _| {
            let mut field = TextField::new(name, Bind::given(value.to_owned())).lines(lines).sizing(Sizing::FillWidth).keeps_name(true);
            if let Some(key) = doc_key {
                field = field.doc_key(key);
            }
            field.show(ui).events
        })
        .inner
        .unwrap_or_default()
}

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, frame: &materialcraft_engine::core::Frame, owner: super::Owner<'_>) {
    let id = frame.id;

    crate::properties::section(ui, "frame-parameters", tr("Parameters"), |ui| {
        let events = crate::properties::caption::checkbox(ui, tr("Title Visible"), frame.title_visible, true);
        owner.send(app, ui, &events, |v| json!({"titleVisible":v}));

        let events = text_row(ui, tr("Title"), "Frame title", &frame.title, 1, None);
        owner.send(app, ui, &events, |v| json!({"title":v}));

        let events = crate::properties::caption::field(ui, tr("Frame Color"))
            .show(ui, |ui, _| property_colors::linear_input(app, ui, ("frame", id), tr("Frame Color"), Srgba::from_array(frame.color), Channels::Rgba))
            .inner
            .unwrap_or_default();
        owner.send(app, ui, &events, |v| json!({"color":v.to_array()}));

        let events = text_row(ui, tr("Description"), "Frame description", &frame.description, 8, None);
        owner.send(app, ui, &events, |v| json!({"description":v}));
    });
}

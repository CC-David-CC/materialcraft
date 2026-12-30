use super::frame_properties::text_row;
use crate::{MaterialCraftApp, i18n::tr};
use craft_behavior::DocKey;
use craft_ui::runtime::focus::{self, FocusTarget};
use egui::Ui;
use materialcraft_engine::{AnnotationSelection, GraphTarget, core::Pin};
use serde_json::json;

/// The pin description field, so a library pin drop can focus it.
const PIN_DESCRIPTION: DocKey = DocKey::new("materialcraft.pin-description");

/// Clicking a marker should reveal its properties even when reselecting the same marker after
/// inspecting a 3D setting. Keep keyboard focus on the graph for selection and deletion.
pub(crate) fn refresh_pin_selection(app: &mut MaterialCraftApp, command: &str) {
    let selected = app.session.annotation_selection;
    if app.graph.pin_description_focus.is_some_and(|id| selected != Some(AnnotationSelection::Pin(id))) {
        app.graph.pin_description_focus = None;
    }
    if command == "graph.annotation.select"
        && matches!(selected, Some(AnnotationSelection::Pin(_)))
        && app.session.annotation_target == app.graph.annotation_target
        && !crate::properties::is_pinned(app)
    {
        crate::view3d::uninspect(app);
        app.ui.dock.reveal(crate::docking::Panel::Properties);
    }
}

/// The SBS pin label is edited as its Description property.
pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, owner: super::Owner<'_>, pin: &Pin) {
    let id = pin.id;
    crate::properties::section(ui, "pin-parameters", tr("Parameters"), |ui| {
        let label = tr("Description");
        let events = text_row(ui, label, label, &pin.name, 4, Some(PIN_DESCRIPTION));

        // Keep the request until a non-measuring pass consumes it
        if owner.graph == GraphTarget::active(&app.session)
            && app.graph.pin_description_focus == Some(id)
            && app.session.annotation_selection == Some(AnnotationSelection::Pin(id))
            && app.session.annotation_target == *owner.canvas
            && focus::request(ui.ctx(), FocusTarget::Doc(PIN_DESCRIPTION))
        {
            app.graph.pin_description_focus = None;
        }

        owner.send(app, ui, &events, |description| json!({"description":description}));
    });
}

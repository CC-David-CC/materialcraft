use crate::{
    MaterialCraftApp,
    i18n::{tr, trf},
};
use craft_ui::{
    buttons::Button,
    contract::{Show as _, ShowContainer as _},
    display::Text,
    layout_components::Row,
};
use egui::Ui;
use materialcraft_engine::core::{BaseParameter, Graph, Node};
use serde_json::json;

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, graph: &Graph, anchor: &Node) {
    let ids = app.session.selection.clone();
    let selected: Vec<_> = ids.iter().filter_map(|&id| graph.node(id).ok()).collect();
    if selected.len() != ids.len() || selected.len() < 2 {
        return;
    }
    super::section(ui, "selection", tr("Selected nodes"), |ui| {
        let count = selected.len();
        let enabled = selected.iter().filter(|node| !node.disabled).count();
        let _ = Text::new(trf("{enabled} of {count} nodes enabled", &[("enabled", &enabled), ("count", &count)])).show(ui);
        Row::new().show(ui, |ui, _| {
            for (label, disabled) in [("Enable all", false), ("Disable all", true)] {
                if Button::new(tr(label)).show(ui).clicked() {
                    app.run("graph.node.disable", json!({"ids":ids,"disabled":disabled}));
                }
            }
        });
        let _ = Text::new(format!("{} · {} #{}", tr("Editing"), crate::graph::node_label(anchor), anchor.id.0)).show(ui);
        if selected.iter().any(|node| matches!(node.def.as_str(), "input_value" | "output" | "dot")) {
            return;
        }
        for parameter in BaseParameter::ALL {
            let mixed = selected.iter().any(|node| super::parameter_control::base_changed(anchor, node, parameter));
            if !mixed {
                continue;
            }
            let label = tr(parameter.label());
            let _ = Text::new(format!("{label} · {}", tr("Mixed values"))).show(ui);
            if selected.iter().any(|node| node.base.functions.contains_key(&parameter)) {
                let _ = Text::new(tr("A selected value is driven by a function.")).show(ui);
            } else {
                let value = crate::graph::value_text::value_text(&parameter.value(&anchor.base));
                let name = trf("Copy {setting} and inheritance to all ({value})", &[("setting", &label), ("value", &value)]);
                if Button::new(name).show(ui).clicked() {
                    app.run("graph.selection.copyBase", json!({"id":anchor.id,"ids":ids,"param":parameter.identifier()}));
                }
            }
        }
    });
}

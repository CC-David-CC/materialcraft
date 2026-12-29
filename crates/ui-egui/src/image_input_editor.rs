use crate::{MaterialCraftApp, i18n::tr, properties::caption};
use craft_ui::contract::{Bind, Props as _, Show as _, Sizing};
use craft_ui::display::Text;
use craft_ui::text::NumberField;
use materialcraft_engine::{
    GraphTarget,
    core::Node,
    eval,
    nodes::{MAX_IMAGE_INPUTS, image_input_prefix},
};
use serde_json::json;

pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut egui::Ui, target: GraphTarget, node: &Node) {
    let Some(prefix) = image_input_prefix(&node.def) else { return };
    let Ok(graph) = target.get(&app.session) else { return };
    let Ok(package) = target.package(&app.session) else { return };

    let mut present = [false; MAX_IMAGE_INPUTS];
    let slots: Vec<_> = eval::ports(package, graph, node)
        .0
        .into_iter()
        .filter_map(|port| {
            if port.value_type.is_some() {
                return None;
            }

            let index = port.id.strip_prefix(prefix)?.parse::<u8>().ok()?;
            present[usize::from(index)] = true;
            let source = graph.input_of(node.id, &port.id).map(|wire| format!("{} / {}", wire.from.0, wire.from_port));
            Some((index, source))
        })
        .collect();
    let mut next_slot = false;
    let mut add = None;
    let mut remove = None;
    crate::properties::with_controls(
        ui,
        "image-inputs",
        tr("Image inputs"),
        |ui| {
            next_slot = crate::properties::add_control(ui, tr("Add image input"), present.contains(&false)).clicked();
        },
        |ui| {
            if let Some(next) = present.iter().position(|visible| !visible) {
                let key = ui.scope_id().with(("image-index", target, node.id));
                let mut number = ui.data(|data| data.get_temp::<f64>(key)).or(Some(next as f64));
                let label = tr("Image index");
                caption::variable_line(ui, label, |_| {});
                let field = NumberField::new(label, Bind::bound(&mut number))
                    .fixed_decimals(0)
                    .commit_decimals(0)
                    .range(0.0..=(MAX_IMAGE_INPUTS - 1) as f64)
                    .sizing(Sizing::FillWidth)
                    .show(ui);
                let _ = crate::properties::number_events(field, ui);
                let index = number.map(|value| value as usize);
                let vacant = index.is_some_and(|index| present.get(index) == Some(&false));
                if crate::properties::enabled_fields(ui, vacant, |ui| crate::properties::add_action(ui, tr("Add by index"))) {
                    add = index;
                }

                ui.data_mut(|data| {
                    if let Some(number) = number.filter(|_| add.is_none()) {
                        data.insert_temp(key, number);
                    } else {
                        data.remove::<f64>(key);
                    }
                });
            }
            for (index, source) in &slots {
                ui.push_id(index, |ui| {
                    caption::function_parameter(ui);
                    let state = source.as_deref().unwrap_or_else(|| tr("Vacant"));
                    Text::new(format!("{} {index} · {state}", tr("Image input"))).show(ui);
                    if source.is_none() && crate::properties::remove_action(ui, format!("{} {index}", tr("Remove image input"))) {
                        remove = Some(usize::from(*index));
                    }
                });
            }
        },
    );

    if next_slot {
        add = present.iter().position(|visible| !visible);
    }
    if let Some(index) = remove.or(add) {
        app.run("graph.node.image_input", json!({"document":target.document,"graph":target.graph,"id":node.id,"index":index,"remove":remove.is_some()}));
    }
}

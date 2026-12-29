//! Exposed arguments and typed value bridges use the same ownership and priority as the evaluator.
use super::{input::input_editor, section};
use crate::{MaterialCraftApp, edit_commit, i18n::tr};
use craft_behavior::IconId;
use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::contract::Show as _;
use craft_ui::display::{Shade, Text};
use craft_ui::style::TypeRole;
use egui::Ui;
use materialcraft_engine::{
    GraphTarget,
    core::{ExposedParameter, Graph, Node, Value},
    graph_visibility::GraphVisibility,
    nodes::ParameterDescriptor,
};
use serde_json::json;

fn bridge_input(node: &Node) -> ExposedParameter {
    let id = materialcraft_engine::eval::identifier(node);
    let default = node.params.get("default").unwrap_or(&Value::Float(0.0));
    let metadata = node.port_metadata.as_deref();
    let mut entry =
        metadata.and_then(|m| m.widget.as_ref()).and_then(|w| w.parameter(&id, default)).unwrap_or_else(|| ExposedParameter::new(&id, default.clone()));
    if !node.label.is_empty() {
        entry.label = node.label.clone();
    }
    if let Some(Value::Text(group)) = node.params.get("group") {
        entry.group = group.clone();
    }
    if let Some(Value::Text(description)) = node.params.get("description") {
        entry.description = description.clone();
    }
    if let Some(m) = metadata {
        entry.visible_if = m.visible_if.clone();
    }
    entry
}

fn bridge_inputs(graph: &Graph) -> Vec<ExposedParameter> {
    graph
        .nodes
        .iter()
        .filter(|bridge| bridge.def == "input_value")
        .map(bridge_input)
        .filter(|bridge| !graph.exposed.iter().any(|entry| entry.id == bridge.id))
        .collect()
}

pub(crate) fn instance_port_visible(app: &MaterialCraftApp, node: &Node, source: &GraphVisibility<'_>, port: &Node) -> bool {
    source.instance_port_visible(&app.session, node, port, crate::cook::preview_ready(app))
}

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, node: &Node, saved: Option<&Node>) {
    let active = target == GraphTarget::active(&app.session);
    let Ok(package) = target.package(&app.session) else { return };
    let Some((source_index, subgraph)) = materialcraft_engine::eval::instance_graph(package, node) else {
        let _ = Text::new(tr("The instanced graph is missing")).tone(Tone::Bad).show(ui);
        return;
    };

    // The shared graph snapshot keeps widget declarations alive while a row edits the instance
    let subgraph = subgraph.clone();
    let bridges = bridge_inputs(&subgraph);
    let entries = || subgraph.exposed.iter().chain(&bridges);
    let exposes_inputs = entries().next().is_some();

    let visibility = GraphVisibility::new(&subgraph);
    let value = |id: &str| visibility.instance_condition(&app.session, target, node, id, crate::cook::preview_ready(app));
    let exposed: Vec<&ExposedParameter> = entries().filter(|entry| materialcraft_engine::core::visibility::visible(&entry.visible_if, value)).collect();

    if active && super::section::action_button(ui, tr("Open graph"), IconId::new("mc-edit-graph")) {
        app.run("graph.select", json!({"ids":[node.id.0]}));
        crate::menus::invoke(app, ui.ctx(), "graph.node.edit");
        return;
    }
    if !active {
        let _ = Text::new(subgraph.display_name().to_owned()).role(TypeRole::BodyStrong).show(ui);
        if !super::is_pinned(app)
            && node.instance.as_ref().is_none_or(|instance| instance.package.is_empty())
            && super::section::action_button(ui, tr("Inspect source graph"), IconId::new("mc-edit-graph"))
        {
            super::inspect_graph(app, GraphTarget { document: target.document, graph: source_index });
            return;
        }
    }

    if !exposes_inputs {
        let _ = Text::new(tr("This graph exposes no inputs")).shade(Shade::Muted).show(ui);
    }

    let mut groups = std::collections::BTreeMap::<&str, Vec<&ExposedParameter>>::new();
    for entry in &exposed {
        if !entry.group.is_empty() {
            groups.entry(entry.group.as_str()).or_default().push(entry);
        }
    }

    // Render each named section at its first input and leave ungrouped rows in place
    for entry in &exposed {
        let group = entry.group.as_str();
        if group.is_empty() {
            ui.push_id(&entry.id, |ui| instance_param(app, ui, target, node, entry, saved));
        } else if let Some(entries) = groups.remove(group) {
            section(ui, &format!("instance-group-{group}"), group, |ui| {
                for &entry in &entries {
                    ui.push_id(&entry.id, |ui| instance_param(app, ui, target, node, entry, saved));
                }
            });
        }
    }
}

/// One exposed input of an instance, with its function actions when the input accepts a function.
fn instance_param(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, node: &Node, entry: &ExposedParameter, saved: Option<&Node>) {
    let unsaved = saved.is_some_and(|saved| super::parameter_control::specific_changed(saved, node, &entry.id));
    let active = target == GraphTarget::active(&app.session);
    let id = &entry.id;
    let descriptor = target.package(&app.session).ok().and_then(|package| ParameterDescriptor::for_node(package, node, id));
    let stored = node.params.get(id);
    let driven = node.functions.contains_key(id) || node.bindings.contains_key(id);
    let wire = target.get(&app.session).ok().and_then(|graph| graph.input_of(node.id, id));
    let wired = wire.is_some();
    let supplied = if wired { GraphVisibility::wired_value(&app.session, target, node, id, crate::cook::preview_ready(app)).cloned() } else { None };
    let inherited = descriptor.as_ref().map_or(&entry.default, |descriptor| &descriptor.default);
    let current = stored.or(supplied.as_ref()).unwrap_or(inherited).clone();
    if let Some(wire) = wire {
        let status = if driven || stored.is_some() { tr("Wire overridden") } else { tr("Connected") };
        let value = supplied.as_ref().map(crate::graph::value_text::value_text).unwrap_or_else(|| tr("No current preview").to_owned());
        let _ = Text::new(format!("{status} · #{} / {} · {value}", wire.from.0, wire.from_port)).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        if stored.is_none() && !driven {
            let _ = Text::new(tr("Editing this value overrides the connection.")).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        }
    }
    if inherited != &entry.default || stored.is_some() {
        let value = crate::graph::value_text::value_text;
        let _ = Text::new(format!("{} {} · {} {}", tr("Default"), value(&entry.default), tr("Source"), value(inherited)))
            .role(TypeRole::Caption)
            .shade(Shade::Muted)
            .show(ui);
    }
    let literal = |app: &mut MaterialCraftApp, ui: &mut Ui, actions: super::parameter::Actions<'_>| {
        ui.push_id(node.id, |ui| {
            input_editor(app, ui, entry, &current, unsaved, actions, |app, events| {
                let _ = edit_commit::send(
                    app,
                    events,
                    "graph.node.param",
                    |value| json!({"document":target.document,"graph":target.graph,"id":node.id.0,"param":entry.id,"value":value}),
                );
            })
        });
    };
    if let Some(descriptor) = descriptor
        && descriptor.supports_function
    {
        if active {
            super::parameter_control::row(app, ui, node, &descriptor, None, literal);
        } else {
            super::caption::function_parameter(ui);
            if !super::parameter_control::background(app, ui, target, node, &descriptor, None) {
                literal(app, ui, &mut |_| {});
            }
        }
    } else {
        super::caption::function_parameter(ui);
        literal(app, ui, &mut |_| {});
    }
    if stored.is_some() && !driven {
        let label = if wired { tr("Use connected value") } else { tr("Use source value") };
        if Button::new(label).show(ui).clicked() {
            app.run("graph.node.reset", json!({"document":target.document,"graph":target.graph,"id":node.id.0,"param":id}));
        }
    }
}

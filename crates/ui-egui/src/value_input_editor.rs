use craft_behavior::ColumnWidth;
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing, Trigger};
use craft_ui::display::Text;
use craft_ui::layout_components::Grid;
use craft_ui::menu::Menu;
use craft_ui::pickers::Select;
use egui::Ui;
use materialcraft_engine::GraphTarget;
use materialcraft_engine::core::{Node, Value, ValueType};
use serde_json::json;

use crate::{MaterialCraftApp, edit_commit, i18n::tr, properties::caption};

/// The entries of a value-type menu: the index into `ValueType::ALL` stands for the type.
fn type_entries() -> Vec<Entry<usize>> {
    ValueType::ALL.iter().enumerate().map(|(index, value_type)| Entry::new(index, tr(value_type.label()))).collect()
}

/// Extra typed inputs and their connections in the inspected graph.
pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, node: &Node) {
    show_at(app, ui, GraphTarget::active(&app.session), node);
}

pub(crate) fn show_at(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, node: &Node) {
    crate::image_input_editor::show(app, ui, target, node);
    // Match graph.node.value_input's capacity, including when the list is collapsed
    const MAX_VALUE_INPUTS: usize = 64;
    let mut picked = None;
    crate::properties::with_controls(
        ui,
        "value-inputs",
        tr("Value inputs"),
        |ui| {
            let label = tr("Add value input");
            let add = crate::properties::add_control(ui, label, node.input_values.len() < MAX_VALUE_INPUTS);
            if let Some(index) = Menu::new(label).opened_by(&add, Trigger::Press).pick(ui, &type_entries()).picked {
                picked = ValueType::ALL.get(index).copied();
            }
        },
        |ui| {
            if node.input_values.is_empty() {
                return;
            }

            let types: Vec<_> = ValueType::ALL.into_iter().map(|kind| Entry::new(kind, tr(kind.label()))).collect();
            for (name, kind) in &node.input_values {
                ui.push_id((target, node.id, name), |ui| {
                    let input = target.get(&app.session).ok().and_then(|graph| graph.input_of(node.id, name)).cloned();
                    let params =
                        |key: &str, value: serde_json::Value| json!({"document":target.document,"graph":target.graph,"id":node.id,"name":name,key:value});
                    let label = tr("Input name");
                    caption::variable_line(ui, label, |_| {});
                    let edits = craft_ui::text::TextField::new(label, Bind::given(name.clone())).sizing(Sizing::FillWidth).show(ui).events;
                    let _ = edit_commit::commit_only(app, &edits, "graph.node.value_input", |value| params("rename", json!(value)));
                    let label = tr("Value type");
                    caption::function_parameter(ui);
                    crate::properties::enabled_fields(ui, input.is_none(), |ui| {
                        let edits =
                            crate::properties::picker_field(ui, |ui| caption::field_label(ui, label), || Select::new(label, Bind::given(*kind), &types));
                        let _ = edit_commit::send(app, &edits, "graph.node.value_input", |kind| params("type", json!(kind.label())));
                    });
                    if let Some(wire) = input {
                        let source =
                            target.get(&app.session).ok().and_then(|graph| graph.node(wire.from).ok()).map(crate::graph::node_label).unwrap_or_default();
                        Text::new(format!("{} {} · {}", tr("Connected to"), source, wire.from_port)).show(ui);
                        let resolved = || {
                            if target != GraphTarget::active(&app.session) || !crate::cook::preview_ready(app) {
                                return None;
                            }
                            let result = app.session.cooked.nodes.get(&wire.from)?;
                            let port = app.session.output_ports(wire.from).iter().position(|id| *id == wire.from_port)?;
                            if result.error.is_some() {
                                return None;
                            }
                            result.outputs.get(port)?.as_value().map(crate::graph::value_text::value_text)
                        };
                        Text::new(resolved().unwrap_or_else(|| tr("Current value unavailable").to_owned())).show(ui);
                    } else {
                        Text::new(format!("{} · {}", tr("Disconnected"), crate::graph::value_text::value_text(&kind.default_value()))).show(ui);
                        if crate::properties::remove_action(ui, tr("Remove input")) {
                            app.run("graph.node.value_input", params("remove", json!(true)));
                        }
                    }
                });
            }
        },
    );

    if let Some(value_type) = picked {
        let Ok(graph) = target.get(&app.session) else { return };
        let Ok(package) = target.package(&app.session) else { return };
        let ports = materialcraft_engine::eval::ports(package, graph, node).0;
        let name = (1..=ports.len() + 1).map(|index| format!("value{index}")).find(|name| !ports.iter().any(|port| &port.id == name));
        if let Some(name) = name {
            app.run(
                "graph.node.value_input",
                json!({"document":target.document,"graph":target.graph,"id": node.id.0, "name": name, "type": value_type.label()}),
            );
        }
    }
}

/// The default value row of an input-value node: its type and its value.
pub(crate) fn default_value(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, node: &Node) {
    let value = node.params.get("default").cloned().unwrap_or(Value::Float(0.0));
    let mut kinds = ValueType::ALL.to_vec();
    kinds.sort_by_key(|kind| *kind as u32);
    let kind = ValueType::of(&value).unwrap_or(ValueType::Float);
    let types: Vec<_> = kinds.into_iter().map(|v| Entry::new(v, tr(v.label()))).collect();
    let identifier = materialcraft_engine::eval::identifier(node);
    let authored = node.port_metadata.as_ref().and_then(|data| data.widget.as_ref()).and_then(|widget| widget.parameter(&identifier, &value)).or_else(|| {
        target.get(&app.session).ok()?.exposed.iter().find(|input| input.id == identifier && ValueType::of(&input.default) == ValueType::of(&value)).cloned()
    });
    let input = authored.unwrap_or_else(|| materialcraft_engine::core::ExposedParameter::new(&identifier, value.clone()));

    let choices = materialcraft_engine::core::GraphInputWidget::editors(kind);
    let declared = input.widget.as_deref().filter(|w| w.value_type == kind && !w.name.is_empty());
    let selected = declared.map_or(choices[0].0, |w| w.name.as_str());
    let mut entries: Vec<_> = choices.iter().map(|(key, label)| Entry::new(key.to_string(), tr(label))).collect();
    if !choices.iter().any(|(key, _)| *key == selected) {
        entries.push(Entry::new(selected.to_owned(), selected.to_owned()));
    }
    // Share the row between the input type and its compatible editors.
    const TYPE_AND_EDITOR: &[ColumnWidth] = &[ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
    let (picked, edits) = Grid::new(TYPE_AND_EDITOR)
        .fill_width()
        .show(ui, |ui, _| {
            let label = tr("Value type");
            let picked = crate::properties::picker_field(ui, |ui| caption::field_label(ui, label), || Select::new(label, Bind::given(kind), &types));
            let label = tr("Editor");
            let edits =
                crate::properties::picker_field(ui, |ui| caption::field_label(ui, label), || Select::new(label, Bind::given(selected.to_owned()), &entries));
            (picked, edits)
        })
        .inner
        .unwrap_or_default();

    let picked = picked.map(|kind| if kind == ValueType::Float { Value::Float(1.0) } else { kind.default_value() });
    let _ = edit_commit::send(
        app,
        &picked,
        "graph.node.param",
        |value| json!({"document":target.document,"graph":target.graph,"id": node.id.0, "param": "default", "value": value}),
    );
    let _ = edit_commit::send(
        app,
        &edits,
        "graph.node.input_setting",
        |v| json!({"document":target.document,"graph":target.graph,"id":node.id.0,"setting":"editor","value":v}),
    );
    let edited = crate::properties::edit_input_value(app, ui, &input, &value, &tr("Value").into());
    let _ = edit_commit::send(
        app,
        &edited,
        "graph.node.param",
        |value| json!({"document":target.document,"graph":target.graph,"id": node.id.0, "param": "default", "value": value}),
    );
    if matches!(selected, "dropdownlist" | "enumbuttons") && kind == ValueType::Integer {
        crate::properties::section_closed(ui, "input-options", tr("Options"), |ui| {
            choice_options(
                app,
                ui,
                &input,
                "graph.node.input_setting",
                |options| json!({"document":target.document,"graph":target.graph,"id":node.id.0,"setting":"choices","value":options}),
            )
        });
    }
    if matches!(selected, "" | "slider" | "angle" | "inputfield" | "sizepow2")
        && matches!(
            input.editor(),
            materialcraft_engine::core::ParameterEditor::Slider
                | materialcraft_engine::core::ParameterEditor::Input
                | materialcraft_engine::core::ParameterEditor::Angle
        )
    {
        for (key, label, number) in [("min", "Minimum", input.min), ("max", "Maximum", input.max), ("step", "Step", input.step())] {
            if key == "step" && input.editor() == materialcraft_engine::core::ParameterEditor::Angle {
                continue;
            }

            caption::variable(ui, tr(label), false);
            let field = craft_ui::text::NumberField::new(tr(label), Bind::given(Some(f64::from(number)))).round_trip_f32(true).sizing(Sizing::FillWidth);
            let field = match key {
                "min" => field.range(f64::from(f32::MIN)..=f64::from(input.max)),
                "max" => field.range(f64::from(input.min)..=f64::from(f32::MAX)),
                _ => field,
            };
            let events = crate::properties::number_events(field.show(ui), ui);
            let _ = edit_commit::send(
                app,
                &events,
                "graph.node.input_setting",
                |v| json!({"document":target.document,"graph":target.graph,"id":node.id.0,"setting":key,"value":v}),
            );
        }
        let events = caption::checkbox(ui, tr("Clamp"), input.clamp, true);
        let _ = edit_commit::send(
            app,
            &events,
            "graph.node.input_setting",
            |v| json!({"document":target.document,"graph":target.graph,"id":node.id.0,"setting":"clamp","value":v}),
        );
    }
}

pub(crate) fn choice_options(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    input: &materialcraft_engine::core::ExposedParameter,
    command: &str,
    set: impl Fn(Vec<(i32, String)>) -> serde_json::Value,
) {
    let options: Vec<_> = input.options.iter().enumerate().map(|(i, label)| (input.option_values.get(i).copied().unwrap_or(i as i32), label.clone())).collect();
    for (index, (number, name)) in options.iter().enumerate() {
        ui.push_id(index, |ui| {
            let label = tr("Stored value");
            caption::variable(ui, label, false);
            let edit = craft_ui::text::NumberField::new(label, Bind::given(Some(f64::from(*number))))
                .fixed_decimals(0)
                .commit_decimals(0)
                .range(f64::from(i32::MIN)..=f64::from(i32::MAX))
                .sizing(Sizing::FillWidth)
                .show(ui);
            let edit = crate::properties::number_events(edit, ui);
            let _ = edit_commit::send(app, &edit, command, |v| {
                let mut updated = options.clone();
                if let Some(n) = v {
                    updated[index].0 = *n as i32;
                }
                set(updated)
            });
            let label = tr("Option label");
            caption::variable(ui, label, false);
            let edit = craft_ui::text::TextField::new(label, Bind::given(name.clone())).sizing(Sizing::FillWidth).show(ui).events;
            let _ = edit_commit::send(app, &edit, command, |v| {
                let mut updated = options.clone();
                updated[index].1.clone_from(v);
                set(updated)
            });
            if crate::properties::enabled_fields(ui, options.len() > 1, |ui| crate::properties::remove_action(ui, tr("Remove option"))) {
                let mut updated = options.clone();
                updated.remove(index);
                app.run(command, set(updated));
            }
        });
    }
    if crate::properties::add_action(ui, tr("Add option")) {
        let next = (0..=i32::MAX).find(|v| options.iter().all(|(code, _)| code != v)).unwrap_or(0);
        let mut updated = options;
        updated.push((next, next.to_string()));
        app.run(command, set(updated));
    }
}

pub(crate) fn visibility(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, node: &Node) {
    let name = tr("Visible if");
    let condition = |node: &Node| node.port_metadata.as_ref().map(|m| m.visible_if.clone()).unwrap_or_default();
    let expression = condition(node);
    let changed = target == GraphTarget::active(&app.session) && caption::saved_node(app, node.id).is_some_and(|saved| condition(saved) != expression);
    let unresolved = !expression.is_empty()
        && target.get(&app.session).is_ok_and(|graph| materialcraft_engine::graph_visibility::GraphVisibility::new(graph).evaluate(&expression).is_none());
    let warning = unresolved.then(|| tr("The visibility condition could not be evaluated. Check the expression and its input names."));
    caption::function_parameter(ui);
    caption::with_warning(app, ui, warning, |ui| caption::caption(ui, name, changed));
    let events = craft_ui::text::TextField::new(name, Bind::given(expression)).sizing(Sizing::FillWidth).show(ui).events;
    let _ =
        edit_commit::send(app, &events, "graph.node.port_settings", |v| json!({"document":target.document,"graph":target.graph,"id":node.id.0,"visibleIf":v}));
}

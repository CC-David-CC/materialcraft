//! Declaration controls are separate from the preview override and from socket defaults.
use super::{caption, graph::params};
use crate::{
    MaterialCraftApp, edit_commit,
    i18n::{tr, trf},
};
use craft_ui::{
    buttons::Button,
    contract::{Bind, Entry, Props as _, Show as _, Sizing},
    display::Text,
    pickers::Select,
    text::{NumberField, TextField},
};
use egui::Ui;
use materialcraft_engine::{
    GraphTarget,
    core::{ExposedParameter, Graph, ParameterEditor, Value, ValueType},
};
use serde_json::{Value as Json, json};

const COMMAND: &str = "graph.exposed.edit";

pub(super) fn add(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, graph: &Graph) {
    let label = if graph.function.is_some() { tr("Add argument") } else { tr("Add parameter") };
    if super::add_action(ui, label) {
        let used = graph.exposed.iter().map(|value| value.id.as_str()).collect::<std::collections::HashSet<_>>();
        if let Some(name) = (1..=used.len() + 1).map(|n| format!("parameter{n}")).find(|name| !used.contains(name.as_str())) {
            app.run("graph.exposed.add", params(target, json!({"id":name,"connectable":graph.function.is_some()})));
        }
    }
    if !graph.inputs.is_empty() && Button::new(tr("Reset all overrides")).show(ui).clicked() {
        app.run("graph.exposed.reset", params(target, json!({})));
    }
}

pub(super) fn edit(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, graph: &Graph, input: &ExposedParameter, active: bool) {
    let Some(kind) = ValueType::of(&input.default) else {
        Text::new(tr("Unsupported parameter type")).show(ui);
        return;
    };
    let patch = |key: &str, value: Json| params(target, json!({"id":input.id,(key):value}));
    let fields = [
        ("identifier", "Identifier", &input.id),
        ("label", "Label", &input.label),
        ("group", "Group", &input.group),
        ("description", "Description", &input.description),
        ("userData", "User Data", &input.user_data),
        ("visibleIf", "Visible if", &input.visible_if),
    ];
    for (key, label, value) in fields {
        caption::variable(ui, tr(label), false);
        let field = TextField::new(tr(label), Bind::given(value.clone())).sizing(Sizing::FillWidth);
        let field = if key == "description" { field.lines(3) } else { field };
        let events = field.show(ui).events;
        let _ = edit_commit::commit_only(app, &events, COMMAND, |text| patch(key, json!(text)));
    }
    if !input.visible_if.is_empty() && materialcraft_engine::graph_visibility::GraphVisibility::new(graph).evaluate(&input.visible_if).is_none() {
        Text::new(tr("The visibility condition could not be evaluated. Check the expression and its input names.")).show(ui);
    }
    if graph.function.is_some() {
        let events = caption::checkbox(ui, tr("Connectable"), input.connectable, true);
        let _ = edit_commit::send(app, &events, COMMAND, |v| patch("connectable", json!(v)));
    }
    let types: Vec<_> = ValueType::ALL.iter().map(|value| Entry::new(*value, tr(value.label()))).collect();
    let label = tr("Value type");
    let events = super::picker_field(ui, |ui| caption::field(ui, label), || Select::new(label, Bind::given(kind), &types));
    let _ = edit_commit::send(app, &events, COMMAND, |v| patch("type", json!(v)));
    Text::new(tr("Changing type resets the default and editor options.")).show(ui);

    let editors: Vec<_> = input.editor_choices().iter().map(|editor| Entry::new(*editor, tr(editor.label()))).collect();
    let label = tr("Editor");
    let events = super::picker_field(ui, |ui| caption::field(ui, label), || Select::new(label, Bind::given(input.editor()), &editors));
    let _ = edit_commit::send(app, &events, COMMAND, |v| patch("editor", json!(v)));

    caption::variable(ui, tr("Default value"), false);
    let events = super::edit_input_value(app, ui, input, &input.default, &tr("Default value").into());
    let _ = edit_commit::send(app, &events, COMMAND, |value| patch("default", json!(value)));
    if graph.inputs.contains_key(&input.id) && Button::new(tr("Reset override")).show(ui).clicked() {
        app.run("graph.exposed.reset", params(target, json!({"id":input.id})));
    }
    if matches!(input.editor(), ParameterEditor::Slider | ParameterEditor::Color | ParameterEditor::Input | ParameterEditor::Angle) {
        for (key, label, value) in [("min", "Minimum", input.min), ("max", "Maximum", input.max), ("step", "Step", input.step())] {
            caption::variable(ui, tr(label), false);
            let field = NumberField::new(tr(label), Bind::given(Some(f64::from(value)))).round_trip_f32(true).sizing(Sizing::FillWidth);
            let events = super::number_events(field.show(ui), ui);
            let _ = edit_commit::send(app, &events, COMMAND, |number| patch(key, json!(number)));
        }
        let events = caption::checkbox(ui, tr("Clamp"), input.clamp, true);
        let _ = edit_commit::send(app, &events, COMMAND, |flag| patch("clamp", json!(flag)));
    }
    let options = input.widget.as_deref();
    let option = |key: &str| options.and_then(|widget| widget.options.iter().find(|(name, _)| name == key)).map(|(_, value)| value.clone()).unwrap_or_default();
    let labels = match kind {
        ValueType::Float2 | ValueType::Integer2 | ValueType::Boolean => 2,
        ValueType::Float3 | ValueType::Integer3 => 3,
        ValueType::Float4 | ValueType::Integer4 => 4,
        _ => 0,
    };
    for index in 0..labels {
        let key = format!("label{index}");
        let label = if kind == ValueType::Boolean {
            tr(if index == 0 { "False label" } else { "True label" }).to_owned()
        } else {
            trf("Component {number}", &[("number", &(index + 1).to_string())])
        };
        caption::variable(ui, &label, false);
        let events = TextField::new(label, Bind::given(option(&key))).sizing(Sizing::FillWidth).show(ui).events;
        let _ = edit_commit::commit_only(app, &events, COMMAND, |value| patch("widgetOption", json!([key, value])));
    }
    let choice_list = materialcraft_engine::core::has_choice_list(input);
    let toggle = if kind == ValueType::String {
        Some(("multiline", "Multiline", option("multiline") == "1"))
    } else if kind == ValueType::Boolean || choice_list {
        Some(("buttonGroup", "Button group", options.is_some_and(|widget| widget.name == "enumbuttons")))
    } else {
        None
    };
    if let Some((key, label, current)) = toggle {
        let events = caption::checkbox(ui, tr(label), current, true);
        let _ = edit_commit::send(app, &events, COMMAND, |enabled| patch("widgetOption", json!([key, if *enabled { "1" } else { "0" }])));
    }

    if choice_list {
        crate::value_input_editor::choice_options(app, ui, input, COMMAND, |choices| patch("choices", json!(choices)));
    } else if let Value::Int(default) = input.default
        && super::add_action(ui, tr("Create choice list"))
    {
        app.run(COMMAND, patch("choices", json!([[default, default.to_string()]])));
    }
    for node in &graph.nodes {
        let bindings = node
            .bindings
            .iter()
            .filter(|(_, id)| **id == input.id)
            .map(|(key, _)| key.as_str())
            .chain(node.functions.iter().filter(|(_, function)| function.input_identifier() == Some(input.id.as_str())).map(|(key, _)| key.as_str()))
            .chain(node.base.functions.iter().filter(|(_, function)| function.input_identifier() == Some(input.id.as_str())).map(|(key, _)| key.identifier()));
        for name in bindings {
            Text::new(format!("{} / {}", crate::graph::node_label(node), name)).show(ui);
        }
    }
    if let Some(index) = graph.exposed.iter().position(|other| other.id == input.id) {
        for (label, to) in [("Move earlier", index.checked_sub(1)), ("Move later", (index + 1 < graph.exposed.len()).then_some(index + 1))] {
            if let Some(to) = to
                && Button::new(tr(label)).show(ui).clicked()
            {
                edit_commit::run_alone(app, COMMAND, patch("index", json!(to)));
            }
        }
    }
    if !active && super::remove_action(ui, tr("Delete input")) {
        app.run("graph.exposed.delete", params(target, json!({"id":input.id})));
    }
}

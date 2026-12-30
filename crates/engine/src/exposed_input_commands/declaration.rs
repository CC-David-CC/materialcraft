//! Change one declaration without rebuilding unrelated widget options, values or presets.
use crate::{
    GraphTarget, Result, Session,
    commands::{bad, strp},
};
use materialcraft_core::{ExposedParameter, GraphInputWidget, ParameterEditor, Value, ValueType};
use serde_json::{Value as Json, json};

const COMMAND: &str = "graph.exposed.edit";

pub(super) fn reset(session: &mut Session, parameters: &Json) -> Result<Json> {
    let target = GraphTarget::resolve(session, parameters)?;
    let id = strp(parameters, "id");
    if parameters.get("id").is_some() && !target.get(session)?.exposed.iter().any(|entry| Some(entry.id.as_str()) == id) {
        return Err(bad("graph.exposed.reset", "select a graph input"));
    }
    target.edit(session, "Reset graph input", |package| {
        let graph = package.graph_mut(target.graph)?;
        if let Some(id) = id {
            graph.inputs.remove(id);
        } else {
            let names: Vec<_> = graph.exposed.iter().map(|entry| entry.id.clone()).collect();
            for name in names {
                graph.inputs.remove(&name);
            }
        }
        Ok(Json::Null)
    })
}

fn widget(input: &mut ExposedParameter, kind: ValueType) -> &mut GraphInputWidget {
    let name = match input.editor() {
        ParameterEditor::Angle => "angle",
        ParameterEditor::Input => "inputfield",
        ParameterEditor::Function => "functionbutton",
        ParameterEditor::Dropdown => "dropdownlist",
        ParameterEditor::Color => "color",
        ParameterEditor::Text => "text",
        ParameterEditor::Toggle => "buttons",
        ParameterEditor::Slider => "slider",
    };
    input.widget.get_or_insert_with(|| Box::new(GraphInputWidget { value_type: kind, name: name.into(), options: Vec::new() }))
}

fn choice_widget(input: &mut ExposedParameter, name: &str) {
    use std::fmt::Write as _;

    let default = input.default.as_i32().unwrap_or_default();
    let mut text = input.option_values.iter().position(|code| *code == default).map_or_else(|| default.to_string(), |i| i.to_string());
    for (index, label) in input.options.iter().enumerate() {
        let code = input.option_values.get(index).copied().unwrap_or(index as i32);
        let _ = write!(text, ";{code};{label}");
    }
    let widget = widget(input, ValueType::Integer);
    widget.name = name.into();
    widget.set_option("parameters", text);
}

fn settings(input: &mut ExposedParameter, parameters: &Json, function: bool) -> Result<()> {
    for (key, slot) in [
        ("label", &mut input.label),
        ("description", &mut input.description),
        ("group", &mut input.group),
        ("userData", &mut input.user_data),
        ("visibleIf", &mut input.visible_if),
    ] {
        if let Some(value) = parameters.get(key) {
            *slot = value.as_str().ok_or_else(|| bad(COMMAND, format!("{key} must be text")))?.into();
        }
    }
    if let Some(value) = parameters.get("connectable") {
        if !function {
            return Err(bad(COMMAND, "add a value input node for a material socket"));
        }
        input.connectable = value.as_bool().ok_or_else(|| bad(COMMAND, "connectable must be a Boolean"))?;
    }
    if let Some(value) = parameters.get("default") {
        input.default = input.default.coerce_json(value).ok_or_else(|| bad(COMMAND, "wrong default type"))?;
        crate::graph_validation::value(&input.default).map_err(|error| bad(COMMAND, error))?;
    }
    let kind = ValueType::of(&input.default).ok_or_else(|| bad(COMMAND, "unsupported input type"))?;
    if let Some(value) = parameters.get("choices") {
        let choices = serde_json::from_value::<Vec<(i32, String)>>(value.clone()).map_err(|_| bad(COMMAND, "expected integer values and labels"))?;
        let mut codes = std::collections::HashSet::new();
        if kind != ValueType::Integer || choices.is_empty() || choices.iter().any(|(n, s)| !codes.insert(*n) || s.contains(';')) {
            return Err(bad(COMMAND, "supply distinct integer choices and labels without semicolons"));
        }
        let selected = choices.iter().position(|(code, _)| Some(*code) == input.default.as_i32()).unwrap_or(0);
        let button_group = input.widget.as_ref().is_some_and(|widget| widget.name == "enumbuttons");
        let implicit = matches!(input.default, Value::Enum(_)) && choices.iter().enumerate().all(|(i, (code, _))| *code == i as i32);
        if implicit {
            input.default = Value::Enum(selected as u32);
        } else {
            input.default = Value::Int(choices[selected].0);
        }
        (input.option_values, input.options) = choices.into_iter().unzip();
        if implicit {
            input.option_values.clear();
        }
        input.editor = Some(ParameterEditor::Dropdown);
        choice_widget(input, if button_group { "enumbuttons" } else { "dropdownlist" });
    }
    if let Some(value) = parameters.get("editor") {
        let editor = serde_json::from_value::<ParameterEditor>(value.clone()).map_err(|_| bad(COMMAND, "unknown editor"))?;
        if !input.editor_choices().contains(&editor) {
            return Err(bad(COMMAND, "editor unavailable for this type"));
        }
        if input.editor() != editor {
            input.editor = Some(editor);
            input.widget = None;
        }
    }
    if let Some(value) = parameters.get("widgetOption") {
        let (key, text) = serde_json::from_value::<(String, String)>(value.clone()).map_err(|_| bad(COMMAND, "expected a widget name and value"))?;
        match key.as_str() {
            "buttonGroup" if kind == ValueType::Boolean || materialcraft_core::has_choice_list(input) => {
                let name = if text == "1" {
                    "enumbuttons"
                } else if kind == ValueType::Boolean {
                    "buttons"
                } else {
                    "dropdownlist"
                };
                if kind == ValueType::Integer {
                    choice_widget(input, name);
                } else {
                    widget(input, kind).name = name.into();
                }
            }
            "label0" | "label1" | "label2" | "label3" | "multiline" => widget(input, kind).set_option(&key, text),
            _ => return Err(bad(COMMAND, "unsupported widget option")),
        }
    }
    for (key, slot) in [("min", &mut input.min), ("max", &mut input.max)] {
        if let Some(value) = super::number(parameters, key)? {
            *slot = value;
        }
    }
    if let Some(value) = parameters.get("clamp") {
        input.clamp = value.as_bool().ok_or_else(|| bad(COMMAND, "clamp must be a Boolean"))?;
    }
    if parameters.get("step").is_some() {
        input.step = super::number(parameters, "step")?;
    }
    if input.min > input.max || input.step.is_some_and(|step| step <= 0.0) {
        return Err(bad(COMMAND, "check the range and supply a positive step"));
    }
    input.clamp_default();
    Ok(())
}

pub(super) fn edit(session: &mut Session, parameters: &Json) -> Result<Json> {
    let target = GraphTarget::resolve(session, parameters)?;
    let graph = target.get(session)?;
    let id = strp(parameters, "id").ok_or_else(|| bad(COMMAND, "select a declaration"))?;
    let mut entries = graph.exposed.iter().enumerate().filter(|(_, entry)| entry.id == id);
    let Some((index, entry)) = entries.next() else { return Err(bad(COMMAND, "no matching declaration")) };
    if entries.next().is_some() {
        return Err(bad(COMMAND, "ambiguous declaration identifier"));
    }
    let mut input = entry.clone();
    let destination = parameters
        .get("index")
        .map(|value| value.as_u64().and_then(|v| usize::try_from(v).ok()).filter(|i| *i < graph.exposed.len()).ok_or_else(|| bad(COMMAND, "invalid position")))
        .transpose()?
        .unwrap_or(index);
    if let Some(value) = parameters.get("identifier") {
        let name = value
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
            .ok_or_else(|| bad(COMMAND, "use letters, numbers and underscores"))?;
        if name != id
            && (graph.exposed.iter().any(|item| item.id == name)
                || graph.inputs.contains_key(name)
                || graph.presets.iter().any(|preset| preset.values.contains_key(name)))
        {
            return Err(bad(COMMAND, "identifier already in use"));
        }
        input.id = name.to_string();
    }
    if let Some(value) = parameters.get("type") {
        let kind = serde_json::from_value::<ValueType>(value.clone()).map_err(|_| bad(COMMAND, "unknown type"))?;
        if ValueType::of(&input.default) != Some(kind) {
            if graph.inputs.contains_key(id) || graph.presets.iter().any(|preset| preset.values.contains_key(id)) {
                return Err(bad(COMMAND, "reset this input and remove its preset values before changing type"));
            }
            input.default = kind.default_value();
            input.widget = None;
            input.options.clear();
            input.option_values.clear();
            input.editor = None;
        }
    }
    if input.id != id || ValueType::of(&input.default) != ValueType::of(&entry.default) {
        if graph.nodes.iter().any(|node| {
            node.def == "input_value"
                && materialcraft_eval::identifier(node) == input.id
                && Some(node.params.get("default").and_then(ValueType::of).unwrap_or(ValueType::Float)) != ValueType::of(&input.default)
        }) {
            return Err(bad(COMMAND, "The value input has a different type. Rename the port first."));
        }

        let bound = graph.functions().flat_map(|f| &f.nodes).any(|node| node.op != "set" && crate::function_variables::variable_name(node) == Some(id))
            || graph.nodes.iter().any(|node| node.bindings.values().any(|value| value == id))
            || crate::graph_property_commands::visibility_depends_on(graph, id);
        let owner = target.package(session)?;
        let packages = session.open_packages();
        let path = packages.iter().find(|entry| entry.0 == target.document).and_then(|entry| entry.2);
        let identity = session.file_identity(target.document);
        let used = packages.into_iter().any(|(document, package, _, _)| {
            package.graphs.iter().flat_map(|graph| graph.instances()).any(|instance| {
                let source =
                    if instance.package.is_empty() { document == target.document } else { [path, identity].contains(&Some(instance.package.as_str())) };
                source && owner.graph_by_name(&instance.graph).is_some_and(|(index, _)| index == target.graph)
            })
        });
        if bound || used {
            return Err(bad(COMMAND, "disconnect references before changing the input identifier or type"));
        }
    }

    settings(&mut input, parameters, graph.function.is_some())?;
    let choices_changed = parameters.get("choices").is_some();
    if choices_changed {
        let codes: std::collections::HashSet<_> = (0..input.options.len()).map(|i| input.option_values.get(i).copied().unwrap_or(i as i32)).collect();
        let stored = graph.inputs.get(id).into_iter().chain(graph.presets.iter().filter_map(|preset| preset.values.get(id)));
        for value in stored {
            if !matches!(value, Value::Int(_) | Value::Enum(_)) || !value.as_i32().is_some_and(|code| codes.contains(&code)) {
                return Err(bad(COMMAND, "Keep the choices used by the current override and saved presets, or update those values first."));
            }
        }
    }
    target.edit_merged(session, &format!("declaration:{}:{id}", target.graph), "Edit graph input", |package| {
        let graph = package.graph_mut(target.graph)?;
        if input.id != id {
            if let Some(value) = graph.inputs.remove(id) {
                graph.inputs.insert(input.id.clone(), value);
            }
            for preset in &mut graph.presets {
                if let Some(value) = preset.values.remove(id) {
                    preset.values.insert(input.id.clone(), value);
                }
            }
        }
        if choices_changed {
            // Preset application and export require the declaration's exact value representation
            let convert = |value: &mut Value| {
                if let Some(code) = value.as_i32() {
                    *value = if matches!(input.default, Value::Enum(_)) { Value::Enum(code as u32) } else { Value::Int(code) };
                }
            };
            if let Some(value) = graph.inputs.get_mut(&input.id) {
                convert(value);
            }
            for preset in &mut graph.presets {
                if let Some(value) = preset.values.get_mut(&input.id) {
                    convert(value);
                }
            }
        }
        if let Some(value) = graph.inputs.get_mut(&input.id) {
            input.clamp_value(value);
        }
        graph.exposed.remove(index);
        graph.exposed.insert(destination, input);
        Ok(json!({"index":destination}))
    })
}

pub(super) fn preset(session: &mut Session, parameters: &Json) -> Result<Json> {
    const PRESET: &str = "graph.preset.edit";
    let target = GraphTarget::resolve(session, parameters)?;
    let name = strp(parameters, "name").ok_or_else(|| bad(PRESET, "select a preset"))?;
    let presets = &target.get(session)?.presets;
    let index = presets.iter().position(|preset| preset.name == name).ok_or_else(|| bad(PRESET, "unknown preset"))?;
    let duplicate = parameters.get("duplicate").is_some();
    let new_name = parameters
        .get("duplicate")
        .or_else(|| parameters.get("rename"))
        .map(|value| value.as_str().map(str::trim).filter(|name| !name.is_empty()).ok_or_else(|| bad(PRESET, "supply a new name")))
        .transpose()?
        .unwrap_or(name);
    if (duplicate || new_name != name) && presets.iter().any(|preset| preset.name == new_name) {
        return Err(bad(PRESET, "preset name in use"));
    }
    let destination = parameters
        .get("index")
        .map(|v| {
            v.as_u64()
                .and_then(|number| usize::try_from(number).ok())
                .filter(|index| *index < presets.len() + usize::from(duplicate))
                .ok_or_else(|| bad(PRESET, "invalid preset position"))
        })
        .transpose()?
        .unwrap_or(if duplicate { index + 1 } else { index });
    target.edit(session, "Edit preset", |package| {
        let presets = &mut package.graph_mut(target.graph)?.presets;
        let mut preset = if duplicate { presets[index].clone() } else { presets.remove(index) };
        preset.name = new_name.into();
        presets.insert(destination, preset);
        Ok(Json::Null)
    })
}

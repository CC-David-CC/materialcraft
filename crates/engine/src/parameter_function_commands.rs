use crate::{
    Result, Session, cmd,
    commands::{CommandSpec, always, bad, boolp, has_graph, strp},
    parameter_target::ParameterTarget,
};
use materialcraft_core::{BaseParameters, FunctionGraph, ValueType};
use serde_json::{Value as Json, json};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "graph.node.function",
            "Set parameter function",
            [],
            None,
            "{id?, document?, graph?, param, base?: false, mode?: empty|constant, value?: constant value, function?: {nodes, output}, remove?: false}",
            always,
            set_function
        ),
        cmd!(
            "graph.node.function.edit",
            "Edit parameter function",
            [],
            None,
            "{id?, param, base?: false} resolves the parameter function to open",
            has_graph,
            edit
        ),
        cmd!(
            "graph.node.reset",
            "Reset parameters",
            [],
            None,
            "{id?, document?, graph?, param? (default: all specific parameters), base?: false}",
            always,
            reset
        ),
        cmd!("graph.node.bind", "Bind parameter to input", [], None, "{id?, document?, graph?, param, base?: false, input: exposed id or null}", always, bind),
        cmd!(
            "graph.node.parameterInfo",
            "Inspect parameter",
            [],
            None,
            "{id?, document?, graph?, param, base?: false} returns the parameter's type, driver and inheritance",
            always,
            info
        ),
    ]
}

fn set_function(session: &mut Session, parameters: &Json) -> Result<Json> {
    let command = "graph.node.function";
    let (owner, id) = crate::node_cmds::targeted_node(session, command, parameters)?;
    let target = ParameterTarget::from_node(id, command, parameters)?;
    let descriptor = target.descriptor_at(session, command, owner)?;
    if !descriptor.supports_function {
        return Err(bad(command, "this parameter does not support a function"));
    }

    if boolp(parameters, "remove") == Some(true) {
        return owner.edit(session, "Remove parameter function", |package| {
            target.clear(package.graph_mut(owner.graph)?, false)?;
            Ok(Json::Null)
        });
    }

    let mode = strp(parameters, "mode");
    if mode.is_some_and(|mode| !matches!(mode, "empty" | "constant")) {
        return Err(bad(command, "mode must be empty or constant"));
    }

    let function = if let Some(function) = parameters.get("function").filter(|value| !value.is_null()) {
        serde_json::from_value::<FunctionGraph>(function.clone()).map_err(|error| bad(command, error.to_string()))?
    } else if mode == Some("empty") {
        FunctionGraph::default()
    } else if mode.is_none()
        && let Some(function) = target.function(owner.get(session)?)
    {
        function.clone()
    } else {
        let value = if let Some(value) = parameters.get("value").filter(|value| !value.is_null()) {
            descriptor.default.coerce_json(value).ok_or_else(|| bad(command, "incorrect constant value type"))?
        } else {
            target.current_at(session, &descriptor, owner)?
        };
        FunctionGraph::constant(value)
    };
    crate::graph_validation::function(&function).map_err(|error| bad(command, error))?;
    owner.edit(session, "Set parameter function", |package| {
        target.set_function(package.graph_mut(owner.graph)?, function)?;
        Ok(json!({"target": target.function_target()}))
    })
}

fn edit(session: &mut Session, parameters: &Json) -> Result<Json> {
    let command = "graph.node.function.edit";
    let target = ParameterTarget::resolve(session, command, parameters)?;
    target.descriptor(session, command)?;
    target.function(session.graph()?).ok_or_else(|| bad(command, "parameter has no function"))?;

    Ok(json!({"target": target.function_target()}))
}

fn reset(session: &mut Session, parameters: &Json) -> Result<Json> {
    let (owner, node) = crate::node_cmds::targeted_node(session, "graph.node.reset", parameters)?;
    let target = parameters.get("param").map(|_| ParameterTarget::from_node(node, "graph.node.reset", parameters)).transpose()?;
    let subject = owner.get(session)?.node(node)?;
    if subject.def == "input_value" && boolp(parameters, "base") != Some(true) && target.as_ref().is_none_or(|target| target.identifier() == "default") {
        crate::graph_property_commands::check_value_type(session, owner, subject, ValueType::Float, "graph.node.reset")?;
    }
    if let Some(target) = &target {
        let descriptor = target.descriptor_at(session, "graph.node.reset", owner)?;
        if target.identifier() == "identifier"
            && subject.is_graph_port()
            && let materialcraft_core::Value::Text(name) = descriptor.default
        {
            session.finish_edit();
            return crate::graph_property_commands::rename_port(session, owner, node, &name);
        }
    }

    owner.edit(session, "Reset parameters", |package| {
        if let Some(target) = target {
            target.clear(package.graph_mut(owner.graph)?, true)?;
        } else {
            let node = package.graph_mut(owner.graph)?.node_mut(node)?;
            if boolp(parameters, "base") == Some(true) {
                node.base = BaseParameters::default();
            } else {
                node.params.retain(|parameter, _| matches!(parameter.as_str(), "graph" | "identifier"));
                node.bindings.clear();
                node.functions.clear();
            }
        }

        Ok(Json::Null)
    })
}

fn bind(session: &mut Session, parameters: &Json) -> Result<Json> {
    let command = "graph.node.bind";
    let (owner, id) = crate::node_cmds::targeted_node(session, command, parameters)?;
    let target = ParameterTarget::from_node(id, command, parameters)?;
    let descriptor = target.descriptor_at(session, command, owner)?;
    let function = match parameters.get("input") {
        Some(Json::Null) => None,
        Some(Json::String(identifier)) => {
            let input = owner.get(session)?.exposed.iter().find(|input| &input.id == identifier).ok_or_else(|| bad(command, "no such exposed input"))?;
            let expected =
                ValueType::of(&descriptor.default).filter(|_| descriptor.supports_function).ok_or_else(|| bad(command, "this parameter cannot be exposed"))?;
            if ValueType::of(&input.default) != Some(expected) {
                return Err(bad(command, format!("input must be {}", expected.label())));
            }

            Some(FunctionGraph::input(identifier, expected))
        }
        _ => return Err(bad(command, "input must be an exposed identifier or null")),
    };
    owner.edit(session, "Bind parameter", |package| {
        match function {
            Some(function) => target.set_function(package.graph_mut(owner.graph)?, function)?,
            None => target.clear(package.graph_mut(owner.graph)?, false)?,
        }

        Ok(Json::Null)
    })
}

fn info(session: &mut Session, parameters: &Json) -> Result<Json> {
    let command = "graph.node.parameterInfo";
    let (owner, id) = crate::node_cmds::targeted_node(session, command, parameters)?;
    let target = ParameterTarget::from_node(id, command, parameters)?;
    let descriptor = target.descriptor_at(session, command, owner)?;
    let graph = owner.get(session)?;
    let function = target.function(graph);
    let inheritance = match target {
        ParameterTarget::Base { node, parameter } => Some(parameter.inheritance(&graph.node(node)?.base)),
        _ => None,
    };
    let current = target.current_at(session, &descriptor, owner);
    Ok(json!({"target": target.function_target(), "label": descriptor.label, "default": descriptor.default,
        "expectedType": ValueType::of(&descriptor.default), "supportsFunction": descriptor.supports_function,
        "value": current.as_ref().ok(), "error": current.as_ref().err().map(ToString::to_string), "function": function, "input": function.and_then(FunctionGraph::input_identifier),
        "inheritance": inheritance, "warnings": function.map(|function| crate::function_inspection::warnings_for(graph, &target.function_target(), function)).unwrap_or_default()}))
}

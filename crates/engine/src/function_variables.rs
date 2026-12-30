use std::collections::{BTreeMap, BTreeSet};

use materialcraft_core::{BaseParameter, FunctionNode, Graph, Value, ValueType};
use materialcraft_nodes::function::{FunctionScope, SystemVariable, node_types};

use crate::{FunctionGraphTarget, FunctionVariable, Result, commands::bad};

pub(crate) fn variable_name(node: &FunctionNode) -> Option<&str> {
    match &node.value {
        Some(Value::Text(name)) if node.op.starts_with("get_") || matches!(node.op.as_str(), "set" | "isdefined") => Some(name),
        _ => None,
    }
}

pub(crate) fn variable_scope(target: &FunctionGraphTarget, document: &Graph) -> FunctionScope {
    match target {
        FunctionGraphTarget::Pattern { parameter, .. } if parameter == "randomseed" => FunctionScope::FxMapRandomSeed,
        FunctionGraphTarget::Pattern { .. } => FunctionScope::FxMap,
        FunctionGraphTarget::Base { parameter: BaseParameter::RandomSeed, .. } | FunctionGraphTarget::GraphBase { parameter: BaseParameter::RandomSeed } => {
            FunctionScope::RandomSeed
        }
        FunctionGraphTarget::Parameter { node, parameter } if parameter == "function" => match document.node(*node).map(|node| node.def.as_str()) {
            Ok("pixel_processor") => FunctionScope::PixelProcessor,
            Ok("value_processor") => FunctionScope::ValueProcessor,
            _ => FunctionScope::Node,
        },
        _ => FunctionScope::Node,
    }
}

/// Suggestions preserve typed names, even while a graph is being assembled.
pub(crate) fn suggestions(target: &FunctionGraphTarget, document: &Graph, id: u32) -> Result<Vec<FunctionVariable>> {
    let command = "graph.function.variables";
    let function = target.in_graph(document)?;
    let node = function.node(id).ok_or_else(|| bad(command, "missing function node"))?;
    if !node.op.starts_with("get_") && !matches!(node.op.as_str(), "set" | "isdefined") {
        return Err(bad(command, "select a Get, Set or Is Defined node"));
    }

    let types = node_types(function).map_err(|error| bad(command, error))?;
    let typed_node = match node.op.as_str() {
        "isdefined" => None,
        "set" => node.inputs.first().copied().flatten(),
        _ => Some(id),
    };
    let expected = typed_node.and_then(|id| types.get(&id)).and_then(|code| ValueType::from_code(*code));
    let scope = variable_scope(target, document);
    let mut variables: Vec<_> = SystemVariable::ALL
        .into_iter()
        .filter(|variable| node.op != "set" && variable.available_in(scope) && expected.is_none_or(|expected| expected == variable.value_type()))
        .map(|variable| FunctionVariable { name: variable.name().into(), value_type: variable.value_type(), system: true })
        .collect();

    let mut custom = BTreeMap::new();
    for input in &document.exposed {
        if let Some(value_type) = ValueType::of(&input.default) {
            custom.insert(input.id.clone(), value_type);
        }
    }

    if let Some(owner) = target.owner() {
        custom.extend(document.node(owner)?.input_values.iter().map(|(name, value_type)| (name.clone(), *value_type)));
    }
    if let FunctionGraphTarget::Pattern { owner, node, parameter } = target
        && let Some(Value::PatternGraph(pattern)) = document.node(*owner)?.params.get("pattern")
    {
        pattern_locals(pattern, *node, parameter, &mut custom);
    }

    let mut explicitly_set = BTreeSet::new();
    for candidate in &function.nodes {
        if (candidate.op.starts_with("get_") || candidate.op == "set")
            && let Some(Value::Text(name)) = &candidate.value
            && let Some(value_type) = types.get(&candidate.id).and_then(|code| ValueType::from_code(*code))
            && expected.is_none_or(|expected| expected == value_type)
        {
            if node.op == "set" && candidate.op == "set" {
                explicitly_set.insert(name.as_str());
            }
            custom.entry(name.clone()).or_insert(value_type);
        }
    }

    variables.extend(
        custom
            .into_iter()
            .filter(|(name, value_type)| {
                !name.is_empty()
                    && (SystemVariable::named(name).is_none() || explicitly_set.contains(name.as_str()))
                    && expected.is_none_or(|expected| expected == *value_type)
            })
            .map(|(name, value_type)| FunctionVariable { name, value_type, system: false }),
    );
    Ok(variables)
}

fn pattern_locals(pattern: &materialcraft_core::PatternGraph, selected: u32, parameter: &str, names: &mut BTreeMap<String, ValueType>) {
    use materialcraft_nodes::pattern::quadrant_mode;

    // Mode functions run before traversal. Drawing functions can read assignments at this node and its ancestors
    if pattern.nodes.iter().any(|node| node.id == selected && quadrant_mode(node.kind, parameter)) {
        return;
    }

    let mut parents = BTreeMap::<_, Vec<_>>::new();
    for node in &pattern.nodes {
        for child in node.children.iter().flatten() {
            parents.entry(*child).or_default().push(node.id);
        }
    }
    let mut distance = BTreeMap::from([(selected, 0usize)]);
    let mut pending = std::collections::VecDeque::from([(selected, 0usize)]);
    while let Some((id, depth)) = pending.pop_front() {
        for &parent in parents.get(&id).into_iter().flatten() {
            if let std::collections::btree_map::Entry::Vacant(slot) = distance.entry(parent) {
                slot.insert(depth + 1);
                pending.push_back((parent, depth + 1));
            }
        }
    }

    // Assignments closer to the selected node shadow those in more distant scopes
    let mut scope: Vec<_> = pattern.nodes.iter().filter_map(|node| distance.get(&node.id).map(|depth| (*depth, node))).collect();
    scope.sort_by_key(|(depth, _)| std::cmp::Reverse(*depth));
    for (_, node) in scope {
        for (key, value) in &node.parameters {
            let Value::Function(body) = value else { continue };
            if quadrant_mode(node.kind, key) || (node.id == selected && key == parameter) || !body.nodes.iter().any(|candidate| candidate.op == "set") {
                continue;
            }

            let Ok(types) = node_types(body) else { continue };
            for assignment in body.nodes.iter().filter(|candidate| candidate.op == "set") {
                if let Some(name) = variable_name(assignment)
                    && let Some(kind) = types.get(&assignment.id).copied().and_then(ValueType::from_code)
                {
                    names.insert(name.into(), kind);
                }
            }
        }
    }
}

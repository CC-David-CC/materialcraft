use crate::FunctionGraphTarget;
use materialcraft_core::{BaseParameter, FunctionGraph, Graph, Value};

pub fn warnings_for(document: &Graph, target: &FunctionGraphTarget, function: &FunctionGraph) -> Vec<String> {
    let mut messages = materialcraft_nodes::function::warnings(function);
    if let Some(output) = materialcraft_nodes::function::output_node(function)
        && let Err(message) = crate::function_output::validate(document, target, function, output.id)
    {
        messages.push(message);
    }
    messages
}

/// Return a sampler's unwired slot in the same numbering used by the cook.
/// A standalone function receives its images from the caller.
pub fn missing_image_input(graph: &Graph, target: &FunctionGraphTarget, node: &materialcraft_core::FunctionNode) -> Option<i32> {
    use materialcraft_nodes::function::FunctionScope;

    if !matches!(node.op.as_str(), "samplecol" | "samplelum") || matches!(target, FunctionGraphTarget::Graph) {
        return None;
    }

    let index = match node.value {
        Some(Value::Int2([index, _])) => index,
        None => 0,
        _ => return None,
    };
    let Ok(slot) = u8::try_from(index) else { return Some(index) };

    // Ordinary parameter functions run with an empty image context
    match target.scope_in(graph) {
        FunctionScope::Node | FunctionScope::RandomSeed => return Some(index),
        FunctionScope::FxMap | FunctionScope::FxMapRandomSeed | FunctionScope::PixelProcessor | FunctionScope::ValueProcessor => {}
    }

    // The FX-Map evaluator passes the slice after background, so pattern0 is slot zero
    let owner = graph.node(target.owner()?).ok()?;
    let prefix = materialcraft_nodes::image_input_prefix(&owner.def)?;
    graph.input_of(owner.id, &format!("{prefix}{slot}")).is_none().then_some(index)
}

pub fn warnings(graph: &Graph) -> Vec<(FunctionGraphTarget, Vec<String>)> {
    let mut entries = Vec::new();
    let mut inspect = |target: FunctionGraphTarget, function: &FunctionGraph| {
        let mut messages = warnings_for(graph, &target, function);
        let missing: std::collections::BTreeSet<_> = function.nodes.iter().filter_map(|node| missing_image_input(graph, &target, node)).collect();
        for index in missing {
            if index < 0 {
                messages.push(format!("Invalid image input {index}"));
            } else {
                messages.push(format!("Image input {index} · No source connected. Sampling returns zero."));
            }
        }

        if !messages.is_empty() {
            entries.push((target, messages));
        }
    };
    if let Some(function) = &graph.function {
        inspect(FunctionGraphTarget::Graph, function);
    }
    if let Some(function) = &graph.seed_function {
        inspect(FunctionGraphTarget::GraphBase { parameter: BaseParameter::RandomSeed }, function);
    }
    if let Some(function) = &graph.output_size_function {
        inspect(FunctionGraphTarget::GraphBase { parameter: BaseParameter::OutputSize }, function);
    }

    for node in &graph.nodes {
        for (parameter, function) in &node.base.functions {
            inspect(FunctionGraphTarget::Base { node: node.id, parameter: *parameter }, function);
        }
        for (parameter, function) in &node.functions {
            inspect(FunctionGraphTarget::Dynamic { node: node.id, parameter: parameter.clone() }, function);
        }
        let defaults = materialcraft_nodes::find(&node.def)
            .into_iter()
            .flat_map(|definition| &definition.params)
            .filter(|parameter| !node.params.contains_key(parameter.id))
            .map(|parameter| (parameter.id, &parameter.default));
        for (parameter, value) in node.params.iter().map(|(parameter, value)| (parameter.as_str(), value)).chain(defaults) {
            match value {
                Value::Function(function) => inspect(FunctionGraphTarget::Parameter { node: node.id, parameter: parameter.into() }, function),
                Value::PatternGraph(pattern) => {
                    for child in &pattern.nodes {
                        for (parameter, value) in &child.parameters {
                            if let Value::Function(function) = value {
                                inspect(FunctionGraphTarget::Pattern { owner: node.id, node: child.id, parameter: parameter.clone() }, function);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    entries
}

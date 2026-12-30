use crate::{
    graph::node_label,
    i18n::{current, tr, trf},
};
use materialcraft_engine::{
    core::{Graph, GraphData, MISSING_NODE},
    eval::Cooked,
    function_inspection,
};
use std::{collections::HashSet, sync::Weak};

/// The Explorer can inspect an unopened graph without cooking it or retaining any of its images.
#[derive(Clone, Default)]
pub(super) struct GraphWarnings {
    snapshot: Weak<GraphData>,
    language: &'static str,
    authored: String,
    preview: Option<(u64, String)>,
}

impl GraphWarnings {
    pub(super) fn message(&mut self, graph: &Graph, preview: Option<(u64, &Cooked)>) -> String {
        let snapshot = graph.weak_snapshot();
        let language = current().code;
        if !self.snapshot.ptr_eq(&snapshot) || self.language != language {
            *self = Self { snapshot, language, authored: authored_warnings(graph), preview: None };
        }

        // Keep the last published diagnostics when changing tabs, until the graph changes or cooks again
        if let Some((generation, cooked)) = preview
            && self.preview.as_ref().is_none_or(|(held, _)| *held != generation)
        {
            let failures = graph.nodes.iter().filter(|node| node.def != MISSING_NODE).filter_map(|node| {
                let error = cooked.nodes.get(&node.id)?.error.as_deref()?;
                Some(trf("{node} failed: {error}", &[("node", &node_label(node)), ("error", &error)]))
            });
            self.preview = Some((generation, failures.collect::<Vec<_>>().join("\n")));
        }

        match &self.preview {
            Some((_, errors)) if self.authored.is_empty() => errors.clone(),
            Some((_, errors)) if !errors.is_empty() => format!("{}\n{errors}", self.authored),
            _ => self.authored.clone(),
        }
    }
}

fn authored_warnings(graph: &Graph) -> String {
    let mut warnings = Vec::new();
    if graph.function.is_none() {
        let mut outputs = graph.nodes.iter().filter(|node| node.def == "output").peekable();
        if outputs.peek().is_none() {
            warnings.push(tr("No output node defined").to_owned());
        } else {
            let connected: HashSet<_> = graph.connections.iter().filter(|wire| wire.to_port == "input").map(|wire| wire.to).collect();
            for output in outputs.filter(|node| !connected.contains(&node.id)) {
                warnings.push(trf("Output “{name}” is not connected", &[("name", &node_label(output))]));
            }
        }
        for node in graph.nodes.iter().filter(|node| node.def == MISSING_NODE) {
            warnings.push(trf("Missing node: {name}", &[("name", &node_label(node))]));
        }
    }

    for (_, messages) in function_inspection::warnings(graph) {
        warnings.extend(messages.iter().map(|message| tr(message).to_owned()));
    }
    warnings.join("\n")
}

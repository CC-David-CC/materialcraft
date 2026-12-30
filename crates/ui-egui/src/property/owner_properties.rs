use crate::{MaterialCraftApp, i18n::tr};
use craft_ui::{contract::Show as _, display::Text};
use egui::Ui;
use materialcraft_engine::{
    FunctionGraphTarget, GraphTarget,
    core::{Graph, Node, NodeId, Value},
};

/// The node through which a breadcrumb's child graph was entered.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum OwnerProperties {
    GraphBase(materialcraft_engine::core::BaseParameter),
    Material(NodeId),
    Pattern { owner: NodeId, node: u32 },
    Function { target: FunctionGraphTarget, node: u32 },
}

impl OwnerProperties {
    pub(super) fn label(&self, graph: &Graph) -> Option<String> {
        match self {
            Self::GraphBase(parameter) => {
                FunctionGraphTarget::GraphBase { parameter: *parameter }.in_graph(graph).ok()?;
                Some(format!("{} · {}", graph.display_name(), tr(parameter.label())))
            }
            Self::Material(id) => graph.node(*id).ok().map(crate::graph::node_label),
            Self::Pattern { owner, node } => super::pattern_graph(graph, *owner)?.nodes.iter().find(|n| n.id == *node).map(|n| tr(n.kind.label()).to_owned()),
            Self::Function { target, node } => Some(materialcraft_engine::nodes::function::node_label(target.in_graph(graph).ok()?.node(*node)?).to_owned()),
        }
    }

    pub(super) fn show(&self, app: &mut MaterialCraftApp, ui: &mut Ui, graph: GraphTarget) {
        match self {
            Self::GraphBase(parameter) => {
                let Ok(document) = graph.get(&app.session).cloned() else { return };
                super::inspect(app, ui, (graph, self), |app, ui| {
                    crate::function::properties::body(app, ui, graph, &document, &FunctionGraphTarget::GraphBase { parameter: *parameter });
                });
            }
            Self::Material(id) => {
                let Ok(snapshot) = graph.get(&app.session).cloned() else { return };
                let Ok(node) = snapshot.node(*id) else { return };
                super::inspect(app, ui, (graph, self), |app, ui| {
                    if graph == GraphTarget::active(&app.session) {
                        super::node::show(app, ui, node);
                    } else {
                        background_material(app, ui, graph, node);
                    }
                });
            }
            Self::Pattern { owner, node } => crate::pattern::properties::show_at(app, ui, graph, *owner, Some(*node)),
            Self::Function { target, node } => {
                crate::function::properties::show_at(app, ui, graph, target, *node);
            }
        }
    }
}

/// Active-canvas node commands require an active graph. Read the background owner's values from its own package.
fn background_material(app: &mut MaterialCraftApp, ui: &mut Ui, graph: GraphTarget, node: &Node) {
    // Keep the inspected owner's name visible even when Node details is collapsed.
    Text::new(crate::graph::node_label(node)).show(ui);
    if node.is_graph_port() {
        if matches!(node.def.as_str(), "input_color" | "input_grayscale") {
            super::section(ui, "base", tr("Base parameters"), |ui| super::node::background_base(app, ui, graph, node));
        }
        super::graph_port::show_at(app, ui, graph, node, None);
        return;
    }

    if node.def == "dot" {
        super::node::portal(app, ui, graph, node, None);
        return;
    }
    let definition = materialcraft_engine::nodes::find(&node.def);
    super::section(ui, "base", tr("Base parameters"), |ui| super::node::background_base(app, ui, graph, node));
    if node.def == "graph_instance" {
        super::section(ui, "instance", tr("Instance parameters"), |ui| {
            super::instance::show(app, ui, graph, node, None);
        });
    } else if let Some(definition) = definition {
        super::section(ui, "specific", tr("Specific parameters"), |ui| {
            for parameter in &definition.params {
                let enabled = node.functions.contains_key(parameter.id)
                    || node.bindings.contains_key(parameter.id)
                    || super::node::active_at(app, graph, node, definition, parameter.id);
                super::enabled_fields(ui, enabled, |ui| {
                    ui.push_id(parameter.id, |ui| super::graph_port::specific_row(app, ui, graph, node, parameter, false));
                });
            }
        });
    }
    crate::value_input_editor::show_at(app, ui, graph, node);
    super::node::identity(app, ui, graph, node);
}

pub(crate) fn display_value(ui: &mut Ui, label: &str, value: &Value) {
    super::caption::caption(ui, tr(label), false);
    let value = match value {
        Value::Function(_) | Value::PatternGraph(_) | Value::Gradient(_) | Value::Curve(_) => tr(value.type_name()).to_owned(),
        _ => crate::graph::value_text::value_text(value),
    };
    Text::new(value).show(ui);
}

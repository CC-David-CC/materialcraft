use materialcraft_engine::graph_visibility::GraphVisibility;
use serde_json::json;

use super::shown::Shown;
use crate::{MaterialCraftApp, graph::visible_node_outputs};

/// One entry of the 2D view's output menu
pub(super) struct OutputChoice {
    pub(super) label: String,
    pub(super) current: bool,
    /// What `view.2d` runs with to show it
    pub(super) parameters: serde_json::Value,
}

impl OutputChoice {
    /// An output node is shown
    fn shows_output(app: &MaterialCraftApp, shown: &Shown) -> bool {
        app.session.graph().is_ok_and(|graph| graph.node(shown.node).is_ok_and(|node| node.def == "output"))
    }

    fn current_port(app: &MaterialCraftApp, shown: &Shown) -> usize {
        if app.session.view2d.node == Some(shown.node) { app.session.view2d.port } else { 0 }
    }

    /// Even one visible graph output has a menu. Other nodes need a choice beyond the current port.
    pub(super) fn available(app: &MaterialCraftApp, shown: &Shown) -> bool {
        if super::is_pinned(app) {
            return false;
        }
        if Self::shows_output(app, shown) {
            return app.session.graph().is_ok_and(|graph| {
                let visibility = GraphVisibility::new(graph);
                graph.nodes.iter().any(|node| node.def == "output" && visibility.port_visible(node))
            });
        }
        let port = Self::current_port(app, shown);
        visible_node_outputs(app, shown.node).any(|(index, _)| index != port)
    }

    /// The visible outputs of the graph when an output node is shown, else those of the shown node
    pub(super) fn all(app: &MaterialCraftApp, shown: &Shown) -> Vec<OutputChoice> {
        if super::is_pinned(app) {
            return Vec::new();
        }

        let Ok(graph) = app.session.graph() else { return Vec::new() };

        if Self::shows_output(app, shown) {
            let visibility = GraphVisibility::new(graph);
            return graph
                .nodes
                .iter()
                .filter(|node| node.def == "output" && visibility.port_visible(node))
                .map(|node| {
                    let (label, identifier) = (crate::graph::image_label(node), materialcraft_engine::eval::identifier(node));
                    let label = if label == identifier { format!("({identifier})") } else { format!("{label} ({identifier})") };
                    OutputChoice { label, current: node.id == shown.node, parameters: json!({"node": node.id.0}) }
                })
                .collect();
        }

        let port = Self::current_port(app, shown);
        visible_node_outputs(app, shown.node)
            .map(|(index, label)| OutputChoice { label, current: index == port, parameters: json!({"node": shown.node.0, "port": index}) })
            .collect()
    }
}

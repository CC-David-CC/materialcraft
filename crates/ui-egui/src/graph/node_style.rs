use crate::i18n::tr;
use materialcraft_engine::{
    core::{Node, Value},
    nodes::PortKind,
};
/// A node's display label
pub fn node_label(n: &Node) -> String {
    if !n.label.is_empty() {
        return n.label.clone();
    }

    default_node_label(n)
}

/// A channel identifier such as "roughness" is more useful in the 2D view than
/// the automatic Output sequence. Keep an authored label ahead of either.
pub(crate) fn image_label(node: &Node) -> String {
    if node.def == "output"
        && (node.label == "Output" || node.label.strip_prefix("Output ").is_some_and(|suffix| suffix.parse::<usize>().is_ok()))
        && let Some(Value::Text(id)) = node.params.get("identifier")
        && !id.is_empty()
        && id != "output"
    {
        return default_node_label(node);
    }
    node_label(node)
}

pub(super) fn default_node_label(n: &Node) -> String {
    if let Some(instance) = &n.instance {
        return if instance.label.is_empty() { instance.graph.clone() } else { instance.label.clone() };
    }

    let label = match n.def.as_str() {
        "graph_instance" => match n.params.get("graph") {
            Some(Value::Text(g)) => g.clone(),
            _ => tr("Graph instance").into(),
        },
        "output" | "input_color" | "input_grayscale" | "input_value" => materialcraft_engine::eval::identifier(n),
        d => {
            if let Some(definition) = materialcraft_engine::nodes::find(d) {
                return tr(definition.label).into();
            }

            d.to_string()
        }
    };

    label.split(['_', ' ']).filter(|word| !word.is_empty()).fold(String::with_capacity(label.len()), |mut display, word| {
        if !display.is_empty() {
            display.push(' ');
        }

        let mut letters = word.chars();
        if let Some(first) = letters.next() {
            display.extend(first.to_uppercase());
            display.extend(letters);
        }

        display
    })
}

/// Whether a node with these outputs has a picture to show; a node that only outputs values shows its number in a short body
pub fn shows_preview(outputs: &[materialcraft_engine::eval::Port]) -> bool {
    outputs.is_empty() || outputs.iter().any(|port| port.kind != PortKind::Value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_engine::core::NodeId;

    #[test]
    fn default_labels_are_capitalized_without_changing_identifiers_or_custom_labels() {
        for definition in ["input_color", "input_grayscale", "input_value", "output"] {
            let mut node = Node::new(NodeId(1), definition, [0.0; 2]);
            node.params.insert("identifier".into(), Value::Text("échantillon_value".into()));
            assert_eq!(node_label(&node), "Échantillon Value");
            assert_eq!(materialcraft_engine::eval::identifier(&node), "échantillon_value");
            node.label = "my exact_label".into();
            assert_eq!(node_label(&node), "my exact_label");
        }
        let node = Node::new(NodeId(2), "unknown_primitive", [0.0; 2]);
        assert_eq!(node_label(&node), "Unknown Primitive");
    }
}

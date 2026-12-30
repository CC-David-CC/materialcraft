//! Presentation rules for graph inputs and outputs. The complete interface stays available for editing and cooking.
use crate::{GraphTarget, Session};
use materialcraft_core::{Graph, GraphIndex, Node, Value, visibility};
use materialcraft_eval::{Port, identifier};
use std::{
    borrow::Cow,
    cell::OnceCell,
    collections::{BTreeMap, HashMap, HashSet},
};

/// Resolve declaration defaults once per graph snapshot, only when a condition actually references an input.
pub struct GraphVisibility<'a> {
    graph: &'a Graph,
    overrides: Option<&'a BTreeMap<String, Value>>,
    defaults: OnceCell<HashMap<Cow<'a, str>, &'a Value>>,
}

impl<'a> GraphVisibility<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        Self { graph, overrides: None, defaults: OnceCell::new() }
    }

    /// A published variation applies its preset and explicit values over the graph's stored values.
    pub(crate) fn with_overrides(mut self, values: &'a BTreeMap<String, Value>) -> Self {
        self.overrides = Some(values);
        self
    }

    /// Exposed inputs take precedence over value ports with the same identifier, as in the evaluator.
    pub fn input(&self, id: &str) -> Option<&'a Value> {
        let defaults = self.defaults.get_or_init(|| {
            let mut values = HashMap::with_capacity(self.graph.exposed.len());
            for input in &self.graph.exposed {
                values.entry(Cow::Borrowed(input.id.as_str())).or_insert(&input.default);
            }
            for port in self.graph.nodes.iter().filter(|node| node.def == "input_value") {
                static IMPLICIT_DEFAULT: Value = Value::Float(0.0);
                let default = port.params.get("default").unwrap_or(&IMPLICIT_DEFAULT);
                values.entry(Cow::Owned(materialcraft_eval::identifier(port))).or_insert(default);
            }
            values
        });
        let default = *defaults.get(id)?;
        Some(self.overrides.and_then(|values| values.get(id)).or_else(|| self.graph.inputs.get(id)).unwrap_or(default))
    }

    pub fn evaluate(&self, condition: &str) -> Option<bool> {
        visibility::evaluate(condition, |id| self.input(id).and_then(condition_number))
    }

    pub fn port_visible(&self, node: &Node) -> bool {
        node.port_metadata.as_ref().is_none_or(|metadata| self.evaluate(&metadata.visible_if) != Some(false))
    }

    /// The active cook is valid only for its own graph, even when two graphs use the same node IDs.
    pub fn wired_value<'s>(session: &'s Session, target: GraphTarget, node: &Node, id: &str, ready: bool) -> Option<&'s Value> {
        if !ready || target != GraphTarget::active(session) {
            return None;
        }

        let wire = target.get(session).ok()?.input_of(node.id, id)?;
        if session.cooked.nodes.get(&node.id)?.error.is_some() {
            return None;
        }

        let source = session.cooked.nodes.get(&wire.from)?;
        if source.error.is_some() {
            return None;
        }

        let port = session.output_ports(wire.from).iter().position(|port| *port == wire.from_port)?;
        source.outputs.get(port)?.as_value()
    }

    /// Apply the same argument precedence to the inspector, the canvas and layout commands.
    pub fn instance_condition(&self, session: &Session, target: GraphTarget, node: &Node, id: &str, ready: bool) -> Option<f64> {
        let inherited = self.input(id)?;
        if node.functions.contains_key(id) || node.bindings.contains_key(id) {
            if target == GraphTarget::active(session) {
                let result = session.cooked.nodes.get(&node.id).filter(|result| ready && result.error.is_none())?;
                return result.parameters.get(id).and_then(condition_number);
            }

            let binding = node.bindings.get(id)?;
            return target.get(session).ok()?.input_value(binding).and_then(condition_number);
        }

        if let Some(current) = node.params.get(id) {
            return condition_number(current);
        }
        if target.get(session).ok()?.input_of(node.id, id).is_some() {
            return Self::wired_value(session, target, node, id, ready).and_then(condition_number);
        }

        condition_number(inherited)
    }

    pub fn instance_port_visible(&self, session: &Session, node: &Node, port: &Node, ready: bool) -> bool {
        let Some(metadata) = &port.port_metadata else { return true };
        let target = GraphTarget::active(session);
        visibility::visible(&metadata.visible_if, |id| self.instance_condition(session, target, node, id, ready))
    }

    /// Keep both ends of existing wires and retain original cook slots for visible output previews.
    pub fn filter_instance_ports(
        &self,
        node: &Node,
        index: &GraphIndex<'_>,
        inputs: &mut Vec<Port>,
        outputs: &mut Vec<Port>,
        mut visible: impl FnMut(&Node) -> bool,
    ) -> Option<Box<[usize]>> {
        let mut hidden_inputs = HashSet::new();
        let mut hidden_outputs = HashSet::new();
        for port in self.graph.nodes.iter().filter(|port| port.is_graph_port()) {
            if port.port_metadata.as_ref().is_none_or(|m| m.visible_if.is_empty()) || visible(port) {
                continue;
            }
            let id = identifier(port);
            if port.def == "output" {
                hidden_outputs.insert(id);
            } else if index.input_of(node.id, &id).is_none() {
                hidden_inputs.insert(id);
            }
        }

        inputs.retain(|port| !hidden_inputs.contains(&port.id));
        if hidden_outputs.is_empty() {
            return None;
        }

        let slots = outputs.iter().enumerate().filter_map(|(slot, port)| (!hidden_outputs.contains(&port.id)).then_some(slot)).collect();
        outputs.retain(|port| !hidden_outputs.contains(&port.id) || index.outgoing(node.id).iter().any(|wire| wire.from_port == port.id));
        Some(slots)
    }
}

/// Read integers exactly and floats as their shortest decimal so a stored 0.1 equals the condition literal 0.1.
pub fn condition_number(value: &Value) -> Option<f64> {
    match value {
        Value::Int(value) => Some(f64::from(*value)),
        Value::Enum(value) => Some(f64::from(*value)),
        other => other.as_f32()?.to_string().parse().ok(),
    }
}

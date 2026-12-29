use super::{WireRef, wire_id};
use crate::MaterialCraftApp;
use craft_ui::graph::{NodeId as GraphNodeId, PortRef, Wire};
use materialcraft_engine::core::{Graph, GraphData, GraphIndex, Node, NodeId};
use materialcraft_engine::eval::{Port, identifier, ports_with_connections};
use materialcraft_engine::graph_visibility::GraphVisibility;
use materialcraft_engine::nodes::PortKind;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Weak;

/// Keep the original cook slots even when an earlier instance output is hidden.
pub(crate) fn visible_node_outputs(app: &MaterialCraftApp, id: NodeId) -> impl Iterator<Item = (usize, String)> {
    let mut hidden = HashSet::new();
    if let Ok(graph) = app.session.graph()
        && let Ok(node) = graph.node(id)
        && node.def == "graph_instance"
        && let Some((_, source)) = app.session.pkg.instance_graph(node)
    {
        let visibility = GraphVisibility::new(source);
        for port in source.nodes.iter().filter(|port| port.def == "output") {
            if !crate::properties::instance_port_visible(app, node, &visibility, port) {
                hidden.insert(identifier(port));
            }
        }
    }
    app.session.output_ports(id).into_iter().enumerate().filter(move |(_, name)| !hidden.contains(name))
}

/// Authored and localized data for a card. Cook results can change while this stays valid.
pub(super) struct MaterialCard {
    pub title: String,
    pub description: Option<&'static str>,
    pub def: Cow<'static, str>,
    pub inputs: Box<[Port]>,
    pub outputs: Box<[Port]>,
    /// Original cook indices available to preview if some outputs are hidden
    pub output_slots: Option<Box<[usize]>>,
    pub primary: Option<usize>,
    pub dot: bool,
    pub disabled: bool,
}

impl MaterialCard {
    fn new(node: &Node, inputs: Vec<Port>, outputs: Vec<Port>, output_slots: Option<Box<[usize]>>) -> Self {
        let definition = materialcraft_engine::nodes::find(&node.def);
        let description = definition.map(|def| crate::i18n::tr(def.description)).filter(|text| !text.is_empty());

        // Value inputs can precede images. Respect the explicit main input (e.g. Blend's
        // background), otherwise mark the first image rather than a parameter
        let primary = definition
            .and_then(|def| def.primary_input)
            .and_then(|id| inputs.iter().position(|port| port.id == id))
            .or_else(|| inputs.iter().position(|port| port.kind != PortKind::Value));
        Self {
            title: super::node_style::node_label(node),
            description,
            def: definition.map_or_else(|| Cow::Owned(node.def.clone()), |def| Cow::Borrowed(def.id)),
            inputs: inputs.into_boxed_slice(),
            outputs: outputs.into_boxed_slice(),
            output_slots,
            primary,
            dot: node.def == "dot",
            disabled: node.disabled,
        }
    }
}

/// The authored rows, ports and connections shared by successive frames of the material canvas.
pub(super) struct CanvasTopology {
    document: u64,
    revision: u64,
    library: u64,
    language: craft_i18n::Lang,
    graph: Weak<GraphData>,
    condition_preview: Option<(u64, bool)>,
    pub thumbnail_graph: egui::Id,
    pub ids: Vec<NodeId>,
    pub rows: HashMap<NodeId, usize>,
    pub cards: Vec<MaterialCard>,
    pub wires: Vec<Wire>,
    pub refs: Vec<WireRef>,
}

impl CanvasTopology {
    pub fn matches(&self, app: &MaterialCraftApp, graph: &Graph) -> bool {
        let session = &app.session;
        self.document == session.document_id
            && self.revision == session.revision()
            && self.library == session.library_generation()
            && self.language == crate::i18n::lang()
            && self.graph.ptr_eq(&graph.weak_snapshot())
            && self.condition_preview.is_none_or(|state| state == (session.preview_generation(), crate::cook::preview_ready(app)))
    }

    pub fn new(app: &MaterialCraftApp, graph: &Graph) -> Self {
        let session = &app.session;
        let index = GraphIndex::new(graph);
        let mut topology = Self {
            document: session.document_id,
            revision: session.revision(),
            library: session.library_generation(),
            language: crate::i18n::lang(),
            graph: graph.weak_snapshot(),
            condition_preview: None,
            thumbnail_graph: egui::Id::unique((app.thumbs.node_epoch, crate::native_dialogs::GraphRef::active(app))),
            ids: Vec::with_capacity(graph.nodes.len()),
            rows: HashMap::with_capacity(graph.nodes.len()),
            cards: Vec::with_capacity(graph.nodes.len()),
            wires: Vec::with_capacity(graph.connections.len()),
            refs: Vec::with_capacity(graph.connections.len()),
        };
        for node in &graph.nodes {
            let (mut inputs, mut outputs) = ports_with_connections(&session.pkg, node, index.incoming(node.id).iter().copied());
            let slots = if node.def == "graph_instance" { topology.instance_ports(app, node, &index, &mut inputs, &mut outputs) } else { None };
            topology.rows.entry(node.id).or_insert(topology.ids.len());
            topology.ids.push(node.id);
            topology.cards.push(MaterialCard::new(node, inputs, outputs, slots));
        }

        for connection in &graph.connections {
            let (Some(&from), Some(&to)) = (topology.rows.get(&connection.from), topology.rows.get(&connection.to)) else { continue };
            let source_card = &topology.cards[from];
            let Some(out) = source_card.outputs.iter().position(|port| port.id == connection.from_port) else { continue };
            let Some(input) = topology.cards[to].inputs.iter().position(|port| port.id == connection.to_port) else { continue };

            let reference = (connection.to, connection.to_port.clone());
            let source = PortRef::new(GraphNodeId::new(from as u32), source_card.inputs.len() + out);
            let target = PortRef::new(GraphNodeId::new(to as u32), input);
            topology.wires.push(Wire::new(wire_id(&reference), source, target));
            topology.refs.push(reference);
        }
        topology
    }

    /// Filter the card only. Keep both ends of existing wires available for inspection and disconnection.
    fn instance_ports(
        &mut self,
        app: &MaterialCraftApp,
        node: &Node,
        index: &GraphIndex<'_>,
        inputs: &mut Vec<Port>,
        outputs: &mut Vec<Port>,
    ) -> Option<Box<[usize]>> {
        let (_, source) = app.session.pkg.instance_graph(node)?;
        let values = GraphVisibility::new(source);
        values.filter_instance_ports(node, index, inputs, outputs, |port| {
            if !node.functions.is_empty() || !node.bindings.is_empty() || !index.incoming(node.id).is_empty() {
                self.condition_preview = Some((app.session.preview_generation(), crate::cook::preview_ready(app)));
            }
            crate::properties::instance_port_visible(app, node, &values, port)
        })
    }
}

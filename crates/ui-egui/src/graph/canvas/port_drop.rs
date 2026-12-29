//! Resolve overlapping sockets and connectors outside the row with the same hit test as hover.

use craft_behavior::CanvasView;
use craft_ui::contract::CollectionEvent;
use craft_ui::graph::{NodeEvent, NodeGraphResponse, NodeId, NodeKind, PortDirection, PortRef, WireDrag};
use egui::Rect;

#[derive(Clone, Copy)]
pub(crate) enum PortDrop {
    Native,
    Refused,
    Matched { source: PortRef, target: PortRef, reverse: bool },
}

impl PortDrop {
    pub(crate) fn at_release(
        ctx: &egui::Context,
        response: &NodeGraphResponse<()>,
        view: &CanvasView,
        cards: &[Rect],
        kinds: &[&dyn NodeKind<()>],
        radius: f32,
    ) -> Self {
        for event in &response.collection.events {
            let CollectionEvent::Item(_, event) = event else { continue };
            let (from, pointer) = match event {
                NodeEvent::WireEnded { from, loose: Some(at), op: None, refused: None, .. } => (*from, super::to_screen(view, *at)),
                // Craft may have accepted another row under the same pointer. Only override
                // its choice when we can identify the release and which endpoint was dragged.
                NodeEvent::Wired { from, to, .. } => {
                    let Some((wire, at)) = craft_ui::runtime::drag::dragging::<WireDrag>(ctx) else { continue };
                    if wire.from != *from && wire.from != *to {
                        continue;
                    }
                    (wire.from, at)
                }
                _ => continue,
            };
            if !view.rect.contains(pointer) {
                continue;
            }
            let Some(source) = kinds.get(from.node.0 as usize) else { continue };
            let direction = source.port_direction(from.port);
            let Some((row, port, _)) = super::PortHover::socket(view, cards, kinds, pointer, radius) else { continue };
            let to = PortRef::new(NodeId::new(row as u32), port);
            if from.node == to.node || kinds[row].port_direction(port) == direction {
                return Self::Refused;
            }
            return Self::Matched { source: from, target: to, reverse: direction == PortDirection::Input };
        }
        Self::Native
    }

    /// Use the regular connection command for either end of a reverse drag as well.
    pub(crate) fn resolve(self, event: &NodeEvent<()>) -> Option<(PortRef, PortRef, Option<u64>)> {
        match (self, event) {
            (Self::Native, NodeEvent::Wired { from, to, detached, .. }) => Some((*from, *to, *detached)),
            (Self::Matched { source, target, reverse }, NodeEvent::Wired { detached, .. } | NodeEvent::WireEnded { op: None, detached, .. }) => {
                Some(if reverse { (target, source, *detached) } else { (source, target, *detached) })
            }
            _ => None,
        }
    }
}

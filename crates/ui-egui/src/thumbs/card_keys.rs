use materialcraft_engine::Session;
use materialcraft_engine::core::{Graph, GraphData, NodeId};
use std::collections::{HashMap, HashSet};
use std::sync::Weak;

/// Thumbnail identities registered for one graph in an open document.
#[derive(Default)]
pub(super) struct CardKeys {
    snapshot: Weak<GraphData>,
    keys: HashMap<NodeId, egui::Id>,
    #[cfg(test)]
    pub(super) node_visits: usize,
}

impl CardKeys {
    pub(super) fn key(&mut self, session: &Session, id: NodeId, create: impl FnOnce() -> egui::Id) -> egui::Id {
        *self.keys.entry(id).or_insert_with(|| {
            // A new key must be checked if undo returns to a snapshot from before the insertion
            self.snapshot = session.graph().map(Graph::weak_snapshot).unwrap_or_default();
            create()
        })
    }

    /// The caller has already checked the document, graph index and path.
    pub(super) fn retain_live(&mut self, graph: &Graph) -> bool {
        let snapshot = graph.weak_snapshot();
        if !self.snapshot.ptr_eq(&snapshot) {
            // Only registered cards can go missing, even in a graph with many offscreen nodes
            let mut missing: HashSet<_> = self.keys.keys().copied().collect();
            for node in &graph.nodes {
                #[cfg(test)]
                {
                    self.node_visits += 1;
                }

                missing.remove(&node.id);
                if missing.is_empty() {
                    break;
                }
            }

            for id in missing {
                self.keys.remove(&id);
            }
            self.snapshot = snapshot;
        }

        !self.keys.is_empty()
    }
}

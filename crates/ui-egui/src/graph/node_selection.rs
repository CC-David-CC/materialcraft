use craft_behavior::{Selection, SelectionModel as _};
use craft_ui::{
    contract::CollectionEvent,
    graph::{NodeEvent, NodeId as Row},
};
use materialcraft_engine::core::NodeId;

/// A custom marquee supersedes the widget's events, even if it was cancelled.
pub(crate) fn marquee(swept: Option<&(Vec<NodeId>, Selection<u64>)>, current: impl Iterator<Item = NodeId>) -> Option<bool> {
    swept.map(|(nodes, _)| !nodes.is_empty() && nodes.iter().copied().ne(current))
}

/// A deliberate re-pick takes ownership even when the selected IDs stay the same.
pub(crate) fn inspect_pick(app: &mut crate::MaterialCraftApp, events: &[CollectionEvent<Row, NodeEvent<()>>], before: &Selection<Row>, marquee: Option<bool>) {
    if let Some(picked) = marquee {
        app.replace_inspection(picked);
        return;
    }
    let mut after = None;
    for event in events {
        match event {
            CollectionEvent::Picked { .. } => return app.replace_inspection(true),
            CollectionEvent::Selection { change, .. } => after.get_or_insert_with(|| before.clone()).apply(change.clone()),
            _ => {}
        }
    }
    if let Some(after) = after {
        app.replace_inspection(!after.items.is_empty() && after.items != before.items);
    }
}

/// The node the Properties panel shows: the one already shown while it stays selected, otherwise the first selected.
/// Adding nodes to a selection keeps the panel on the node picked first; with nothing selected the last one stays.
pub(crate) fn inspected<T: Copy + PartialEq>(selection: &[T], previous: Option<T>) -> Option<T> {
    previous.filter(|shown| selection.contains(shown)).or_else(|| selection.first().copied()).or(previous)
}

#[cfg(test)]
mod tests {
    use super::inspected;

    #[test]
    fn the_first_selected_node_stays_inspected() {
        // Adding to a selection keeps the node picked first
        assert_eq!(inspected(&[1, 2], Some(1)), Some(1));

        // Picking another node alone moves the panel to it
        assert_eq!(inspected(&[2], Some(1)), Some(2));

        // A sweep that does not hold the shown node shows its first node
        assert_eq!(inspected(&[3, 4], Some(1)), Some(3));

        // Clearing the selection keeps the last node shown
        assert_eq!(inspected(&[], Some(1)), Some(1));
    }
}

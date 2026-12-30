use super::saved_graph_view::SavedGraphView;

pub(crate) enum GraphViewBeforeEdit {
    Navigation(SavedGraphView),
    Structural(SavedGraphView),
}

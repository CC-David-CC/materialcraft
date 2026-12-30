use materialcraft_engine::{
    AnnotationSelection, AnnotationTarget,
    core::{Comment, Frame, Graph, Pin},
};

pub(super) enum AnnotationItem<'a> {
    Frame(&'a Frame),
    Comment(&'a Comment),
    Pin(&'a Pin),
}

pub(super) fn item<'a>(graph: &'a Graph, canvas: &AnnotationTarget, selection: AnnotationSelection) -> Option<AnnotationItem<'a>> {
    let containers = |items: &'a materialcraft_engine::core::CanvasAnnotations| (&items.frames, &items.comments, &items.pins);
    let (frames, comments, pins) = match canvas {
        AnnotationTarget::Graph => (&graph.frames, &graph.comments, &graph.pins),
        AnnotationTarget::Function { target } => containers(&target.in_graph(graph).ok()?.annotations),
        AnnotationTarget::Pattern { owner } => containers(&crate::properties::pattern_graph(graph, *owner)?.annotations),
    };

    match selection {
        AnnotationSelection::Frame(id) => frames.iter().find(|frame| frame.id == id).map(AnnotationItem::Frame),
        AnnotationSelection::Comment(id) => comments.iter().find(|comment| comment.id == id).map(AnnotationItem::Comment),
        AnnotationSelection::Pin(id) => pins.iter().find(|pin| pin.id == id).map(AnnotationItem::Pin),
    }
}

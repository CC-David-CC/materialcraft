use super::{Action, Handle};
use craft_ui::graph::{AnnotationKey, AnnotationRect};
use egui::{Pos2, Rect};

pub(in crate::graph::graph_view) struct FrameDrag {
    pub(super) id: u64,
    pub(super) action: Action,
    pub(super) original: Rect,
    pub(super) origin: Pos2,
    pub(super) released: bool,
    pub(super) sweep: Option<Rect>,
}

impl FrameDrag {
    /// Only the title, strip and edges take precedence. An empty interior must not
    /// obscure a handle on a larger frame underneath it.
    pub(super) fn hit(parts: &[AnnotationRect], title: Option<u64>, at: Pos2, target: f32) -> Option<Self> {
        let reach = target * 0.5;
        let mut body = None;
        for part in parts.iter().rev() {
            let rect = part.screen;
            let AnnotationKey::Backdrop(id) = part.key else {
                if rect.contains(at) {
                    return None;
                }

                continue;
            };

            let action = if title == Some(id) && at.y < rect.top() {
                Action::Move
            } else if !rect.expand(reach).contains(at) {
                continue;
            } else if let Some(handle) = Handle::at(rect, at, reach) {
                Action::Resize(handle)
            } else if at.y - rect.top() <= reach + target {
                // Keep the drag strip accessible when the title is hidden
                Action::Move
            } else {
                Action::Sweep
            };

            let drag = Self { id, action, original: part.graph, origin: at, released: false, sweep: None };
            if !drag.sweeps() {
                return Some(drag);
            }

            body = Some(drag);
        }

        body
    }

    pub(in crate::graph::graph_view) fn sweeps(&self) -> bool {
        matches!(self.action, Action::Sweep)
    }
}

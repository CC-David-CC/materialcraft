use super::{NodePalette, graph_destination::GraphDestination};
use crate::function::FunctionTarget;
use craft_theme::Rgba;
use craft_ui::style::{StyleCx, rgba_color};
use materialcraft_engine::{GraphTarget, Session, core::NodeId};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct GraphHeaderSegment {
    pub(super) graph: GraphTarget,
    pub(super) editor: GraphDestination,
    pub(super) instance: Option<NodeId>,
}

impl GraphHeaderSegment {
    /// The action in the preceding editor that leads to this segment.
    pub(super) fn entry(&self) -> GraphDestination {
        self.instance.map_or_else(|| self.editor.clone(), GraphDestination::Reference)
    }

    pub(super) fn label(&self, session: &Session) -> Option<String> {
        let package = self.graph.package(session).ok()?;
        Some(self.editor.label(package, package.graph(self.graph.graph).ok()?))
    }

    pub(super) fn reachable(&self, parent: &Self, session: &Session) -> bool {
        let Ok(package) = parent.graph.package(session) else { return false };
        let Ok(graph) = package.graph(parent.graph.graph) else { return false };
        if let Some(id) = self.instance {
            let Some((file, index)) = parent.editor.reference(id, package, graph) else { return false };
            return index == self.graph.graph
                && self.graph.get(session).is_ok()
                && if file.is_empty() {
                    parent.graph.document == self.graph.document
                } else {
                    session.open_packages().iter().any(|(doc, _, path, _)| *doc == self.graph.document && *path == Some(file))
                };
        }

        self.graph == parent.graph && self.editor.exists(graph)
    }

    pub(super) fn outline(&self, rect: egui::Rect, parent: Option<&Self>, session: &Session, cx: &StyleCx<'_>) -> egui::Shape {
        let contrast = |tone| craft_theme::ensure_contrast(tone, cx.tokens.color.surface.chrome, craft_theme::non_text_contrast_min(cx.contrast()));
        let stroke = |width, color, kind| egui::Shape::rect_stroke(rect, egui::CornerRadius::ZERO, egui::Stroke::new(width, rgba_color(color)), kind);
        if matches!(
            &self.editor,
            GraphDestination::GraphBase(_)
                | GraphDestination::Function { target: FunctionTarget::Base(_) | FunctionTarget::Dynamic(_) | FunctionTarget::Pattern { .. }, .. }
        ) {
            let white = stroke(cx.tokens.stroke.medium, Rgba::WHITE, egui::StrokeKind::Inside);
            let edge = contrast(Rgba::WHITE);

            // Keep the white outline visible against light toolbar surfaces
            return if edge == Rgba::WHITE { white } else { egui::Shape::Vec(vec![stroke(cx.tokens.stroke.thin, edge, egui::StrokeKind::Outside), white]) };
        }

        let owner = parent.and_then(|parent| self.entry().owner_type(&parent.editor, parent.graph.get(session).ok()?));
        let tone = match owner {
            Some(node) => NodePalette::from_style(cx).tone(node),
            None if self.graph.get(session).is_ok_and(|graph| graph.function.is_some()) => Rgba::WHITE,
            None => cx.tokens.color.line.button_edge,
        };
        stroke(cx.tokens.stroke.medium, contrast(tone), egui::StrokeKind::Inside)
    }
}

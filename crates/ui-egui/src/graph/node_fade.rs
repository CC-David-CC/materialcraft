//! Fades the nodes a search does not match, with their captions and their links. The framework's node graph paints a
//! node whole and takes no opacity for one, so the fade lowers the opacity of the shapes the graph painted this pass.

use craft_ui::graph::{NodeKind, PortRef, Wire};
use egui::{Color32, LayerId, Pos2, Rect, Shape, Ui, Vec2};
use std::{collections::HashMap, sync::Arc};

/// Fade the cards and wires painted by one canvas pass, using this editor's card order and port geometry.
pub(crate) fn fade_unmatched(
    ui: &Ui,
    origin: Vec2,
    matches: Option<&std::collections::HashSet<materialcraft_engine::core::NodeId>>,
    ids: impl Iterator<Item = materialcraft_engine::core::NodeId>,
    rects: &[Rect],
    kinds: &[&dyn NodeKind<()>],
    wires: &[Wire],
) {
    let Some(matches) = matches else { return };
    let faded: Vec<_> = ids.map(|id| !matches.contains(&id)).collect();
    if faded.iter().any(|node| *node) {
        let port = |port: PortRef| {
            let row = port.node.0 as usize;
            let rect = rects.get(row)?;
            Some(rect.min + kinds.get(row)?.port_offset(port.port, rect.size()))
        };
        NodeFade::new(rects, &faded, wires, port, origin).apply(ui);
    }
}

/// What a faded node keeps of its colours, and what its links keep.
const NODE_OPACITY: f32 = 0.45;
const LINK_OPACITY: f32 = 0.2;
/// How far a node's own shapes reach past its card: its ports and its edge, in graph units.
const REACH: f32 = 12.0;

// Allow for rounding of the painted card, wire endpoints and centred text in layer coordinates
const CARD_TOLERANCE: f32 = 0.5;
const LINK_TOLERANCE: f32 = 1.0;
const CAPTION_TOLERANCE: f32 = 2.0;

/// The nodes of one pass: their cards in the graph layer's space, and which of them fade.
struct NodeFade<'a> {
    cards: Vec<Rect>,
    faded: &'a [bool],
    /// The node of each card, by its rounded top left corner; several nodes may share one
    at: HashMap<[i64; 2], Vec<usize>>,
    /// The ends of the links that touch a faded node
    links: HashMap<[i64; 2], Vec<Pos2>>,
    /// The node whose shapes are being read: a node's card comes first, then what lies on it
    current: Option<usize>,
}

fn cell(at: Pos2) -> [i64; 2] {
    [at.x.round() as i64, at.y.round() as i64]
}

/// The cells `at` may have been filed under, whichever way a half was rounded.
fn near(at: Pos2) -> impl Iterator<Item = [i64; 2]> {
    let [x, y] = cell(at);
    (-1..=1).flat_map(move |dx| (-1..=1).map(move |dy| [x.saturating_add(dx), y.saturating_add(dy)]))
}

impl<'a> NodeFade<'a> {
    /// The fade of the nodes at `positions` (graph units) that `faded` marks, and of the `wires` on them, whose ends
    /// `port` gives; `origin` is the graph's top left in its layer.
    fn new(positions: &[Rect], faded: &'a [bool], wires: &[Wire], port: impl Fn(PortRef) -> Option<Pos2>, origin: Vec2) -> Self {
        let cards: Vec<Rect> = positions.iter().map(|rect| rect.translate(origin)).collect();
        let mut at: HashMap<[i64; 2], Vec<usize>> = HashMap::new();
        for (node, card) in cards.iter().enumerate() {
            at.entry(cell(card.min)).or_default().push(node);
        }

        let mut links: HashMap<[i64; 2], Vec<Pos2>> = HashMap::new();
        let fades = |node: craft_ui::graph::NodeId| faded.get(node.0 as usize).copied().unwrap_or(false);
        for wire in wires.iter().filter(|wire| fades(wire.from.node) || fades(wire.to.node)) {
            if let (Some(from), Some(to)) = (port(wire.from), port(wire.to)) {
                links.entry(cell(from + origin)).or_default().push(to + origin);
            }
        }

        Self { cards, faded, at, links, current: None }
    }

    /// Fades what the graph painted in the layers it shows in, which lie in `ui`'s.
    fn apply(mut self, ui: &Ui) {
        let ctx = ui.ctx();
        let layers: Vec<LayerId> = ctx.memory(|memory| memory.areas().child_layers(ui.layer_id()).collect());
        ctx.graphics_mut(|graphics| {
            for layer in layers {
                let Some(list) = graphics.get_mut(layer) else { continue };
                self.current = None;
                for index in 0..list.next_idx().0 {
                    list.mutate_shape(egui::layers::ShapeIdx(index), |clipped| self.shape(&mut clipped.shape));
                }
            }
        });
    }

    fn shape(&mut self, shape: &mut Shape) {
        match shape {
            Shape::Vec(shapes) => shapes.iter_mut().for_each(|shape| self.shape(shape)),

            // A chunk is shared with the pass it was recorded in, which keeps its own colours
            Shape::PaintChunk(shapes) => {
                for clipped in Arc::make_mut(shapes) {
                    self.shape(&mut clipped.shape);
                }
            }
            leaf => {
                if let Some(opacity) = self.opacity(leaf) {
                    egui::epaint::shape_transform::adjust_colors(leaf, move |color: &mut Color32| *color = color.gamma_multiply(opacity));
                }
            }
        }
    }

    /// The opacity `shape` takes when it belongs to a faded node or link.
    fn opacity(&mut self, shape: &Shape) -> Option<f32> {
        if let Shape::Path(path) = shape
            && let (Some(first), Some(last)) = (path.points.first(), path.points.last())
            && near(*first).filter_map(|cell| self.links.get(&cell)).flatten().any(|end| end.distance(*last) < LINK_TOLERANCE)
        {
            return Some(LINK_OPACITY);
        }

        if let Some(node) = self.card(shape) {
            self.current = Some(node);
        }

        let bounds = shape.visual_bounding_rect();
        if !bounds.is_finite() {
            return None;
        }

        let owner = self.current.filter(|node| self.cards.get(*node).is_some_and(|card| card.expand(REACH).contains_rect(bounds)));

        // The captions follow all the cards, each under its own
        owner.or_else(|| self.caption(shape, bounds)).and_then(|node| self.faded.get(node)).is_some_and(|faded| *faded).then_some(NODE_OPACITY)
    }

    /// The node `shape` is the card, or the circle of a Dot, of.
    fn card(&self, shape: &Shape) -> Option<usize> {
        let rect = match shape {
            Shape::Rect(rect) => rect.rect,
            Shape::Circle(circle) => Rect::from_center_size(circle.center, Vec2::splat(circle.radius * 2.0)),
            _ => return None,
        };

        near(rect.min)
            .filter_map(|cell| self.at.get(&cell))
            .flatten()
            .copied()
            .find(|node| self.cards.get(*node).is_some_and(|card| card.min.distance(rect.min) < CARD_TOLERANCE && card.max.distance(rect.max) < CARD_TOLERANCE))
    }

    /// The node whose caption `shape` is: text centred right under the card.
    fn caption(&self, shape: &Shape, bounds: Rect) -> Option<usize> {
        if !matches!(shape, Shape::Text(_)) {
            return None;
        }

        self.cards.iter().position(|card| {
            (card.center().x - bounds.center().x).abs() < CAPTION_TOLERANCE
                && (card.bottom()..=card.bottom() + super::node_kind::FOOTER_HEIGHT).contains(&bounds.center().y)
        })
    }
}

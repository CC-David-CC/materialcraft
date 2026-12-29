//! A passive, canvas-clipped highlight over the cards. Craft's graph keeps all hit testing,
//! accessibility, selection, drag targets and wire routing.

use super::super::{
    node_colors::NodeColors,
    node_kind::{DOT_PORT_OFFSET, InputMark, MaterialKind, port_radius, title_size},
};
use craft_behavior::CanvasView;
use craft_ui::graph::{NodeKind, NodeShape, PortDirection, PortSide, WireDrag};
use craft_ui::runtime::env::Env;
use craft_ui::style::{DataColor, StyleCx, rgba_color};
use egui::{FontFamily, FontId, Painter, Pos2, Rect, Stroke, Ui, Vec2, vec2};
use materialcraft_engine::nodes::PortKind;

#[derive(Default)]
pub(crate) struct PortHover {
    direct: Option<(usize, usize, PortLabel)>,
    others: Vec<PortLabel>,
    zoom: Option<f32>,
}

struct PortLabel {
    center: Pos2,
    label_y: f32,
    side: PortSide,
    tone: DataColor,
    label: String,
    mark: InputMark,
    dot: bool,
    text_size: f32,
    direct_port: Option<PortDirection>,
    radius: f32,
}

impl PortHover {
    pub(crate) fn at_pointer(ui: &Ui, view: &CanvasView, cards: &[Rect], kinds: &[&dyn NodeKind<()>], material: &[MaterialKind]) -> Self {
        Self { direct: Self::nearest(ui, view, cards, kinds, material), others: Vec::new(), zoom: Some(view.zoom as f32) }
    }

    /// A connector belongs to its card even where the circle extends past the edge.
    pub(crate) fn over(&self, row: usize, pointer_over: bool) -> bool {
        self.direct.as_ref().map_or(pointer_over, |(owner, ..)| *owner == row)
    }

    /// Hover and loose wire drops use the same socket. In a tie the last painted card wins.
    pub(super) fn socket(view: &CanvasView, cards: &[Rect], kinds: &[&dyn NodeKind<()>], pointer: Pos2, reach: f32) -> Option<(usize, usize, Pos2)> {
        let at = view.to_doc(pointer);
        let at = egui::pos2(at.x as f32, at.y as f32);
        let radius = reach * view.zoom as f32;
        // Screen distances stay finite even when fitting a graph spans almost the whole f32 range.
        let mut closest = radius * radius;
        let mut hovered = None;
        for (row, (rect, kind)) in cards.iter().zip(kinds).enumerate() {
            if !rect.expand(reach + DOT_PORT_OFFSET).contains(at) {
                continue;
            }
            // The centre of a routing dot is its move handle, separate from the two endpoints.
            if kind.shape() == NodeShape::Dot && rect.center().distance(at) < rect.width() * 0.5 {
                continue;
            }
            for index in 0..kind.port_count() {
                let pos = super::to_screen(view, rect.min + kind.port_offset(index, rect.size()));
                let distance = pos.distance_sq(pointer);
                if distance <= closest {
                    closest = distance;
                    hovered = Some((row, index, pos));
                }
            }
        }
        hovered
    }

    fn nearest(ui: &Ui, view: &CanvasView, cards: &[Rect], kinds: &[&dyn NodeKind<()>], material: &[MaterialKind]) -> Option<(usize, usize, PortLabel)> {
        let pointer = ui.ctx().pointer_hover_pos().filter(|point| view.rect.contains(*point))?;
        if ui.ctx().layer_id_at(pointer).is_some_and(|layer| layer.order > ui.layer_id().order) {
            return None;
        }
        let zoom = view.zoom as f32;
        let env = Env::of(ui);
        let cx = StyleCx::of_env(ui.ctx(), &env);
        let reach = port_radius(&cx);
        let (row, index, pos) = Self::socket(view, cards, kinds, pointer, reach)?;
        let kind = kinds[row];
        let mark = material.get(row).map_or_else(InputMark::default, |node| node.input_mark(index));
        let dot = kind.shape() == NodeShape::Dot;
        let label = if dot { String::new() } else { kind.port_name(index) };
        let text_size = title_size(&cx, zoom, !material.is_empty()) * zoom;
        let label = PortLabel {
            center: pos,
            label_y: pos.y,
            side: kind.port_side(index),
            tone: kind.port_tone(index, &cx)?,
            label,
            mark,
            dot,
            text_size,
            radius: reach * zoom,
            direct_port: Some(kind.port_direction(index)),
        };
        Some((row, index, label))
    }

    /// The card and the hovered socket share label metrics and position. Only the active
    /// socket gets a plate and its contrasting ink. Neither form takes pointer input.
    pub(crate) fn card(&mut self, view: &CanvasView, rect: Rect, kind: &dyn NodeKind<()>, cx: &StyleCx<'_>, material: bool) {
        if kind.shape() == NodeShape::Dot {
            return;
        }
        let zoom = view.zoom as f32;
        let radius = port_radius(cx) * zoom;
        let text_size = title_size(cx, zoom, material) * zoom;
        // Once the header reaches its minimum readable size, keep adjacent names
        // clear of one another even as the card continues to shrink.
        let middle = super::to_screen(view, rect.center()).y;
        let mut pitch = [f32::INFINITY; 2];
        let mut last = [None; 2];
        for index in 0..kind.port_count() {
            let side = match kind.port_side(index) {
                PortSide::Left => 0,
                PortSide::Right => 1,
                _ => continue,
            };
            let y = kind.port_offset(index, rect.size()).y * zoom;
            if let Some(previous) = last[side].replace(y) {
                pitch[side] = pitch[side].min((y - previous).abs());
            }
        }
        let spacing = pitch.map(|gap| ((text_size * 1.5 + cx.tokens.stroke.thin) / gap.max(f32::EPSILON)).max(1.0));
        self.others = (0..kind.port_count())
            .filter_map(|index| {
                let center = super::to_screen(view, rect.min + kind.port_offset(index, rect.size()));
                let scale = match kind.port_side(index) {
                    PortSide::Left => spacing[0],
                    PortSide::Right => spacing[1],
                    _ => 1.0,
                };
                let label_y = if scale > 1.0 { middle + (center.y - middle) * scale } else { center.y };
                if let Some((_, active, label)) = &mut self.direct
                    && *active == index
                {
                    label.label_y = label_y;
                    return None;
                }
                Some(PortLabel {
                    center,
                    label_y,
                    side: kind.port_side(index),
                    tone: kind.port_tone(index, cx)?,
                    label: kind.port_name(index),
                    mark: InputMark::default(),
                    dot: false,
                    text_size,
                    radius,
                    direct_port: None,
                })
            })
            .collect();
    }

    pub(crate) fn paint(self, ui: &Ui, canvas: Rect) {
        // Read the actual wire drag after the graph has handled the press. Exports have no hover view
        let drag = self.zoom.filter(|_| ui.input(|input| input.pointer.primary_down())).and_then(|zoom| {
            let (wire, at) = craft_ui::runtime::drag::dragging::<WireDrag>(ui.ctx())?;
            canvas.contains(at).then_some((wire, at, zoom))
        });
        if self.direct.is_none() && self.others.is_empty() && drag.is_none() {
            return;
        }

        // Bring one clipped layer above all the graph's card, annotation and wire layers.
        // Reuse it for all labels and draw the directly hovered pin last.
        let layer = egui::LayerId::new(ui.layer_id().order, ui.scope_id().with("hovered-port"));
        ui.ctx().set_sublayer(ui.layer_id(), layer);
        ui.ctx().move_to_top(layer);
        let painter = ui.ctx().layer_painter(layer).with_clip_rect(canvas.intersect(ui.clip_rect()));
        let env = Env::of(ui);
        let cx = StyleCx::of_env(ui.ctx(), &env);
        for label in self.others {
            label.paint(&painter, &cx);
        }

        if let Some((wire, at, zoom)) = drag {
            let snapped = self.direct.as_ref().is_some_and(|(row, _, active)| {
                wire.from.node.0 as usize != *row
                    && active.direct_port.is_some_and(|direction| direction == PortDirection::Any || direction != wire.from_direction)
            });
            if !snapped {
                // Keep the free end visible at overview zoom without enlarging any node sockets
                let accent = rgba_color(cx.tokens.color.accent.fill);
                let rim = Stroke::new(cx.tokens.stroke.thin, cx.ink_on(DataColor::new(accent)).egui());
                let radius = (port_radius(&cx) * zoom).max(cx.tokens.stroke.medium);
                painter.circle(at, radius, accent, rim);
            }
        }
        if let Some((_, _, active)) = self.direct {
            active.paint(&painter, &cx);
        }
    }
}

impl PortLabel {
    fn paint(self, painter: &Painter, cx: &StyleCx<'_>) {
        let colors = NodeColors::for_ports(cx);
        let fill = rgba_color(colors.hover_outline());
        let ink = if self.direct_port.is_some() { cx.ink_on(DataColor::new(fill)).egui() } else { rgba_color(cx.tokens.color.text.muted) };
        let radius = self.radius;
        let inner = radius * 0.75;
        if self.dot {
            painter.circle_filled(self.center, radius, fill);
            if self.mark.primary {
                painter.circle_filled(self.center, radius * 0.25, rgba_color(colors.port_primary));
            }
            return;
        }
        let mut plate = Rect::from_center_size(self.center, Vec2::splat(2.0 * radius));
        let label = if self.label.is_empty() {
            None
        } else {
            let font = FontId::new(self.text_size, FontFamily::Name(craft_ui::fonts::SEMIBOLD.into()));
            let galley = painter.layout_no_wrap(self.label, font, ink);
            let size = galley.size();
            let pad = vec2(radius, cx.tokens.stroke.thin);
            let gap = vec2(radius * 2.0, radius * 1.5);
            let offset = gap + size * 0.5;
            let center = egui::pos2(self.center.x, self.label_y)
                + match self.side {
                    PortSide::Left => vec2(-offset.x, 0.0),
                    PortSide::Top => vec2(0.0, -offset.y),
                    PortSide::Bottom => vec2(0.0, offset.y),
                    _ => vec2(offset.x, 0.0),
                };
            let text = Rect::from_center_size(center, size);
            let bounds = text.expand2(pad);
            // A displaced label must not cover its siblings or move the socket highlight.
            if self.direct_port.is_some() && self.label_y != self.center.y {
                painter.circle_filled(self.center, radius, fill);
                plate = bounds;
            } else {
                plate = plate.union(bounds);
            }
            Some((text.min, galley))
        };
        if self.direct_port.is_some() {
            painter.rect_filled(plate, radius, fill);
            painter.circle_filled(self.center, inner, self.tone.0);
            if self.mark.split {
                painter.add(egui::Shape::convex_polygon(InputMark::half(self.center, inner), rgba_color(colors.port(PortKind::Color)), egui::Stroke::NONE));
            }
            if self.mark.primary {
                painter.circle_filled(self.center, radius * 0.25, rgba_color(colors.port_primary));
            }
        }
        if let Some((at, galley)) = label {
            painter.galley(at, galley, ink);
        }
    }
}

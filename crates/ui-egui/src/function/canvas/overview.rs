//! Retain the paint of quiet Function cards at a fixed zoom level.
//! Craft still owns the entire topology, wires and selection. Rows near the
//! pointer, the lead and any selected rows always use their normal controls.

use craft_behavior::{CanvasView, SpatialLayout};
use egui::epaint::{ClippedShape, Primitive, TessellationOptions};
use egui::{Context, LayerId, Rect, Shape, Ui, Vec2};
use std::sync::Arc;

// Below a screenful of small cards a second representation costs more than it saves.
const MIN_CARDS: usize = 128;
const LIVE_MARGIN: f32 = 20.0;
const CACHE_LIMIT: usize = 32 * 1024 * 1024;

#[derive(PartialEq)]
struct Style {
    tokens: u64,
    language: &'static str,
    pixels: f32,
    atlas: (u64, [usize; 2]),
    options: TessellationOptions,
    clip: Rect,
    parent: LayerId,
    accessible: bool,
}

struct Card {
    rect: Rect,
    live: bool,
    paint: Arc<[ClippedShape]>,
}

pub(crate) struct Overview {
    view: CanvasView,
    style: Style,
    layer: Option<LayerId>,
    cards: Vec<Option<Card>>,
    bytes: usize,
    asleep: Vec<bool>,
    extent_rows: [usize; 4],
}

pub(super) struct Pass<'a> {
    cache: &'a mut Overview,
    pub(super) layout: Option<SpatialLayout>,
    translation: Vec2,
    replay: Vec<usize>,
    live: Vec<(usize, usize, bool)>,
}

impl Overview {
    /// Craft resolves hover against the previous pass. A jump can cross the
    /// live margin in one event. Recover the topmost card under the pointer
    /// until its native row is present in the hit list again.
    pub(super) fn waking_row(&mut self, ui: &Ui, rects: &[Rect]) -> Option<usize> {
        let pointer = ui.ctx().pointer_hover_pos().filter(|point| self.view.rect.contains(*point));
        let row = pointer.and_then(|point| {
            if ui.ctx().layer_id_at(point).is_some_and(|layer| layer.order > ui.layer_id().order) {
                return None;
            }
            let at = super::to_graph(&self.view, point);
            rects.iter().rposition(|rect| rect.contains(at)).filter(|&row| self.asleep.get(row).copied().unwrap_or(false))
        });
        self.asleep.fill(false);
        row
    }

    pub(super) fn begin<'a>(
        slot: &'a mut Option<Self>,
        ui: &Ui,
        view: CanvasView,
        tokens: u64,
        rects: &[Rect],
        selected: impl Fn(usize) -> bool,
    ) -> Option<Pass<'a>> {
        let ctx = ui.ctx();
        if rects.len() < MIN_CARDS || ctx.viewport_id() != egui::ViewportId::ROOT || !ui.is_visible() || !ui.is_enabled() {
            *slot = None;
            return None;
        }
        // Craft routes keyboard navigation before egui hands the remaining
        // events to the canvas. Arrow keys need every spatial neighbor.
        if craft_ui::runtime::keys::pass_events(ctx).iter().any(|(_, event)| matches!(event, egui::Event::Key { .. } | egui::Event::AccessKitActionRequest(_)))
        {
            return None;
        }
        let panning = ctx.input(|input| input.pointer.middle_down());
        if ctx.input(|input| {
            (input.pointer.any_down() && !panning)
                || input.events.iter().any(|event| matches!(event, egui::Event::Key { .. } | egui::Event::PointerButton { .. }))
        }) {
            return None;
        }
        let style = Style {
            tokens,
            language: crate::i18n::current().code,
            pixels: ctx.pixels_per_point(),
            atlas: ctx.fonts(|fonts| (fonts.atlas_generation(), fonts.font_image_size())),
            options: ctx.tessellation_options(|options| *options),
            clip: ui.clip_rect(),
            parent: ui.layer_id(),
            accessible: ctx.with_accesskit_parents(|_| ()).is_some(),
        };
        // At one pixel per point a whole-point pan also preserves glyph
        // rounding. At other densities, redraw at the new subpixel positions.
        // Repaint newly exposed cards and both clipping edges live.
        let mut translation = Vec2::ZERO;
        if panning {
            let old = slot.as_ref()?;
            if style.accessible || style.pixels != 1.0 || old.style != style || old.view.zoom != view.zoom || old.view.rect != view.rect {
                return None;
            }
            let offset = crate::state::graph_transform(&view).offset - crate::state::graph_transform(&old.view).offset;
            if (offset - offset.round()).abs().max_elem() > 0.001 {
                return None;
            }
            translation = offset.round();
        } else if !slot.as_ref().is_some_and(|old| old.view == view && old.style == style) {
            *slot = None;
        }
        if slot.is_none() {
            let visible = Rect::from_two_pos(super::to_graph(&view, view.rect.min), super::to_graph(&view, view.rect.max));
            rects.iter().filter(|rect| visible.intersects(**rect)).nth(MIN_CARDS - 1)?;
        }
        let cache = slot.get_or_insert_with(|| Self {
            view,
            style,
            layer: None,
            asleep: vec![false; rects.len()],
            // Craft derives the scroll fades from the spatial layout bounds.
            // Leave one real row defining each edge even on a fully cached pass.
            extent_rows: {
                let bounds = rects.iter().copied().fold(Rect::NOTHING, Rect::union);
                [Rect::left, Rect::right, Rect::top, Rect::bottom].map(|edge| rects.iter().position(|rect| edge(rect) == edge(&bounds)).unwrap_or_default())
            },
            cards: (0..rects.len()).map(|_| None).collect(),
            bytes: 0,
        });
        let mut replay = Vec::new();
        let mut rows = None;
        if !cache.style.accessible && cache.bytes != 0 {
            let pointer = ctx.pointer_latest_pos().map(|pos| super::to_graph(&view, pos));
            let margin = LIVE_MARGIN / view.zoom as f32;
            let interior = view.rect.intersect(cache.style.clip).shrink(LIVE_MARGIN);
            let safe = interior.intersect(interior.translate(translation));
            for (index, (card, rect)) in cache.cards.iter().zip(rects).enumerate() {
                if translation != Vec2::ZERO && !safe.contains_rect(Rect::from_two_pos(super::to_screen(&view, rect.min), super::to_screen(&view, rect.max))) {
                    continue;
                }
                if card.as_ref().is_some_and(|card| !card.live)
                    && !cache.extent_rows.contains(&index)
                    && !selected(index)
                    && !pointer.is_some_and(|pos| rect.expand(margin).contains(pos))
                {
                    cache.asleep[index] = true;
                    replay.push(index);
                    rows.get_or_insert_with(|| rects.to_vec())[index] = Rect::NOTHING;
                }
            }
        }
        if !replay.is_empty() {
            let plugin = ctx.plugin_or_default::<OverviewInput>();
            let mut input = plugin.lock();
            input.sleeping.extend(replay.iter().map(|&at| {
                let rect = rects[at];
                Rect::from_two_pos(super::to_screen(&view, rect.min), super::to_screen(&view, rect.max)).expand(LIVE_MARGIN).intersect(view.rect)
            }));
        }
        replay.reverse();
        Some(Pass { cache, translation, replay, live: Vec::new(), layout: rows.map(SpatialLayout::new) })
    }
}

impl Pass<'_> {
    /// The row closure runs after the wires and just before the row paints.
    /// Preserve source order, including overlapping cards, by replaying the
    /// skipped run before the next live row, never above the entire layer.
    pub(super) fn row(&mut self, ctx: &Context, index: usize, passive: bool) {
        if self.cache.layer.is_none() {
            let children: Vec<_> = ctx.memory(|memory| memory.areas().child_layers(self.cache.style.parent).collect());
            let camera = crate::state::graph_transform(&self.cache.view);
            let transform = egui::emath::TSTransform::new(self.cache.view.rect.min.to_vec2() * (1.0 - camera.scale) + camera.offset, camera.scale);
            self.cache.layer = children.into_iter().find(|&layer| ctx.layer_transform_to_global(layer) == Some(transform));
        }
        let Some(layer) = self.cache.layer else { return };
        // A card leaving hover may lie outside the live margin on the very next frame
        if let Some(card) = &mut self.cache.cards[index] {
            card.live = !passive;
        }
        self.flush(ctx, index);
        let start = ctx.graphics(|graphics| graphics.get(layer).map_or(0, |list| list.next_idx().0));
        self.live.push((index, start, passive));
    }

    pub(super) fn skipped(&self) -> impl Iterator<Item = (usize, Rect)> + '_ {
        self.replay.iter().filter_map(|&index| self.cache.cards[index].as_ref().map(|card| (index, card.rect)))
    }

    pub(super) fn flush(&mut self, ctx: &Context, before: usize) {
        if self.cache.style.accessible {
            if before == usize::MAX {
                self.replace_paint(ctx);
            }
            return;
        }
        if self.replay.last().is_none_or(|at| *at >= before) {
            return;
        }
        let Some(layer) = self.cache.layer else { return };
        let Some(inverse) = ctx.layer_transform_from_global(layer) else { return };
        let inverse = inverse * egui::emath::TSTransform::from_translation(self.translation);
        ctx.graphics_mut(|graphics| {
            let list = graphics.entry(layer);
            while let Some(&at) = self.replay.last().filter(|at| **at < before) {
                self.replay.pop();
                let Some(card) = &self.cache.cards[at] else { continue };
                // The layer transform is applied at the end of the pass. Cancel
                // it for these meshes, already rounded in screen coordinates.
                let slot = list.add(Rect::EVERYTHING, Shape::PaintChunk(card.paint.clone()));
                list.mutate_shape(slot, |shape| shape.transform_after_tessellation = inverse);
            }
        });
    }

    /// Leave the complete row layout, native names and action routing in
    /// place for Assistive Technology. Replace only the drawing of quiet
    /// cards. Two row starts delimit a card without including any overlays.
    fn replace_paint(&self, ctx: &Context) {
        let Some(layer) = self.cache.layer else { return };
        let Some(inverse) = ctx.layer_transform_from_global(layer) else { return };
        ctx.graphics_mut(|graphics| {
            let Some(list) = graphics.get_mut(layer) else { return };
            for rows in self.live.windows(2) {
                let (at, start, passive) = rows[0];
                let end = rows[1].1;
                if !passive || end <= start {
                    continue;
                }
                let Some(card) = &self.cache.cards[at] else { continue };
                let first = egui::layers::ShapeIdx(start);
                list.set(first, Rect::EVERYTHING, Shape::PaintChunk(card.paint.clone()));
                list.mutate_shape(first, |shape| shape.transform_after_tessellation = inverse);
                for index in start + 1..end {
                    list.set(egui::layers::ShapeIdx(index), Rect::NOTHING, Shape::Noop);
                }
            }
        });
    }

    pub(super) fn finish(self, ctx: &Context, rects: &[Rect]) {
        let cache = self.cache;
        let Some(layer) = cache.layer else { return };
        let Some(transform) = ctx.layer_transform_to_global(layer) else { return };
        if self.translation != Vec2::ZERO || cache.bytes >= CACHE_LIMIT || !self.live.iter().any(|&(at, _, passive)| passive && cache.cards[at].is_none()) {
            return;
        }
        let canvas = cache.view.rect.intersect(cache.style.clip);
        // Keep just one row's temporary shapes alongside the live pass. In
        // particular, do not clone a complete frame before checking the budget.
        for (i, &(at, start, passive)) in self.live.iter().enumerate() {
            if !passive || cache.cards[at].is_some() || (cache.style.accessible && i + 1 == self.live.len()) {
                continue;
            }
            let shapes = ctx.graphics(|graphics| {
                let list = graphics.get(layer)?;
                let end = self.live.get(i + 1).map_or(list.next_idx().0, |&(_, start, _)| start);
                let shapes = list
                    .all_entries()
                    .skip(start)
                    .take(end.checked_sub(start)?)
                    .take_while(|shape| !matches!(shape.shape, Shape::PaintChunk(_)))
                    .cloned()
                    .map(|mut item| {
                        item.transform(transform);
                        item
                    })
                    .collect::<Vec<_>>();
                (!shapes.is_empty()).then_some(shapes)
            });
            let Some(shapes) = shapes else { continue };
            let mut paint: Vec<ClippedShape> = Vec::new();
            for clipped in ctx.tessellate(shapes, cache.style.pixels) {
                let Primitive::Mesh(mesh) = clipped.primitive else { return };

                let bounds = mesh.calc_bounds();
                // Coalesce clips only when no vertex needs the original
                // scissor. Text and edge cards can still need distinct clips.
                let clip = if clipped.clip_rect.contains_rect(bounds) && canvas.contains_rect(bounds) { canvas } else { clipped.clip_rect };
                if let Some(last) = paint.last_mut()
                    && last.clip_rect == clip
                    && let Shape::Mesh(prior) = &mut last.shape
                    && prior.texture_id == mesh.texture_id
                {
                    Arc::make_mut(prior).append(mesh);
                } else {
                    paint.push(ClippedShape::new(clip, Shape::Mesh(Arc::new(mesh))));
                }
            }
            let mut bytes = std::mem::size_of_val(paint.as_slice());
            for item in &mut paint {
                if let Shape::Mesh(mesh) = &mut item.shape {
                    let mesh = Arc::make_mut(mesh);
                    mesh.vertices.shrink_to_fit();
                    mesh.indices.shrink_to_fit();
                    bytes += mesh.bytes_used();
                }
            }
            if cache.bytes + bytes > CACHE_LIMIT {
                cache.bytes = CACHE_LIMIT;
                break;
            }
            if bytes > 0 {
                cache.bytes += bytes;
                cache.cards[at] = Some(Card { rect: rects[at].translate(cache.view.rect.min.to_vec2()), live: false, paint: paint.into() });
            }
        }
    }
}

/// Craft resolves a port press against the preceding pass. A mouse or pen can
/// move across the entire live margin and press between two frames. In that
/// case place the real rows at the new pointer first, then deliver the original
/// events, in order, in the next pass of the same frame.
#[derive(Default)]
struct OverviewInput {
    sleeping: Vec<Rect>,
    pending: Vec<egui::Event>,
    warm: bool,
}

impl egui::Plugin for OverviewInput {
    fn debug_name(&self) -> &'static str {
        "Function overview input"
    }

    fn input_hook(&mut self, _: &Context, input: &mut egui::RawInput) {
        if input.viewport_id != egui::ViewportId::ROOT {
            return;
        }
        if !self.pending.is_empty() {
            self.pending.append(&mut input.events);
            input.events = std::mem::take(&mut self.pending);
        } else if !self.sleeping.is_empty()
            && let Some((at, pos)) = input.events.iter().enumerate().find_map(|(at, event)| match event {
                egui::Event::PointerButton { pressed: true, pos, .. } => Some((at, *pos)),
                _ => None,
            })
            && self.sleeping.iter().any(|area| area.contains(pos))
        {
            self.pending = input.events.split_off(at);
            input.events.push(egui::Event::PointerMoved(pos));
            self.warm = true;
        }
        self.sleeping.clear();
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        if self.warm && ctx.viewport_id() == egui::ViewportId::ROOT {
            self.warm = false;
            ctx.request_discard("Restore the Function port under a new press");
            if !ctx.will_discard() {
                ctx.request_repaint();
            }
        }
    }
}

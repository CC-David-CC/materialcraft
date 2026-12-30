use craft_ui::patterns::preferences::{PreferencesPageOutput, PreferencesState};
use craft_ui::runtime::env::Env;
use craft_ui::style::rgba_color;
use egui::{Rect, Shape, Ui};

/// Classic insets its list inside the frame. Let the native row fill and focus
/// outline continue through the side padding, up to the divider.
#[derive(Clone, Copy)]
pub(super) struct PageRail {
    pub(super) list: Rect,
    pub(super) pane: Rect,
    pub(super) height: f32,
    pub(super) stroke: f32,
}

impl PageRail {
    /// The tabs scroll with the content, but their rules run all the way
    /// from the navigation divider to the inner edge of the window.
    pub(super) fn tab_rules(self, ui: &Ui, env: &Env, page: Rect, edges: [Option<f32>; 2]) {
        let stroke = env.tokens.stroke.thin;
        let span = if env.direction.is_rtl() { page.left()..=self.pane.left() } else { self.pane.right()..=page.right() };
        let painter = ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(page);
        for y in edges.into_iter().flatten().filter(|y| page.y_range().contains(*y)) {
            let rule = Rect::from_x_y_ranges(span.clone(), y - stroke * 0.5..=y + stroke * 0.5);
            painter.rect_filled(rule, 0, crate::appearance::panel_divider(env));
        }
    }

    pub(super) fn widen(self, shape: &mut Shape) -> bool {
        match shape {
            Shape::Vec(parts) => {
                let mut widened = false;
                for part in parts {
                    widened |= self.widen(part);
                }
                widened
            }
            Shape::Rect(row) if self.list.contains(row.rect.center()) => {
                let inset = (row.rect.left() - self.list.left()).max(0.0);
                let expected = self.list.shrink(inset);
                if inset > self.stroke
                    || (row.rect.right() - expected.right()).abs() > self.stroke
                    || (row.rect.height() - (self.height - 2.0 * inset)).abs() > self.stroke
                {
                    return false;
                }

                row.rect = Rect::from_x_y_ranges(self.pane.shrink(inset).x_range(), row.rect.y_range());
                true
            }
            _ => false,
        }
    }

    /// The list still owns its labels, selection, keyboard navigation and scrolling.
    /// Extend only the two exposed margins, without introducing extra tab stops.
    pub(super) fn margins(self, ui: &mut Ui, env: &Env, background: egui::layers::ShapeIdx, result: &PreferencesPageOutput, state: &mut PreferencesState) {
        if !env.enabled || env.read_only || self.height * result.pages.len() as f32 > self.list.height() {
            return;
        }

        let clip = ui.clip_rect();
        ui.set_clip_rect(self.pane);
        for (index, page) in result.pages.iter().enumerate() {
            let y = self.list.top() + index as f32 * self.height;
            let row = Rect::from_x_y_ranges(self.pane.x_range(), y..=y + self.height);
            let id = ui.scope_id().with(("page-margins", page));
            let left = ui.interact(row.with_max_x(self.list.left()), id.with("left"), egui::Sense::CLICK);
            let right = ui.interact(row.with_min_x(self.list.right()), id.with("right"), egui::Sense::CLICK);
            let hit = left | right;
            if !hit.contains_pointer() {
                continue;
            }

            // A press in the padding can transfer hover to the dialog
            let (pressed, clicked) = ui.input(|input| (input.pointer.primary_down(), input.pointer.primary_clicked()));
            if clicked {
                state.pick_page(page);
            }
            if result.page.as_ref() != Some(page) {
                let colors = &env.tokens.color.state;
                let fill = if pressed { colors.pressed } else { colors.hover };
                ui.painter().set(background, Shape::rect_filled(row, 0, rgba_color(fill)));
            }
        }
        ui.set_clip_rect(clip);
    }
}

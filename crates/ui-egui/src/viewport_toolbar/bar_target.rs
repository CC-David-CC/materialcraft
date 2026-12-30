use craft_ui::contract::{DropMark, DropOperation, DropTarget};
use craft_ui::shell::OptionsBarDrag;
use egui::{Pos2, Rect, vec2};

use super::{place::Place, toolbar::Toolbar};

pub(super) struct BarTarget {
    pub(super) toolbar: Toolbar,
    pub(super) room: Rect,
    pub(super) side: f32,
    pub(super) rail_width: f32,
    pub(super) floating_width: f32,
    pub(super) dock_room: Rect,
}

impl BarTarget {
    /// Reserves the bar's edge from the remaining scene. Floating leaves the whole scene free.
    pub(super) fn rect(&self, place: Place, remaining: &mut Rect) -> Rect {
        let room = *remaining;
        let (bar, rest) = match place {
            Place::Left => room.split_left_right_at_x((room.left() + self.rail_width).min(room.right())),
            Place::Right => {
                let (rest, bar) = room.split_left_right_at_x((room.right() - self.rail_width).max(room.left()));
                (bar, rest)
            }
            Place::Top => room.split_top_bottom_at_y((room.top() + self.side).min(room.bottom())),
            Place::Bottom => {
                let (rest, bar) = room.split_top_bottom_at_y((room.bottom() - self.side).max(room.top()));
                (bar, rest)
            }
            Place::Floating([x, y]) => {
                return super::floating_rect(self.room, [x, y], vec2(self.floating_width, self.side));
            }
        };
        *remaining = rest;
        bar
    }
}

impl DropTarget<OptionsBarDrag> for BarTarget {
    type Drop = (Place, Rect);

    fn accept(&self, drag: &OptionsBarDrag, at: Pos2, _: DropOperation) -> Option<Self::Drop> {
        let room = self.room;
        let place = if at.y <= room.top() + self.side {
            Place::Top
        } else if at.y >= room.bottom() - self.side {
            Place::Bottom
        } else if self.toolbar == Toolbar::Tools && at.x <= room.left() + self.rail_width {
            Place::Left
        } else if self.toolbar == Toolbar::Tools && at.x >= room.right() - self.rail_width {
            Place::Right
        } else {
            Place::Floating((at - room.min - drag.grab).into())
        };
        let mut dock = self.dock_room;
        Some((place, self.rect(place, &mut dock)))
    }

    fn mark(&self, (_, rect): &Self::Drop) -> DropMark {
        DropMark::region(*rect)
    }
}

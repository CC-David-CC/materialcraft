use craft_ui::contract::{DropMark, DropOperation, DropTarget};
use craft_ui::shell::OptionsBarDrag;
use egui::{Pos2, Rect, Vec2};

use super::{quick_group::QuickGroup, quick_group_landing::QuickGroupLanding};

pub(super) struct QuickGroupTarget<'a> {
    pub group: QuickGroup,
    pub room: Rect,
    pub row: Rect,
    pub docked: &'a [(QuickGroup, Rect)],
    pub size: Vec2,
}

impl DropTarget<OptionsBarDrag> for QuickGroupTarget<'_> {
    type Drop = (QuickGroupLanding, DropMark);

    fn accept(&self, drag: &OptionsBarDrag, at: Pos2, _: DropOperation) -> Option<Self::Drop> {
        if self.row.y_range().contains(at.y) {
            let mut others = self.docked.iter().filter(|(group, _)| *group != self.group);
            let before = others.clone().find(|(_, rect)| at.x < rect.center().x);
            let end = others.next_back().map_or(self.row.left(), |(_, rect)| rect.right());
            let x = before.map_or(end, |(_, rect)| rect.left());
            let mark = DropMark::line(egui::pos2(x, self.row.top()), egui::pos2(x, self.row.bottom()));
            return Some((QuickGroupLanding::Dock(before.map(|(group, _)| *group)), mark));
        }

        let offset = (at - self.room.min - drag.grab).into();
        let rect = crate::viewport_toolbar::floating_rect(self.room, offset, self.size);
        Some((QuickGroupLanding::Floating(offset), DropMark::region(rect)))
    }

    fn mark(&self, (_, mark): &Self::Drop) -> DropMark {
        *mark
    }
}

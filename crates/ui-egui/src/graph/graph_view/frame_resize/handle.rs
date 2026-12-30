use craft_behavior::CursorIcon;
use egui::{Align, Align2, Pos2, Rect, Vec2};
use materialcraft_engine::graph_grid;

/// Each axis moves its low edge, its high edge, or neither.
#[derive(Clone, Copy)]
pub(super) struct Handle([Align; 2]);

impl Handle {
    pub(super) fn at(rect: Rect, pos: Pos2, reach: f32) -> Option<Self> {
        let mut sides = [Align::Center; 2];
        for axis in 0..2 {
            let low = (pos[axis] - rect.min[axis]).abs();
            let high = (pos[axis] - rect.max[axis]).abs();
            if low.min(high) <= reach {
                sides[axis] = if low < high { Align::Min } else { Align::Max };
            }
        }

        (sides != [Align::Center; 2]).then_some(Self(sides))
    }

    pub(super) fn cursor(self) -> CursorIcon {
        match self.0 {
            [Align::Center, _] => CursorIcon::ResizeVertical,
            [_, Align::Center] => CursorIcon::ResizeHorizontal,
            [x, y] if x == y => CursorIcon::ResizeNwSe,
            _ => CursorIcon::ResizeNeSw,
        }
    }

    pub(super) fn resize(self, mut rect: Rect, delta: Vec2, minimum: f32, grid: Option<u32>) -> Rect {
        // Snap the edge rather than the press, which can land off the grid
        let handle = Align2(self.0).pos_in_rect(&rect);
        let moved = graph_grid::translate(handle.into(), delta.into(), grid);
        let step = grid.map(|size| size as f32);

        for axis in 0..2 {
            if delta[axis] == 0.0 {
                continue;
            }

            // Rounding an off-grid edge can turn a small inward drag into growth
            let shrinking = match self.0[axis] {
                Align::Min => delta[axis] >= 0.0,
                Align::Max => delta[axis] <= 0.0,
                Align::Center => continue,
            };
            if shrinking && rect.size()[axis] <= minimum {
                continue;
            }

            let size = minimum.min(rect.size()[axis]);
            let limit_step = step.filter(|_| rect.size()[axis] >= minimum);

            // Stop at the last grid line that still fits the minimum size
            match self.0[axis] {
                Align::Min => {
                    let limit = rect.max[axis] - size;
                    rect.min[axis] = moved[axis].min(limit_step.map_or(limit, |step| (limit / step).floor() * step));
                }
                Align::Max => {
                    let limit = rect.min[axis] + size;
                    rect.max[axis] = moved[axis].max(limit_step.map_or(limit, |step| (limit / step).ceil() * step));
                }
                Align::Center => {}
            }
        }

        rect
    }
}

#[test]
fn resize_preserves_the_opposite_side_and_clamps_inward_drags() {
    let rect = Rect::from_min_max(egui::pos2(-93.0, -93.0), egui::pos2(-13.0, -13.0));
    for axis in 0..2 {
        for side in [Align::Min, Align::Max] {
            let mut sides = [Align::Center; 2];
            sides[axis] = side;
            let handle = Handle(sides);
            let delta = Vec2::splat(if side == Align::Min { 100.0 } else { -100.0 });

            let free = handle.resize(rect, delta, 30.0, None);
            let snapped = handle.resize(rect, delta, 30.0, Some(16));
            let small = handle.resize(free, delta, 40.0, Some(16));
            let short_drag = Vec2::splat(if side == Align::Min { 1.0 } else { -1.0 });

            assert_eq!(free.size()[axis], 30.0);
            assert!(snapped.size()[axis] >= 30.0 && snapped.size()[axis] < 46.0);
            assert_eq!(small, free);
            assert_eq!(handle.resize(free, short_drag, 40.0, Some(16)), free);

            let (edge, opposite) = if side == Align::Min { (snapped.min, snapped.max) } else { (snapped.max, snapped.min) };

            assert_eq!(edge[axis] % 16.0, 0.0);
            assert_eq!(opposite[axis], if side == Align::Min { rect.max[axis] } else { rect.min[axis] });
        }
    }
}

#[test]
fn corner_resize_keeps_each_stationary_edge_off_grid() {
    let rect = Rect::from_min_max(egui::pos2(-413.0, -271.0), egui::pos2(-13.0, -11.0));
    for side in [Align::Min, Align::Max] {
        let handle = Handle([side; 2]);
        for grid in [32, graph_grid::MAX_GRID_SIZE] {
            let stationary = handle.resize(rect, Vec2::ZERO, 30.0, Some(grid));
            let horizontal = handle.resize(rect, egui::vec2(67.0, 0.0), 30.0, Some(grid));
            let vertical = handle.resize(rect, egui::vec2(0.0, -67.0), 30.0, Some(grid));

            assert_eq!(stationary, rect);
            assert_eq!(horizontal.y_range(), rect.y_range());
            assert_eq!(vertical.x_range(), rect.x_range());
        }
    }
}

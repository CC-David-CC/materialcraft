//! A package cube with the read-only lock in its lower left corner, where the reference draws it.

use craft_behavior::IconId;
use craft_i18n::Direction;
use craft_ui::{
    primitives::{Glyph, IconSpec, paint_icon},
    style::UiTokens,
};
use egui::{
    Color32, Context, Painter, Rect, Vec2,
    cache::{ComputerMut, FrameCache},
    pos2,
};

/// Why a bundled package takes no save: said on its row and on the menu rows that are greyed for it.
pub(super) const READ_ONLY_HINT: &str = "Read-only. Use Save as to save a copy.";

#[derive(Default, craft_ui::contract::MemoProps)]
pub(super) struct ReadOnlyPackage;

impl ReadOnlyPackage {
    /// Cache the indicator while the path stays visible. The write itself always rechecks the destination.
    pub(super) fn for_path(ctx: &Context, path: &str) -> bool {
        ctx.memory_mut(|memory| *memory.caches.cache::<FrameCache<bool, Self>>().get(path))
    }
}

impl ComputerMut<&str, bool> for ReadOnlyPackage {
    fn compute(&mut self, path: &str) -> bool {
        materialcraft_engine::file_cmds::check_save_path(path).is_err()
    }
}

impl Glyph for ReadOnlyPackage {
    fn paint(&self, painter: &Painter, tokens: &UiTokens, rect: Rect, color: Color32, _mirrored: bool) {
        let cube = IconSpec::svg(IconId::new("package")).data_color(color.into());
        let lock = IconSpec::svg(IconId::new("lock_filled")).data_color(color.into());

        // In a 16-point icon, the cube takes 14 points and the overlapping lock takes 10
        const CUBE_SHARE: f32 = 14.0 / 16.0;
        const LOCK_SHARE: f32 = 10.0 / 16.0;
        let package = Rect::from_min_size(pos2(rect.right() - rect.width() * CUBE_SHARE, rect.top()), rect.size() * CUBE_SHARE);

        // Leave the row's own background behind the lock, including on hover and selection
        let center = package.center();
        let top = Rect::from_min_max(rect.min, pos2(rect.right(), center.y));
        let right = Rect::from_min_max(pos2(center.x, center.y), pos2(rect.right(), rect.bottom()));
        for clip in [top, right] {
            paint_icon(&painter.with_clip_rect(clip), tokens, Direction::Ltr, package, &cube);
        }

        // The filled lock's built-in padding leaves a small gap around its silhouette
        let badge = Rect::from_center_size(rect.center().lerp(pos2(rect.left(), rect.bottom()), 0.5), Vec2::splat(rect.width() * LOCK_SHARE));
        paint_icon(painter, tokens, Direction::Ltr, badge, &lock);
    }
}

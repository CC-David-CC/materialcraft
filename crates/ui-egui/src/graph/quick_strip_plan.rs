/// What row 2 shows in its width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct QuickStripPlan {
    pub(super) tiles: usize,
    pub(super) parent_whole: bool,
    pub(super) align_whole: bool,
}

impl QuickStripPlan {
    /// Folds groups until the row fits `width`. `tiles` tiles stand `pitch` apart; a hidden group has no widths.
    pub(super) fn fit(width: f32, tiles: usize, pitch: f32, grip: f32, parent: Option<(f32, f32)>, align: Option<(f32, f32)>) -> Self {
        let (parent, align) = (parent.unwrap_or_default(), align.unwrap_or_default());
        let strip = if tiles == 0 { 0.0 } else { grip + tiles as f32 * pitch };
        if strip + parent.0 + align.0 <= width {
            return Self { tiles, parent_whole: true, align_whole: true };
        }

        if strip + parent.0 + align.1 <= width {
            return Self { tiles, parent_whole: true, align_whole: false };
        }

        let room = width - parent.1 - align.1;
        if strip <= room {
            return Self { tiles, parent_whole: false, align_whole: false };
        }

        // The "more" button takes a tile's place
        let fit = ((room - grip - pitch) / pitch).floor().max(0.0) as usize;
        Self { tiles: fit.min(tiles), parent_whole: false, align_whole: false }
    }
}

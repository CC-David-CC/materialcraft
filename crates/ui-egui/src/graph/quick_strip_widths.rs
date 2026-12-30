/// What a group takes of the row, whole and folded, as each last showed; the first frame goes by the defaults.
#[derive(Clone, Copy, Debug)]
pub(crate) struct QuickStripWidths {
    pub(super) parent: (f32, f32),
    pub(super) align: (f32, f32),
}

impl Default for QuickStripWidths {
    fn default() -> Self {
        // Estimate full and folded widths in points until the first layout measures each group
        const PARENT_POINTS: (f32, f32) = (270.0, 120.0);
        const ALIGN_POINTS: (f32, f32) = (330.0, 110.0);

        Self { parent: PARENT_POINTS, align: ALIGN_POINTS }
    }
}

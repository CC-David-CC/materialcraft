use super::area_edit::AreaEdit;
use craft_color_ui::ui::RampPick;
use craft_theme::{Hsb, ModelValues, Srgba};

#[derive(Clone, Copy)]
pub(super) struct ColorModes {
    pub(super) srgb: bool,
    pub(super) float: bool,
    pub(super) hsv: bool,
    // Preserve hue on grays and saturation on black, where RGB cannot store them
    pub(super) hue: f32,
    pub(super) saturation: f32,
    /// The exact field coordinates while the host is presenting this drag's original or updated color.
    pub(super) area_edit: Option<AreaEdit<ModelValues>>,
    pub(super) ramp_edit: Option<AreaEdit<RampPick>>,
}

impl Default for ColorModes {
    fn default() -> Self {
        Self { srgb: true, float: false, hsv: false, hue: 0.0, saturation: 0.0, area_edit: None, ramp_edit: None }
    }
}

impl ColorModes {
    pub(super) fn remember(&mut self, color: Srgba) {
        let hsv = color.to_hsb();
        if hsv.s > 0.0 {
            self.hue = hsv.h;
        }
        if hsv.b > 0.0 {
            self.saturation = hsv.s;
        }
    }

    pub(super) fn hsb(self, color: Srgba) -> Hsb {
        let mut hsv = color.to_hsb();
        if hsv.s == 0.0 {
            hsv.h = self.hue;
        }
        if hsv.b == 0.0 {
            hsv.s = self.saturation;
        }
        hsv
    }
}

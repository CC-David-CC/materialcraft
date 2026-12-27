//! The viewport's data colours: one set of values for every theme.

use craft_theme::{Rgba, Tokens};
use craft_ui::style::TokenGroup;
use egui::Color32;

/// The ink of the 2D and 3D viewports: lettering, axes, bounds, selection, light and grid. `accent` follows the
/// theme's solid accent colour.
#[derive(Clone, Debug, TokenGroup)]
#[group(path = "materialcraft.viewport")]
pub(crate) struct ViewportInk {
    /// Lettering over a picture.
    pub text: Rgba,
    /// The shadow copy under the lettering.
    pub text_shadow: Rgba,
    /// The X axis.
    pub axis_x: Rgba,
    /// The Y axis.
    pub axis_y: Rgba,
    /// The Z axis.
    pub axis_z: Rgba,
    /// The bounds box.
    pub bounds: Rgba,
    /// The selection outline.
    pub selection: Rgba,
    /// The light gizmo.
    pub light: Rgba,
    /// The ground grid.
    pub grid: Rgba,
    /// The tile edge and the UV lines.
    pub accent: Rgba,
    /// A thin dark outline around a picture.
    pub frame: Rgba,
    /// What surrounds the image in the 2D view.
    pub pasteboard: Rgba,
}

impl ViewportInk {
    /// The group's defaults from the resolved tokens.
    fn derive(tokens: &Tokens) -> Self {
        ViewportInk {
            text: Rgba::rgb(0x96, 0x96, 0x96),
            text_shadow: Rgba([0, 0, 0, 0xc0]),
            axis_x: Rgba::rgb(0xe0, 0x52, 0x52),
            axis_y: Rgba::rgb(0x62, 0xc4, 0x62),
            axis_z: Rgba::rgb(0x52, 0x84, 0xea),
            bounds: Rgba::rgb(0x7f, 0xc8, 0xff),
            selection: Rgba::rgb(0xff, 0x9a, 0x2e),
            light: Rgba::rgb(0xff, 0xff, 0xff),
            grid: Rgba([0xa0, 0xa0, 0xa0, 96]),
            accent: tokens.color.accent.indicator,
            frame: Rgba::rgb(0x00, 0x00, 0x00),
            pasteboard: Rgba::rgb(0x20, 0x20, 0x20),
        }
    }
}

/// An ink colour as egui paints it.
pub(crate) fn color32(rgba: Rgba) -> Color32 {
    let [r, g, b, a] = rgba.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_ui::runtime::env::Env;
    use craft_ui::style::StyleCx;

    #[test]
    fn viewport_lettering_reads_on_the_viewport_in_every_theme() {
        // `PasteboardColor::DarkGray`'s grey 40, written as its `Rgba` because `DataColor`'s colour is not public
        let surround = Rgba::rgb(40, 40, 40);

        // The runtime carries the root env the hook builds from the prefs; without it every pass reads the default theme.
        let ctx = egui::Context::default();
        crate::MaterialCraftApp::install_headless_runtime(&ctx, None).expect("runtime");

        let mut keys = Vec::new();
        for (pair, mode) in crate::appearance::brightness_choices() {
            let mut ui_state = crate::UiState::default();
            ui_state.prefs.appearance.theme = Some(pair.clone());
            ui_state.prefs.appearance.mode = Some(mode);
            let mut app = crate::MaterialCraftApp::headless(materialcraft_engine::sample_session(), ui_state);
            eframe::App::raw_input_hook(&mut app, &ctx, &mut egui::RawInput::default());

            let (mut ratio, mut key) = (0.0, 0);
            // No painter takes this pass's font atlas upload
            ctx.run_ui(egui::RawInput::default(), |ui| {
                let env = Env::of(ui);
                let cx = StyleCx::of_env(ui.ctx(), &env);
                key = cx.tokens.key();
                ratio = craft_theme::contrast_ratio(cx.token_group::<ViewportInk>().text, surround);
            })
            .textures_delta
            .clear();
            assert!(ratio >= 3.0, "{pair:?} {mode:?}: lettering contrast {ratio}");
            keys.push(key);
        }
        keys.sort_unstable();
        keys.dedup();
        assert!(keys.len() > 1, "the choices resolved one token set: the prefs never reached the frame");
    }
}

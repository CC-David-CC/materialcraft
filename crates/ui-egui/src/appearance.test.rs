use super::{Brightness, FontRef, ui_font_stack};
use craft_theme::AppSizes;

/// A path or value the framework rejects makes the app's metrics fall back to the size set's without a word at run
/// time; this fails instead.
#[test]
fn app_sizes_parse() {
    let sizes = AppSizes::parse(include_bytes!("sizes.json")).expect("sizes.json is a valid size block");
    assert!(!sizes.is_empty());
}

/// Every family a type role draws with reaches the Phosphor faces, so an icon glyph in a heading (a function node's
/// symbol) draws the icon, not a missing-glyph box.
#[test]
fn every_text_family_draws_the_icon_glyphs() {
    let stack = ui_font_stack();
    let icons: Vec<String> = crate::theme::icon_faces().into_keys().collect();
    for family in [FontRef::proportional(), FontRef::named(craft_ui::fonts::SEMIBOLD)] {
        let chain = stack.chain(&family);
        assert!(!chain.is_empty(), "{family:?} has faces");
        assert!(icons.iter().all(|icon| chain.contains(icon)), "{family:?} reaches the icon faces: {chain:?}");
    }
}

#[test]
fn labels_remain_readable_on_fields_panels_and_active_controls() {
    use craft_theme::{Appearance, Contrast, Size, contrast_ratio, resolve};

    for level in Brightness::ALL {
        let (id, mode) = (level.id(), level.mode());
        let theme = super::app_theme(&super::theme(id), mode, super::Accent::Theme).expect("built-in theme");
        let appearance = Appearance { mode, contrast: Contrast::Standard, size: Size::Compact, text_size: Default::default(), reduced_motion: false };
        let colors = resolve(&theme, appearance, None).tokens.color;
        for status in [colors.status.good, colors.status.warn, colors.status.bad, colors.status.info] {
            assert!(contrast_ratio(status.text, status.soft) >= 4.5);
            assert!(contrast_ratio(status.text, colors.surface.raised) >= 4.5, "status on section band in {level:?}");
            for fill in [status.solid, status.solid_hover, status.solid_pressed] {
                assert!(contrast_ratio(colors.text.on_status, fill) >= 4.5, "status action on {fill:?} in {mode:?}");
            }
        }
        for (ink, surface) in [
            (colors.text.normal, colors.surface.panel),
            (colors.text.muted, colors.surface.panel),
            (colors.text.muted, colors.surface.raised),
            (colors.text.normal, colors.surface.sunken),
            (colors.text.normal, colors.surface.background),
            (colors.text.on_selected, colors.state.selected),
        ] {
            assert!(contrast_ratio(ink, surface) >= 4.5, "{ink:?} on {surface:?} in {mode:?}");
        }
    }
}

#[test]
fn graphite_accents_keep_controls_and_text_readable_across_scopes() {
    use craft_theme::{Appearance, Contrast, Size, Variant, contrast_ratio, relative_luminance, resolve};
    for level in Brightness::ALL {
        let mut swatches = std::collections::HashMap::new();
        let mut baseline = None;
        let appearance =
            Appearance { mode: level.mode(), contrast: Contrast::Standard, size: Size::Compact, text_size: Default::default(), reduced_motion: false };
        for accent in super::Accent::ALL {
            let theme = super::app_theme(&super::theme(level.id()), level.mode(), accent).unwrap();
            let tokens = resolve(&theme, appearance, None).tokens;
            let colors = &tokens.color;
            let fill = colors.accent.fill;
            let canvas = colors.surface.canvas;

            assert_eq!(canvas, *baseline.get_or_insert(canvas), "changing the accent must keep the workspace color in {level:?}");
            let rail = if level.mode() == craft_theme::Mode::Light { fill } else { colors.surface.title };
            let palette = level.palette_for(accent);

            assert!(contrast_ratio(palette.accent.dock_glyph, rail) >= 3.0);
            if level.mode() == craft_theme::Mode::Light {
                let selection = palette.accent.tree_selection;

                assert!(contrast_ratio(colors.text.normal, selection) >= 4.5);
                assert!(contrast_ratio(selection, colors.surface.panel) < contrast_ratio(fill, colors.surface.panel));
            }
            assert!(contrast_ratio(palette.toolbar_glyph, colors.surface.panel) >= 3.0);
            let asset = palette.asset_hover;

            assert!(contrast_ratio(palette.toolbar_disabled, colors.surface.panel) >= 3.0);
            assert!(contrast_ratio(palette.toolbar_disabled, colors.surface.panel) < contrast_ratio(palette.toolbar_glyph, colors.surface.panel));
            if level.mode() == craft_theme::Mode::Light {
                assert!(relative_luminance(palette.toolbar_disabled) > relative_luminance(palette.toolbar_glyph));
            } else {
                assert!(relative_luminance(palette.toolbar_disabled) < relative_luminance(palette.toolbar_glyph));
            }
            if level.mode() == craft_theme::Mode::Dark {
                assert_eq!(asset, colors.state.hover, "asset and Explorer hover should agree");
            } else {
                assert!(relative_luminance(asset) > relative_luminance(colors.state.pressed));
            }
            assert!(relative_luminance(asset) > relative_luminance(canvas));
            assert!(contrast_ratio(colors.text.normal, asset) >= 4.5);
            assert!(contrast_ratio(asset, colors.surface.panel) > 1.1, "asset hover must stand out on the {level:?} panel");
            assert_ne!(asset, colors.state.selected, "hover and selection must remain distinct");
            assert_eq!(fill, super::graphite::accent_fill(level, accent), "{accent:?} swatch");
            let hover = Variant::PRIMARY.resolve(&tokens).fill.hover;

            assert!(relative_luminance(hover) < relative_luminance(fill), "{accent:?} button hover");
            assert_eq!(*swatches.entry(hover).or_insert(fill), fill, "distinct accents need distinct shades");
            if level.mode() == craft_theme::Mode::Dark {
                assert!(contrast_ratio(colors.text.normal, fill) >= 4.5, "{accent:?} text on {fill:?}");
            }
            for ink in [colors.text.on_selected, colors.text.on_accent_fill, colors.text.on_primary] {
                assert!(contrast_ratio(ink, fill) >= 4.5, "{level:?} {accent:?} {ink:?} on {fill:?}");
                assert!(contrast_ratio(ink, hover) >= 4.5, "{level:?} {accent:?} {ink:?} on {hover:?}");
            }
            assert!(contrast_ratio(fill, colors.surface.sunken) >= 3.0, "{accent:?} against a field");
        }
    }
}

/// Changing brightness in an open window must leave every hit target and line of text in place.
/// Staged swatches and the small hand-drawn views must agree with the new theme immediately.
#[test]
fn changing_brightness_preserves_metrics_and_tracks_the_staged_accent() {
    use crate::{
        MaterialCraftApp, UiState,
        theme::{Accent, Tokens},
    };
    use craft_ui::runtime::env::Env;
    let ctx = egui::Context::default();
    MaterialCraftApp::install_headless_runtime(&ctx, None).unwrap();
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let mut baseline = None;
    let mut panels = Vec::new();
    for level in Brightness::ALL {
        let (pair, mode) = level.choice();
        app.ui.prefs.appearance.theme = Some(pair);
        app.ui.prefs.appearance.mode = Some(mode);
        app.ui.prefs.accent = Accent::Copper;
        eframe::App::raw_input_hook(&mut app, &ctx, &mut egui::RawInput::default());
        ctx.run_ui(egui::RawInput::default(), |ui| {
            let env = Env::of(ui);
            let t = &env.tokens;
            let metrics = (t.size, t.space, t.shape, t.typography, t.stroke, t.motion);
            assert_eq!(metrics, *baseline.get_or_insert(metrics));
            let active = Tokens::get(ui.ctx());
            assert_eq!(active, Tokens::for_brightness(level).with_accent(app.ui.prefs.accent));
            let swatches = super::accent_swatches(ui, &app.ui.prefs);
            let i = Accent::ALL.iter().position(|a| *a == app.ui.prefs.accent).unwrap();
            assert_eq!(active.accent, swatches[i]);
            assert_eq!(active.accent, craft_ui::style::rgba_color(t.color.surface.knob));
        })
        .textures_delta
        .clear();
        panels.push(Tokens::get(&ctx).panel);
    }
    for pair in panels.windows(2) {
        let luma = |c: egui::Color32| craft_theme::relative_luminance(craft_theme::Rgba(c.to_array()));
        assert!(luma(pair[0]) < luma(pair[1]));
    }
}

/// A second, inset rule below a full-width dialog title makes its bottom edge step down
/// between the two margins. Compare the rendered transition through the margin and the body.
#[test]
fn the_dialog_title_band_ends_at_the_same_height_across_the_window() {
    use crate::{MaterialCraftApp, UiState};
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};

    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.ui.windows.preferences = true;
    app.ui.preferences_page = "general".into();
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 960.0)).with_render_cursor(false).wgpu().build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
        app
    });
    h.run_steps(5);
    let dialog = h.get_by_role_and_label(Role::Dialog, "Preferences").rect();
    let title = h.get_by_role_and_label(Role::Heading, "Preferences").rect();
    let field = h.get_by_role_and_label(Role::TextInput, "Search settings").rect();
    let frame = h.render().expect("Preferences frame");
    let scale = h.ctx.pixels_per_point();
    let margin_x = (dialog.left().midpoint(title.left()) * scale) as u32;
    let center_x = (dialog.center().x * scale) as u32;
    let top = (title.bottom() * scale).ceil() as u32;
    let bottom = (field.top() * scale).floor() as u32;
    assert!(top < bottom);
    assert_ne!(frame.get_pixel(center_x, top), frame.get_pixel(center_x, bottom - 1));
    for y in top..bottom {
        assert_eq!(frame.get_pixel(margin_x, y), frame.get_pixel(center_x, y), "title edge at row {y}");
    }
}

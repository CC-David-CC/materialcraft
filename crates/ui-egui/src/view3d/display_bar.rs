//! The bar under the 3D view: what the picture shows (shading data or the lit material, the channels, the color
//! space) on the left, how far the render is on the right

use crate::toolbar::dropdown::Picker as _;
use craft_behavior::IconId;
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft_ui::menu::MenuItem;
use craft_ui::pickers::Select;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Env;
use craft_ui::style::rgba_color;
use egui::{Rect, Sense, Ui, WidgetInfo, vec2};
use materialcraft_engine::geom::view::{ColorSpace, DiagnosticMode, ViewChannels};
use serde_json::json;

use crate::MaterialCraftApp;
use crate::i18n::tr;
use crate::viewport_toolbar::Toolbar;

/// The size of the render progress, in points
const PROGRESS: egui::Vec2 = vec2(88.0, 14.0);
/// The width of the color space box, in points
const COLOR_SPACE_WIDTH: f32 = 128.0;

pub(super) fn floating_width(side: f32) -> f32 {
    COLOR_SPACE_WIDTH + PROGRESS.x + 5.0 * side
}

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) -> bool {
    let mut moving = false;
    let progress = app.view3d.render_progress();
    let side = Env::of(ui).tokens.size.control.sm;
    let bar = crate::toolbar::tools("3D view display");
    let _ = bar.trailing(|ui, _| render_progress(ui, side, progress)).show(ui, |ui, _| {
        moving = Toolbar::Display.grip(ui, &mut app.ui.view_toolbars);
        shading_menu(app, ui);
        channel_menu(app, ui);
        color_space_menu(app, ui);
    });
    moving
}

/// Keep the menu mark in the square so the glyph stays centered like its neighbors.
fn menu_button(ui: &mut Ui, glyph: &'static str, name: &'static str, shown: &'static str, unusual: bool) -> egui::Response {
    let button = crate::toolbar::option_button(IconSpec::svg(IconId::new(glyph))).label(tr(name)).description(tr(shown).to_string()).tooltip(format!(
        "{}: {}",
        tr(name),
        tr(shown)
    ));
    crate::toolbar::selectable_menu_tool(ui, button, unusual).show(ui).response
}

/// Choose shading data of the mesh to show in place of the lit material
fn shading_menu(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let mode = app.session.view3d.diagnostic_mode;
    let button = menu_button(ui, "stack-fill", "Diagnostic mode", mode.label(), mode != DiagnosticMode::None);
    crate::toolbar::dropdown::values(ui, tr("Diagnostic mode"), &button, |ui| {
        for &choice in DiagnosticMode::ALL {
            if MenuItem::new(tr(choice.label())).check(mode == choice).show(ui).ran {
                app.run("view.3d", json!({"diagnosticMode": choice.id()}));
            }
        }
    });
}

/// Choose the color channels shown, or the material's alpha in their place
fn channel_menu(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let view = &app.session.view3d;
    let (channels, alpha) = (view.view_channels, view.alpha_view);
    let shown = if alpha { "Alpha" } else { channels.label() };
    let button = menu_button(ui, "mc-layers", "Channels shown", shown, alpha || channels != ViewChannels::Rgb);
    crate::toolbar::dropdown::values(ui, tr("Channels shown"), &button, |ui| {
        for &choice in ViewChannels::ALL {
            if MenuItem::new(tr(choice.label())).check(!alpha && channels == choice).show(ui).ran {
                app.run("view.3d", json!({"viewChannels": choice.id(), "alphaView": false}));
            }
        }
        if MenuItem::new(tr("Alpha")).check(alpha).show(ui).ran {
            app.run("view.3d", json!({"alphaView": true}));
        }
    });
}

/// Choose how rendered light becomes display colors
fn color_space_menu(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let env = Env::of(ui);
    let side = env.tokens.size.control.sm;
    let entries: Vec<Entry<String>> = ColorSpace::ALL.iter().map(|space| Entry::new(space.id().to_string(), tr(space.label()))).collect();
    let current = app.session.view3d.color_space.id().to_string();
    // The toolbar clips to the button height. Center the field's two edges in the bar padding.
    let (slot, _) = ui.allocate_exact_size(vec2(COLOR_SPACE_WIDTH, side), Sense::hover());
    let edge = if crate::appearance::is_graphite(&env) { (crate::toolbar::field_height(&env.tokens) - side) * 0.5 } else { 0.0 };
    let inset = vec2(0.0, edge);
    let clip = ui.clip_rect();
    ui.set_clip_rect(clip.expand2(inset));
    let picked = Select::new(tr("Color space"), Bind::given(current), &entries).show_picker_at(ui, slot.expand2(inset));
    ui.set_clip_rect(clip);
    if let Some(space) = picked.events.committed() {
        app.run("view.3d", json!({"colorSpace": space}));
    }
}

/// How far the path tracer is with the shown frame, on the middle of a bar `height` high: an empty field while no frame
/// is being gathered
fn render_progress(ui: &mut Ui, height: f32, fraction: Option<f32>) {
    let (slot, response) = ui.allocate_exact_size(vec2(PROGRESS.x, height), Sense::hover());
    let rect = Rect::from_center_size(slot.center(), PROGRESS);
    let name = fraction.map_or_else(|| tr("Render progress").to_string(), |done| format!("{}: {:.0} %", tr("Render progress"), done * 100.0));
    response.widget_info(|| WidgetInfo::labeled(egui::Role::ProgressIndicator, true, &name));

    let env = Env::of(ui);
    let colors = env.tokens.color;
    let radius = env.tokens.shape.radius.control;
    ui.painter().rect_filled(rect, radius, rgba_color(colors.surface.control));
    if let Some(done) = fraction {
        let filled = Rect::from_min_size(rect.min, vec2(rect.width() * done, rect.height()));
        ui.painter().rect_filled(filled, radius, rgba_color(colors.accent.indicator));
    }
}

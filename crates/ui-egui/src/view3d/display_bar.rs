//! The bar under the 3D view: what the picture shows (shading data or the lit material, the channels, the color
//! space) on the left, how far the render is on the right

use craft_behavior::IconId;
use craft_ui::bars::{Bar, BarKind};
use craft_ui::buttons::{ActiveLook, IconButton, PopupMark};
use craft_ui::contract::{Bind, Entry, Gap, PadEdges, PopupKind, Props as _, Show as _, ShowContainer as _, Trigger};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::pickers::Select;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::{Env, with_env};
use craft_ui::style::{GlyphRole, rgba_color};
use egui::{Rect, Sense, Ui, WidgetInfo, vec2};
use materialcraft_engine::geom::view::{ColorSpace, DiagnosticMode, ViewChannels};
use serde_json::json;

use crate::MaterialCraftApp;
use crate::i18n::tr;
use crate::viewport_toolbar::Toolbar;

/// The size of the render progress, in points
const PROGRESS: egui::Vec2 = vec2(88.0, 18.0);
/// The width of the color space box, in points
const COLOR_SPACE_WIDTH: f32 = 128.0;

pub(super) fn floating_width(side: f32) -> f32 {
    COLOR_SPACE_WIDTH + PROGRESS.x + 5.0 * side
}

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) -> bool {
    let mut moving = false;
    let progress = app.view3d.render_progress();
    let side = Env::of(ui).tokens.size.control.md;
    let bar = Bar::new(tr("3D view display"), BarKind::Tool).gap(Gap::Tight).pad_edges(PadEdges::Inline);
    let _ = bar.trailing(|ui, _| render_progress(ui, side, progress)).show(ui, |ui, _| {
        moving = Toolbar::Display.grip(ui, &mut app.ui.view_toolbars);
        shading_menu(app, ui);
        channel_menu(app, ui);
        color_space_menu(app, ui, side);
    });
    moving
}

/// A button that opens a menu, its arrow beside the icon; pressed in while the menu's choice is not the usual one
fn menu_button(ui: &mut Ui, glyph: &'static str, name: &'static str, shown: &'static str, unusual: bool) -> egui::Response {
    let button = IconButton::new(IconSpec::svg(IconId::new(glyph)))
        .label(tr(name))
        .description(tr(shown).to_string())
        .tooltip(format!("{}: {}", tr(name), tr(shown)))
        .selected(unusual)
        .popup(PopupKind::Menu)
        .popup_mark(PopupMark::Beside)
        .glyphs(GlyphRole::ToolRail);
    with_env(
        ui,
        |scope| {
            scope.values.set(ActiveLook::Pressed);
        },
        |ui| button.show(ui).response,
    )
}

/// Choose shading data of the mesh to show in place of the lit material
fn shading_menu(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let mode = app.session.view3d.diagnostic_mode;
    let button = menu_button(ui, "stack-fill", "Diagnostic mode", mode.label(), mode != DiagnosticMode::None);
    Menu::new(tr("Diagnostic mode")).values().opened_by(&button, Trigger::Press).show(ui, |ui, _| {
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
    let button = menu_button(ui, "color-layers", "Channels shown", shown, alpha || channels != ViewChannels::Rgb);
    Menu::new(tr("Channels shown")).values().opened_by(&button, Trigger::Press).show(ui, |ui, _| {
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
fn color_space_menu(app: &mut MaterialCraftApp, ui: &mut Ui, height: f32) {
    let entries: Vec<Entry<String>> = ColorSpace::ALL.iter().map(|space| Entry::new(space.id().to_string(), tr(space.label()))).collect();
    let current = app.session.view3d.color_space.id().to_string();
    let (rect, _) = ui.allocate_exact_size(vec2(COLOR_SPACE_WIDTH, height), Sense::hover());
    let picked = Select::new(tr("Color space"), Bind::given(current), &entries).show_at(ui, rect);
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

    let colors = Env::of(ui).tokens.color;
    ui.painter().rect_filled(rect, 0.0, rgba_color(colors.surface.control));
    if let Some(done) = fraction {
        let filled = Rect::from_min_size(rect.min, vec2(rect.width() * done, rect.height()));
        ui.painter().rect_filled(filled, 0.0, rgba_color(colors.accent.indicator));
    }
}

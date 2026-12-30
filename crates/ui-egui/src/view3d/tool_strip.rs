//! The 3D view's tools and display helpers, in a single strip that scrolls when it runs out of room.

use std::num::NonZeroU8;
use std::ops::RangeInclusive;

use craft_behavior::IconId;
use craft_ui::contract::{Bind, BodyCx, Gap, MemoProps, MemoView, PopupKind, Props as _, Remember as _, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::Divider;
use craft_ui::form::SliderField;
use craft_ui::layout::RowAlign;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::popover::Popover;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Env;
use egui::Ui;
use materialcraft_engine::View3d;
use materialcraft_engine::geom::view::Background;
use serde_json::json;

use super::{Subject, Tool};
use crate::MaterialCraftApp;
use crate::appearance::dialog;
use crate::i18n::tr;
use crate::viewport_toolbar::Toolbar;

const DIVIDER_SPAN_POINTS: f32 = 8.0;
const TOOL_BUTTON_COUNT: usize = 10;
const TOOL_DIVIDER_COUNT: usize = 2;
const HELPER_BUTTON_COUNT: usize = 6;
const MIN_GROUP_GAP_POINTS: f32 = 8.0;
const STRIP_BOTTOM_PADDING_POINTS: f32 = 4.0;
const STACKED_BAR_ROWS: NonZeroU8 = NonZeroU8::MIN.saturating_add(1);

/// Spare room pushes the display helpers to the far end of the strip.
fn group_gap(length_points: f32, button_pitch_points: f32, grip_side: f32) -> f32 {
    let buttons = (TOOL_BUTTON_COUNT + HELPER_BUTTON_COUNT) as f32 * button_pitch_points;
    let dividers = TOOL_DIVIDER_COUNT as f32 * DIVIDER_SPAN_POINTS;
    let used = grip_side + buttons + dividers + STRIP_BOTTOM_PADDING_POINTS;

    (length_points - used).max(MIN_GROUP_GAP_POINTS)
}

pub(super) fn floating_width(pitch: f32) -> f32 {
    (TOOL_BUTTON_COUNT + HELPER_BUTTON_COUNT + 2) as f32 * pitch
}

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, vertical: bool) -> bool {
    let mut moving = false;
    let bar = crate::toolbar::tools("3D view tools").gap(Gap::None);
    if !vertical {
        let _ = bar.show(ui, |ui, body| {
            moving = Toolbar::Tools.grip(ui, &mut app.ui.view_toolbars);
            tools(app, ui, body);
            if !app.view3d.display_tools_hidden {
                rule(ui);
                helpers(app, ui);
            }
        });
        return moving;
    }

    let env = Env::of(ui);
    let pitch = env.tokens.size.control.sm + env.tokens.space.gap.tight;
    let grip = craft_ui::style::StyleCx::of_env(ui.ctx(), &env).control_of(craft_theme::ControlSize::Sm).icon;
    let gap = group_gap(ui.available_height(), pitch, grip);
    // A stacked bar keeps arrow-key focus moving between buttons in the column
    let bar = bar.rows(STACKED_BAR_ROWS).sizing(Sizing::FillHeight);
    let _ = bar.show(ui, |ui, _| {
        Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
            moving = Toolbar::Tools.grip(ui, &mut app.ui.view_toolbars);
        });
        let _ = Stack::new().gap(Gap::None).sizing(Sizing::FillHeight).scroll(Scroll::vertical().overlay()).show(ui, |ui, body| {
            tools(app, ui, body);
            if !app.view3d.display_tools_hidden {
                ui.add_space(gap);
                helpers(app, ui);
            }
        });
    });
    moving
}

/// Orbiting the mesh and publishing another rendered frame leave the toolbar
/// unchanged. Keep the drag grip and the displacement popover live separately.
#[derive(MemoProps)]
struct ToolButtons<'a, const N: usize> {
    states: [bool; N],
    #[memo_props(covered_by = "states", reason = "the controls read only these toggle, label and availability flags until activated")]
    app: &'a mut MaterialCraftApp,
}

fn tools(app: &mut MaterialCraftApp, ui: &mut Ui, body: &mut BodyCx<'_>) {
    let view = &app.session.view3d;
    let states = [
        app.view3d.scene_browser,
        app.view3d.selection_tool,
        app.view3d.tool == Tool::Camera,
        view.background == Background::Environment,
        app.view3d.active_light() == 1,
        path_tracer_available(app),
        view.path_tracer,
        view.shadows,
        view.ground_plane,
    ];
    MemoView::new("scene-tools", ToolButtons { states, app }, |buttons, ui| scene_tools(buttons.app, ui)).shown_out_of_view().show(ui);
    displacement(app, ui, body);
}

fn path_tracer_available(app: &MaterialCraftApp) -> bool {
    app.viewport_gpu_available() && !app.view3d.material_map_limit
}

fn scene_tools(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let browser = app.view3d.scene_browser;
    if toggle(ui, "mc-tree", "Scene browser", browser) {
        app.view3d.scene_browser = !browser;
    }

    rule(ui);

    if toggle(ui, "mc-selection", "Select: click the mesh (Shift+click with any tool)", app.view3d.selection_tool) {
        super::fired(app, ui.ctx(), "view3d.tool.select");
    }
    tool(app, ui, "mc-camera-c", "Camera: drag to orbit, pan and zoom", Tool::Camera);
    let environment_shown = app.session.view3d.background == Background::Environment;
    if toggle(ui, "mc-background", "Show environment as background", environment_shown) {
        let background = if environment_shown {
            app.view3d.previous_background
        } else {
            app.view3d.previous_background = app.session.view3d.background;
            Background::Environment
        };
        app.run("view.3d", json!({"background": background.id()}));
    }

    let light_tool = if app.view3d.active_light() == 1 { "Light: drag to move Point Light 2" } else { "Light: drag to move Point Light 1 once created" };
    tool(app, ui, "mc-light", light_tool, Tool::Light);

    rule(ui);
    if action(ui, "mc-gear", "Edit the Renderer properties", None).clicked() {
        super::inspect(app, Subject::Renderer);
    }

    let gpu = path_tracer_available(app);
    if toggle_available(ui, "gradient-fill", "Enable path tracer", gpu && app.session.view3d.path_tracer, gpu) {
        app.run("view.3d", json!({"pathTracer": !app.session.view3d.path_tracer}));
    }
    setting(app, ui, "subtract-fill", "Enable shadows", "shadows", |view| view.shadows);
    setting(app, ui, "ball-on-ground", "Enable ground plane", "groundPlane", |view| view.ground_plane);
}

/// The lower group: the helpers drawn over the mesh
fn helpers(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let view = &app.session.view3d;
    let states = [view.wireframe, view.bounding_box, view.backface_culling, view.show_grid, view.show_axis, view.scene_stats];
    MemoView::new("scene-helpers", ToolButtons { states, app }, |buttons, ui| helper_buttons(buttons.app, ui)).shown_out_of_view().show(ui);
}

fn helper_buttons(app: &mut MaterialCraftApp, ui: &mut Ui) {
    setting(app, ui, "mc-wireframe", "Wireframe", "wireframe", |view| view.wireframe);
    setting(app, ui, "mc-cube", "Bounding box", "boundingBox", |view| view.bounding_box);
    setting(app, ui, "clear-cube", "Backface culling", "backfaceCulling", |view| view.backface_culling);
    setting(app, ui, "mc-grid", "Grid", "grid", |view| view.show_grid);
    setting(app, ui, "mc-axis", "Axis", "axis", |view| view.show_axis);
    setting(app, ui, "mc-histogram", "Scene stats", "sceneStats", |view| view.scene_stats);
}

fn icon(name: &'static str) -> IconSpec<'static> {
    IconSpec::svg(IconId::new(name))
}

/// The rule between two groups of the strip
fn rule(ui: &mut Ui) {
    let divider = if ui.layout().main_dir().is_horizontal() { Divider::vertical() } else { Divider::horizontal() };
    divider.show(ui);
}

/// A button that acts or opens a popup, named and tooltipped `name`
fn action(ui: &mut Ui, glyph: &'static str, name: &'static str, dialog_open: Option<bool>) -> egui::Response {
    let mut button = crate::toolbar::option_button(icon(glyph)).label(tr(name)).tooltip(tr(name));
    if let Some(open) = dialog_open {
        button = button.popup(PopupKind::Dialog).expanded(open);
    }
    let response = button.show(ui).response;
    ui.add_space(Env::of(ui).tokens.space.gap.tight);
    response
}

/// A button that is on or off, named and tooltipped `name`; true when this pass switched it
fn toggle(ui: &mut Ui, glyph: &'static str, name: &'static str, on: bool) -> bool {
    toggle_available(ui, glyph, name, on, true)
}

fn toggle_available(ui: &mut Ui, glyph: &'static str, name: &'static str, on: bool, available: bool) -> bool {
    let mut value = on;
    crate::toolbar::option_toggle(tr(name), &mut value, icon(glyph))
        .enabled(available)
        .tooltip(tr(if available { name } else { "Requires GPU viewport rendering" }))
        .show(ui);
    ui.add_space(Env::of(ui).tokens.space.gap.tight);
    value != on
}

/// A button that makes `tool` the one dragging uses
fn tool(app: &mut MaterialCraftApp, ui: &mut Ui, glyph: &'static str, name: &'static str, tool: Tool) {
    if toggle(ui, glyph, name, app.view3d.tool == tool) {
        app.view3d.tool = tool;
    }
}

/// A toggle button for one boolean `view.3d` setting
fn setting(app: &mut MaterialCraftApp, ui: &mut Ui, glyph: &'static str, name: &'static str, parameter: &str, enabled: impl FnOnce(&View3d) -> bool) {
    let on = enabled(&app.session.view3d);
    if toggle(ui, glyph, name, on) {
        app.run("view.3d", json!({parameter: !on}));
    }
}

fn wide(range: RangeInclusive<f32>) -> RangeInclusive<f64> {
    f64::from(*range.start())..=f64::from(*range.end())
}

/// The button that opens the displacement sliders: how far the height output raises the mesh,
/// which height stays on the surface and how finely the mesh is subdivided
fn displacement(app: &mut MaterialCraftApp, ui: &mut Ui, body: &mut BodyCx<'_>) {
    let mut open = *body.memory_at::<bool>("displacement");
    let button = action(ui, "seal-bold", "Displacement", Some(open));
    if button.clicked() {
        open = !open;
    }
    ui.input(|input| {
        if input.has_accesskit_action_request(button.id, egui::accesskit::Action::Expand) {
            open = true;
        } else if input.has_accesskit_action_request(button.id, egui::accesskit::Action::Collapse) {
            open = false;
        }
    });

    let popup = Popover::new(tr("Displacement"), Bind::bound(&mut open)).opened_by(&button);
    let _ = dialog::popover(ui, popup).show(ui, |ui, _| {
        dialog::fields().show(ui, |ui, _| {
            let view = &app.session.view3d;
            let raise = crate::toolbar::checkbox::toggle(ui, tr("Raise the mesh by the height output"), view.displacement);
            if let Some(&enabled) = raise.value() {
                app.run("view.3d", json!({"displacement": enabled}));
            }

            let height_scale = f64::from(app.session.view3d.height_scale_factor());
            let field = SliderField::new(tr("Height scale"), Bind::given(height_scale), wide(View3d::HEIGHT_SCALE_FACTOR)).typed_decimals(3);
            let scale = crate::properties::show_slider(ui, field);
            if let Some(&value) = scale.events.value() {
                app.run("view.3d", json!({"heightScaleFactor": value as f32}));
            }

            let height_level = f64::from(app.session.view3d.height_level);
            let field = SliderField::new(tr("Height level"), Bind::given(height_level), wide(View3d::HEIGHT_LEVEL)).typed_decimals(2);
            let level = crate::properties::show_slider(ui, field);
            if let Some(&value) = level.events.value() {
                app.run("view.3d", json!({"heightLevel": value as f32}));
            }

            let tessellation = super::properties::tessellation(ui, app.session.view3d.tessellation);
            if let Some(&value) = tessellation.value() {
                app.run("view.3d", json!({"tessellation": value}));
            }
        });
    });
    *body.memory_at::<bool>("displacement") = open;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A short rail scrolls with a small gap. A tall rail leaves extra room between the two groups.
    #[test]
    fn the_gap_grows_only_when_both_groups_fit() {
        let pitch = 25.0;
        let grip = 16.0;
        assert_eq!(group_gap(150.0, pitch, grip), group_gap(300.0, pitch, grip));
        assert!(group_gap(600.0, pitch, grip) > group_gap(300.0, pitch, grip));
        assert_eq!(group_gap(700.0, pitch, grip) - group_gap(600.0, pitch, grip), 100.0);
    }
}

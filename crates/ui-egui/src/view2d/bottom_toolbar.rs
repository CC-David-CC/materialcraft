//! The toolbar below the image: how the pixels are shown on the left, tiling and zoom on the right

use craft_behavior::IconId;
use craft_behavior::kurbo::Size;
use craft_ui::bars::{Bar, BarKind};
use craft_ui::canvas::{ViewCommands, ViewTarget};
use craft_ui::contract::{Gap, Pad, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::Divider;
use craft_ui::menu::MenuItem;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Env;
use craft_ui::text::ZoomField;
use egui::{Rect, Sense, Ui, vec2};
use serde_json::json;

use super::shown::Shown;
use crate::MaterialCraftApp;
use crate::app_icons::zoom_icon;
use crate::i18n::{tr, trf};
use crate::state::ImageCamera;
use crate::toolbar::{option_button, option_toggle};

/// The channels the view can show: the `view.2d` id and label.
pub(crate) const CHANNELS: [(&str, &str); 5] = [("rgba", "RGB"), ("r", "Red"), ("g", "Green"), ("b", "Blue"), ("a", "Alpha")];

/// What a control of the bar asked for this pass, applied after the bar: the bar's body and its trailing group are
/// two closures, so neither holds the app.
enum Act {
    /// Run `view.2d` with these parameters.
    View(serde_json::Value),
    /// Apply a view command to the shown image's view.
    Zoom(ViewCommands),
    /// Take the zoom field's view.
    Field(craft_behavior::CanvasView),
    /// Fit again, until the view moves.
    Fit,
}

/// Space for the percentage and unit. Height follows the adjacent toolbar buttons.
const ZOOM_WIDTH: f32 = 76.0;

fn icon(name: &'static str) -> IconSpec<'static> {
    IconSpec::svg(IconId::new(name))
}

/// A toggle button for one boolean `view.2d` setting, named by its tooltip text
fn setting(ui: &mut Ui, acts: &mut Vec<Act>, glyph: &'static str, name: &'static str, parameter: &str, on: bool, enabled: bool) {
    let mut value = on;
    option_toggle(tr(name), &mut value, icon(glyph)).tooltip(tr(name)).enabled(enabled).show(ui);
    if value != on {
        acts.push(Act::View(json!({parameter: value})));
    }
}

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, shown: Option<&Shown>) -> bool {
    let mut moving = false;
    let settings = app.session.view2d.clone();

    // Centered zoom preserves the anchor regardless of the canvas extent
    let unit = Rect::from_min_size(egui::Pos2::ZERO, vec2(1.0, 1.0));
    let image = shown.map(|shown| (super::viewport::image_view(app, unit, shown.size), Size::new(f64::from(shown.size[0]), f64::from(shown.size[1]))));
    let fit = app.ui.image_camera.fit;
    let mut body_acts = Vec::new();
    let mut trailing_acts = Vec::new();

    Bar::new(tr("2D view display"), BarKind::Options)
        .control_size(craft_theme::ControlSize::Sm)
        .pad(Pad::Control)
        .gap(Gap::Tight)
        .trailing(|ui, _| zoom_controls(ui, &mut trailing_acts, &settings, image, fit))
        .show(ui, |ui, _| {
            moving = crate::viewport_toolbar::Toolbar::Image.grip(ui, &mut app.ui.view_toolbars);
            channel_menu(ui, &mut body_acts, &settings.channel);

            // Keep disabled controls in place when isolating a channel
            let all_channels = settings.channel == "rgba";
            setting(ui, &mut body_acts, "checker-swatch", "Show Checkerboard", "checkerboard", settings.checkerboard, all_channels);
            setting(ui, &mut body_acts, "mc-rgb", "Consider image is alpha premultiplied.", "premultiplied", settings.premultiplied, all_channels);
            setting(ui, &mut body_acts, "mc-display", "Consider image in sRGB color space.", "srgb", settings.srgb, true);
        });

    let ppp = ui.ctx().pixels_per_point();
    let scheme = Env::of(ui).view().get::<craft_behavior::ZoomScheme>();
    for act in body_acts.into_iter().chain(trailing_acts) {
        match act {
            Act::View(parameters) => {
                app.run("view.2d", parameters);
            }
            Act::Fit => app.ui.image_camera = ImageCamera::default(),
            Act::Field(view) => app.ui.image_camera = ImageCamera::from_view(&view, false),
            Act::Zoom(command) => {
                let Some((mut view, document)) = image else { continue };
                command.apply(&mut view, &ViewTarget::new(document), None, ppp, &scheme);
                app.ui.image_camera = ImageCamera::from_view(&view, false);
            }
        }
    }

    moving
}

/// The channel button, an icon with a menu mark, and its menu of radio rows. The button is named for what it does and
/// reads as a combo box with the shown channel as its value.
fn channel_menu(ui: &mut Ui, acts: &mut Vec<Act>, current: &str) {
    let label = CHANNELS.iter().find(|(id, ..)| *id == current).map_or("RGB", |(_, label)| label);
    let name = tr("Channels shown");

    // The icon alone cannot identify the active channel
    let tooltip = trf("Channels shown: {channel}", &[("channel", &tr(label))]);
    let button = option_button(icon("mc-layers")).label(name).tooltip(tooltip).choice(tr(label));
    let opener = crate::toolbar::selectable_menu_tool(ui, button, current != "rgba").show(ui);

    // The measuring pass has no rows and would clear the open menu's keyboard shortcuts
    if !craft_ui::runtime::measure::effect(ui.ctx(), "2D channel menu") {
        return;
    }

    let mut picked = None;
    crate::toolbar::dropdown::values(ui, tr("Channels shown"), &opener.response, |ui| {
        for (id, label) in CHANNELS {
            if MenuItem::new(tr(label)).radio_mark(current == id).show(ui).ran {
                picked = Some(id);
            }
        }
    });

    if let Some(id) = picked {
        acts.push(Act::View(json!({"channel": id})));
    }
}

/// In reading order: tiling, sizing, Fit and 1:1; Zoom out, the zoom field and Zoom in; the zoom lock at the end. A rule
/// sets each group off from the next.
fn zoom_controls(ui: &mut Ui, acts: &mut Vec<Act>, settings: &materialcraft_engine::View2d, image: Option<(craft_behavior::CanvasView, Size)>, fit: bool) {
    let has_image = image.is_some();
    setting(ui, acts, "mc-grid", "Toggle repeated tiling on or off", "tiled", settings.tiled, true);
    setting(ui, acts, "physical-size", "Use the physical size to display the image", "physicalSize", settings.physical_size, true);

    // Pressing Fit again recomputes the fitted view
    let mut fitted = fit;
    let name = tr("Make the image fit in the view");
    option_toggle(name, &mut fitted, icon("mc-maximize")).tooltip(name).enabled(has_image).show(ui);
    if fitted != fit {
        acts.push(Act::Fit);
    }

    if option_button(icon("arrows-out-cardinal"))
        .label("1:1")
        .tooltip(tr("Reset the zoom by setting a 1:1 ratio between the image and the view."))
        .enabled(has_image)
        .show(ui)
        .clicked()
    {
        acts.push(Act::Zoom(ViewCommands::ActualPixels));
    }
    Divider::vertical().show(ui);

    if option_button(zoom_icon(ui, false)).label(tr("Zoom out")).tooltip(tr("Zoom out")).enabled(has_image).show(ui).clicked() {
        acts.push(Act::Zoom(ViewCommands::ZoomOut));
    }

    let (slot, _) = ui.allocate_exact_size(vec2(ZOOM_WIDTH, Env::of(ui).tokens.size.control.sm), Sense::hover());
    let field = ZoomField::new(tr("Zoom"), image.map(|(view, _)| view), image.map_or(Size::ZERO, |(_, document)| document)).show_at(ui, slot);
    if let Some(view) = field.view.value() {
        acts.push(Act::Field(*view));
    }

    if option_button(zoom_icon(ui, true)).label(tr("Zoom in")).tooltip(tr("Zoom in")).enabled(has_image).show(ui).clicked() {
        acts.push(Act::Zoom(ViewCommands::ZoomIn));
    }
    Divider::vertical().show(ui);

    // Keep a stable accessible name across lock states
    let name = tr("Maintain zoom");
    let tooltip = format!("{name}\n{}\n{}", tr("ON: Maintain pixel size"), tr("OFF: Keep the image size on screen"));
    let mut maintain = settings.maintain_zoom;
    let lock = if maintain { "mc-lock" } else { "mc-unlock" };
    option_toggle(name, &mut maintain, icon(lock)).tooltip(tooltip).show(ui);
    if maintain != settings.maintain_zoom {
        acts.push(Act::View(json!({"maintainZoom": maintain})));
    }
}

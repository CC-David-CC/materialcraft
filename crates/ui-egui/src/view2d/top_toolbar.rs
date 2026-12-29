//! The toolbar above the image: what is shown, where it goes, and which panels are open

use std::sync::Arc;

use crate::toolbar::{option_button, option_toggle};
use craft_behavior::IconId;
use craft_ui::buttons::{PopupMark, ToggleButton};
use craft_ui::contract::{Bind, PopupKind, Props as _, Show as _, ShowContainer as _};
use craft_ui::menu::MenuItem;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::commands::{ClipItem, ClipboardHandle};
use craft_ui::value_drag::Slider;
use egui::Ui;
use serde_json::json;

use super::output_choice::OutputChoice;
use super::shown::Shown;
use crate::MaterialCraftApp;
use crate::i18n::tr;

/// What a control of the bar asked for this pass, applied after the bar: the bar's body and its trailing group are
/// two closures, so neither holds the app.
enum Act {
    /// Run `view.2d` with these parameters.
    View(serde_json::Value),
    /// Choose a background image file.
    #[cfg(not(target_arch = "wasm32"))]
    Background,
    /// Save the shown image to a file.
    #[cfg(not(target_arch = "wasm32"))]
    Save,
    /// Put the shown image on the clipboard.
    Copy,
}

fn icon(name: &'static str) -> IconSpec<'static> {
    IconSpec::svg(IconId::new(name))
}

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, shown: Option<&Shown>) {
    let view = app.session.view2d.clone();
    let full_image = shown.is_some_and(|image| image.refining_to.is_none());
    let mut acts = Vec::new();

    crate::toolbar::section(ui, "2D view tools").show(ui, |ui, _| {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let name = tr("Background Image");
            if option_button(icon("mc-background")).label(name).tooltip(name).selected(view.background.is_some()).show(ui).clicked() {
                acts.push(Act::Background);
            }

            let save = tr("Save Image...");
            if option_button(icon("mc-save")).label(save).tooltip(save).enabled(full_image).show(ui).clicked() {
                acts.push(Act::Save);
            }
        }

        let copy = tr("Copy Image to Clipboard");
        if option_button(icon("mc-copy")).label(copy).tooltip(copy).enabled(full_image).show(ui).clicked() {
            acts.push(Act::Copy);
        }

        if let Some(parameters) = output_menu(ui, app, shown) {
            acts.push(Act::View(parameters));
        }

        // Only the Scene menu can enable UV display
        let mut uv = view.uv;
        let mut arrow = icon("chevron_down");
        if view.uv && crate::appearance::is_graphite(&craft_ui::runtime::env::Env::of(ui)) {
            arrow = arrow.data_color(craft_ui::style::rgba_color(crate::appearance::graphite::ACTIVE_GLYPH).into());
        }
        ToggleButton::new("UV", Bind::bound(&mut uv)).trailing_icon(arrow).tooltip("UV").enabled(view.uv).show(ui);
        if uv != view.uv {
            acts.push(Act::View(json!({"uv": uv})));
        }

        for (glyph, name, parameter, on) in
            [("mc-info", "Image Information", "information", view.information), ("mc-histogram", "Display Histogram", "histogram", view.histogram)]
        {
            let mut value = on;
            option_toggle(tr(name), &mut value, icon(glyph)).tooltip(tr(name)).show(ui);
            if value != on {
                acts.push(Act::View(json!({parameter: value})));
            }
        }
    });

    if view.background.is_some() {
        background_row(ui, &mut acts, view.background_mix);
    }

    for act in acts {
        match act {
            Act::View(parameters) => {
                app.run("view.2d", parameters);
            }
            #[cfg(not(target_arch = "wasm32"))]
            Act::Background => background_image(app),
            #[cfg(not(target_arch = "wasm32"))]
            Act::Save => super::save_image(app),
            Act::Copy => {
                copy_image(app, ui.ctx());
            }
        }
    }
}

/// Choose the image file to cross-fade with the picture
#[cfg(not(target_arch = "wasm32"))]
fn background_image(app: &mut MaterialCraftApp) {
    let dialog = craft_host::PickRequest::open("import").title(tr("Load Background Image")).filter("Images", materialcraft_engine::formats::IMAGE_EXTENSIONS);
    crate::native_dialogs::ask(app, dialog, crate::native_dialogs::Then::BackgroundImage);
}

/// Put the image on the clipboard as the view draws it; `None` when nothing was copied (no image, a refused buffer, a
/// clipboard that would not take it), each with a toast saying so.
pub(crate) fn copy_image(app: &mut MaterialCraftApp, context: &egui::Context) -> Option<serde_json::Value> {
    let snapshot = match super::copy_snapshot(app) {
        Ok(snapshot) => snapshot?,
        Err(message) => {
            app.toast(message.to_owned(), false);
            return None;
        }
    };

    let (result, output) = app.run_with_display_snapshot("view.2d.copyImage", json!({}), snapshot);
    let (width, height, pixels, premultiplied) = output?.into_image()?;

    let size = [width as usize, height as usize];
    let image = if premultiplied { egui::ColorImage::from_rgba_premultiplied(size, &pixels) } else { egui::ColorImage::from_rgba_unmultiplied(size, &pixels) };

    match ClipboardHandle::of(context).offer(&[ClipItem::Image(Arc::new(image))]) {
        Ok(_) => {
            app.toast(tr("Image copied to the clipboard"), false);
            result
        }
        Err(error) => {
            app.toast(format!("{}: {error}", tr("The image could not be copied")), true);
            None
        }
    }
}

/// Choose what the view shows: another output of the graph when an output node is shown, else another output of the
/// shown node. Returns the `view.2d` parameters of the row picked this pass.
fn output_menu(ui: &mut Ui, app: &MaterialCraftApp, shown: Option<&Shown>) -> Option<serde_json::Value> {
    let enabled = shown.is_some_and(|image| OutputChoice::available(app, image));
    let name = tr("Select output");

    // The icon draws its own arrow
    let opener = option_button(icon("output-pick")).label(name).tooltip(name).popup(PopupKind::Menu).popup_mark(PopupMark::None).enabled(enabled).show(ui);

    // Measuring the button must not clear the open menu's keyboard shortcuts and trigger another repaint
    if !craft_ui::runtime::measure::effect(ui.ctx(), "2D output menu") {
        return None;
    }

    let mut chosen = None;
    crate::toolbar::dropdown::values(ui, name, &opener.response, |ui| {
        let Some(shown) = shown.filter(|_| enabled) else { return };

        for choice in OutputChoice::all(app, shown) {
            if MenuItem::new(choice.label).radio_mark(choice.current).show(ui).ran {
                chosen = Some(choice.parameters);
            }
        }
    });

    chosen
}

/// The row under the toolbar while a background image is loaded: close it, load another, and the cross-fade between the
/// picture (left) and the background image (right) with the reset to the middle
fn background_row(ui: &mut Ui, acts: &mut Vec<Act>, mix: f32) {
    crate::toolbar::tools("Background image tools").show(ui, |ui, _| {
        let close = tr("Close");
        if option_button(icon("mc-close")).label(close).tooltip(close).show(ui).clicked() {
            acts.push(Act::View(json!({"background": serde_json::Value::Null})));
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let load = tr("Load Background Image");
            if option_button(icon("mc-folder")).label(load).tooltip(load).show(ui).clicked() {
                acts.push(Act::Background);
            }
        }

        let source = tr("Source Image");
        if option_button(icon("chevron_left")).label(source).tooltip(source).show(ui).clicked() {
            acts.push(Act::View(json!({"backgroundMix": 0.0})));
        }

        let mut value = f64::from(mix);
        let slider = Slider::new(Bind::bound(&mut value).reset(0.5), 0.0..=1.0).label(tr("Mix of the Source Image and the Background Image")).step(0.01);
        crate::widgets::slider_hover(ui, |ui| slider.show(ui));
        if (value - f64::from(mix)).abs() > f64::EPSILON {
            acts.push(Act::View(json!({"backgroundMix": value})));
        }

        let background = tr("Background Image");
        if option_button(icon("chevron_right")).label(background).tooltip(background).show(ui).clicked() {
            acts.push(Act::View(json!({"backgroundMix": 1.0})));
        }

        let reset = tr("Reset");
        if option_button(icon("mc-shuffle")).label(reset).tooltip(reset).show(ui).clicked() {
            acts.push(Act::View(json!({"backgroundMix": 0.5})));
        }
    });
}

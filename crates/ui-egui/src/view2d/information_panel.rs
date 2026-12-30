//! The Information panel: the pixel under the pointer and the pixel under the color sampler

use craft_behavior::IconId;
use craft_theme::Srgba;
use craft_ui::choice::Swatch;
use craft_ui::contract::{Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Divider, Icon, Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::primitives::IconSpec;
use craft_ui::style::{Ink, TypeRole};
use egui::Ui;
use serde_json::{Value, json};

use super::pixel_readout::PixelReadout;
use super::shown::Shown;
use super::shown_image::ShownImage;
use super::texel_probe::{POINTER, SAMPLER};
use super::texel_read::TexelRead;
use crate::MaterialCraftApp;
use crate::i18n::tr;

mod reading;
use reading::Reading;

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, shown: &Shown) {
    let mut remove_sampler = false;
    let hover = app.view2d.hover.map(|position| held_pixel(app, ui.ctx(), shown, position, POINTER));
    let sampler = app.session.view2d.sampler.map(|sampler| held_pixel(app, ui.ctx(), shown, PixelReadout::position(shown.size, sampler), SAMPLER));
    Stack::new().fill_width().show(ui, |ui, _| {
        ui.push_id("pointer", |ui| match &hover {
            Some(pixel) => {
                readout(ui, pixel, shown.levels, false, &app.session.view2d);
            }
            None => {
                Text::new(tr("Move the pointer over the image to read its pixels")).shade(Shade::Muted).show(ui);
            }
        });

        if let Some(sampler) = &sampler {
            Divider::horizontal().show(ui);
            ui.push_id("sampler", |ui| {
                remove_sampler = readout(ui, sampler, shown.levels, true, &app.session.view2d);
            });
        }
    });

    if remove_sampler {
        app.run("view.2d", json!({"sampler": Value::Null}));
    }
}

/// The readout of the displayed pixel `position` for the readout `slot`. While a device texel is on its way, the
/// slot keeps showing its last pixel of the same image, which names its own position, so the panel does not flicker
fn held_pixel(app: &mut MaterialCraftApp, ctx: &egui::Context, shown: &Shown, position: [u32; 2], slot: usize) -> Reading {
    let read = pixel(app, ctx, shown, position, slot);
    let held = &mut app.view2d.readouts[slot];
    match read {
        Reading::Ready(pixel) => {
            *held = Some((shown.key, pixel));
            Reading::Ready(pixel)
        }
        Reading::Pending => held.filter(|(key, _)| *key == shown.key).map_or(Reading::Pending, |(_, pixel)| Reading::Ready(pixel)),
        Reading::Failed => {
            *held = None;
            Reading::Failed
        }
    }
}

/// The readout of the displayed pixel `position` for the readout `slot`. A device image reads that one texel in the
/// background, so `Pending` until it arrives; only a texel the device cannot read falls back to the host pixels
fn pixel(app: &MaterialCraftApp, ctx: &egui::Context, shown: &Shown, position: [u32; 2], slot: usize) -> Reading {
    let image = match &shown.image {
        ShownImage::Host(image) => return Reading::Ready(PixelReadout::at(image, shown.size, position)),
        ShownImage::Device(image) => image,
    };
    let (position, texel) = PixelReadout::source_texel(image.size, shown.size, position);
    let wake = ctx.clone();
    let viewport = ctx.viewport_id();
    match app.view2d.probe.read(image, texel, slot, move || wake.request_repaint_of(viewport)) {
        TexelRead::Ready(color) => Reading::Ready(PixelReadout::of(position, shown.size, color, shown.image.is_gray())),
        TexelRead::Pending => Reading::Pending,
        TexelRead::Unavailable => match shown.image.host_or_request(ctx) {
            Some(host) => Reading::Ready(PixelReadout::at(host, shown.size, position)),
            None if shown.image.unreadable() => Reading::Failed,
            None => Reading::Pending,
        },
    }
}

/// One readout: its color, its columns and, for the sampler, a button that removes it. True when that button was clicked
fn readout(ui: &mut Ui, reading: &Reading, levels: Option<u32>, sampler: bool, view: &materialcraft_engine::View2d) -> bool {
    let mut remove = false;
    let name = if sampler { tr("The pixel under the color sampler") } else { tr("The pixel under the pointer") };

    Row::new().fill_width().show(ui, |ui, _| {
        Stack::new().show(ui, |ui, _| {
            if let Reading::Ready(readout) = reading {
                let color = readout.swatch(view);
                let color = Srgba::rgb(f32::from(color.r()) / 255.0, f32::from(color.g()) / 255.0, f32::from(color.b()) / 255.0);
                Swatch::new(name, color).read_only(true).tooltip(name).show(ui);
            }
            if sampler {
                Icon::new(IconSpec::svg(IconId::new("mc-picker")).ink(Ink::Muted)).show(ui);
                let button = crate::toolbar::option_button(IconId::new("mc-close")).label(tr("Remove the color sampler"));
                remove = clicked(&button.show(ui).response);
            }
        });
        let Reading::Ready(readout) = reading else {
            let text = if matches!(reading, Reading::Failed) { tr("The image could not be read from the GPU") } else { tr("Reading the pixel") };
            Text::new(text).shade(Shade::Muted).show(ui);
            return;
        };

        Row::new().fill_width().wrap(true).show(ui, |ui, _| {
            for lines in readout.columns(levels) {
                Stack::new().show(ui, |ui, _| {
                    for text in &lines {
                        Text::new(text.clone()).role(TypeRole::Mono).show(ui);
                    }
                });
            }
        });
    });

    remove
}

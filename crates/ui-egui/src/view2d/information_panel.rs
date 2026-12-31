//! The Information panel: the pixel under the pointer and the pixel under the color sampler

use std::sync::Arc;

use craft_behavior::{ColumnWidth, IconId};
use craft_theme::Srgba;
use craft_ui::choice::{Swatch, SwatchMetrics};
use craft_ui::contract::{Gap, Pad, PadEdges, Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Icon, Shade, Text};
use craft_ui::layout::CellAlign;
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Env;
use craft_ui::style::{Ink, StyleCx, TypeRole};
use egui::Ui;
use serde_json::{Value, json};

use super::pixel_readout::PixelReadout;
use super::shown::Shown;
use super::shown_image::ShownImage;
use super::texel_probe::{POINTER, SAMPLER};
use super::texel_read::TexelRead;
use crate::MaterialCraftApp;
use crate::appearance::dialog;
use crate::i18n::tr;

mod reading;
use reading::Reading;

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, shown: &Shown) {
    app.view2d.information_viewport = ui.ctx().viewport_id();
    let mut remove_sampler = false;
    let hover = app.view2d.hover.map(|position| held_pixel(app, ui.ctx(), shown, position, POINTER));
    let sampler = app.session.view2d.sampler.map(|sampler| held_pixel(app, ui.ctx(), shown, PixelReadout::position(shown.size, sampler), SAMPLER));

    // Align both swatches even while a pixel is loading
    let env = Env::of(ui);
    let edge = env.tokens.stroke.thin;
    let swatch = SwatchMetrics::of(&StyleCx::of_env(ui.ctx(), &env));
    let rail = swatch.width + env.tokens.space.gap.section + edge;
    let sections = dialog::sections().pad(Pad::Dialog).pad_edges(PadEdges::Block).show(ui, |ui, _| {
        readout(ui, hover.as_ref(), shown.levels, false, &app.session.view2d, rail);

        if let Some(sampler) = &sampler {
            dialog::separator(ui);
            remove_sampler = readout(ui, Some(sampler), shown.levels, true, &app.session.view2d, rail);
        }
    });

    // Use the visible height so the divider stays fixed while the content scrolls
    let body = sections.output.rect.shrink(env.tokens.space.pad.dialog);
    if body.width() > rail && ui.clip_rect().is_positive() {
        let x = if env.direction.is_rtl() { body.right() - rail } else { body.left() + rail - edge };
        let line = egui::Rect::from_x_y_ranges(x..=x + edge, ui.clip_rect().y_range());
        ui.painter().rect_filled(line, 0, crate::appearance::panel_divider(&env));
    }

    if remove_sampler {
        app.run("view.2d", json!({"sampler": Value::Null}));
    }
}

/// Keep the previous reading during a device request only while its coordinates still apply.
fn held_pixel(app: &mut MaterialCraftApp, ctx: &egui::Context, shown: &Shown, position: [u32; 2], slot: usize) -> Reading {
    let read = pixel(app, ctx, shown, position, slot);
    let held = &mut app.view2d.readouts[slot];

    match read {
        Reading::Ready(pixel) => {
            *held = Some((shown.key, shown.size, pixel));
            Reading::Ready(pixel)
        }
        Reading::Pending => {
            held.filter(|(key, size, _)| *key == shown.key && *size == shown.size).map_or(Reading::Pending, |(_, _, pixel)| Reading::Ready(pixel))
        }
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

    let wake = ctx.clone();
    let viewport = ctx.viewport_id();

    match app.view2d.probe.read(image, shown.size, position, slot, move || wake.request_repaint_of(viewport)) {
        TexelRead::Ready(at, color) => Reading::Ready(PixelReadout::of(at, shown.size, color, shown.image.is_gray())),
        TexelRead::Pending => Reading::Pending,
        TexelRead::Unavailable => match shown.image.host_or_request(ctx) {
            Some(host) => Reading::Ready(PixelReadout::at(host, shown.size, position)),
            None if shown.image.unreadable() => Reading::Failed,
            None => Reading::Pending,
        },
    }
}

/// One readout: its color, its columns and, for the sampler, a button that removes it. True when that button was clicked
fn readout(ui: &mut Ui, reading: Option<&Reading>, levels: Option<u32>, sampler: bool, view: &materialcraft_engine::View2d, rail: f32) -> bool {
    let swatch = ColumnWidth::Fixed(rail);
    let values = ColumnWidth::fill(1.0);
    let columns = if sampler { vec![swatch, values, ColumnWidth::Content] } else { vec![swatch, values] };
    let mut remove = false;
    let name = if sampler { tr("The pixel under the color sampler") } else { tr("The pixel under the pointer") };

    let grid = Grid::of_columns(columns).id_salt(sampler).fill_width().gap(Gap::Section).cells(CellAlign::Top);
    grid.pad(Pad::Dialog).pad_edges(PadEdges::Inline).show(ui, |ui, _| {
        Stack::new().show(ui, |ui, _| {
            if let Some(Reading::Ready(readout)) = reading {
                let color = readout.swatch(view);
                let color = Srgba::rgb(f32::from(color.r()) / 255.0, f32::from(color.g()) / 255.0, f32::from(color.b()) / 255.0);
                Swatch::new(name, color).read_only(true).tooltip(name).show(ui);
            }
            if sampler {
                Icon::new(IconSpec::svg(IconId::new("mc-picker")).ink(Ink::Muted)).show(ui);
            }
        });

        if let Some(Reading::Ready(readout)) = reading {
            Row::new().fill_width().gap(Gap::Section).wrap(true).show(ui, |ui, _| {
                // Share the formatted text across the stack's layout passes
                for lines in readout.columns::<Arc<str>>(levels) {
                    Stack::new().show(ui, |ui, _| {
                        for text in &lines {
                            Text::new(Arc::clone(text)).role(TypeRole::Mono).show(ui);
                        }
                    });
                }
            });
        } else {
            let text = match reading {
                None => tr("Move the pointer over the image to read its pixels"),
                Some(Reading::Failed) => tr("The image could not be read from the GPU"),
                _ => tr("Reading the pixel"),
            };
            Text::new(text).shade(Shade::Muted).show(ui);
        }

        if sampler {
            let label = tr("Remove the color sampler");
            let button = crate::toolbar::option_button(IconId::new("mc-close")).label(label).tooltip(label);
            remove = clicked(&button.show(ui).response);
        }
    });

    remove
}

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_engine::core::OutputFormat;
    use materialcraft_engine::image::Kind;
    use materialcraft_engine::nodes::atomic::MaterialImage;

    #[test]
    fn a_pending_read_does_not_restore_coordinates_from_a_larger_preview() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let node = app.session.graph_mut().unwrap().add_node("uniform", [0.0; 2]);
        let image = MaterialImage::new([4; 2], Kind::Color, OutputFormat::U16, Arc::new(crate::lost_plane::LostPlane), || None);
        let shown = Shown { node, image: ShownImage::Device(Arc::new(image)), size: [4; 2], key: 1, refining_to: None, draft: false, levels: None, bits: "16" };
        let previous_size = [8; 2];
        let previous = PixelReadout::of([6, 0], previous_size, [1.0; 4], false);
        app.view2d.readouts[POINTER] = Some((shown.key, previous_size, previous));

        let read = held_pixel(&mut app, &egui::Context::default(), &shown, [0, 0], POINTER);

        assert!(matches!(read, Reading::Pending));
    }
}

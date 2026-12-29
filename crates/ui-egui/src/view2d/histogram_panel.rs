//! The Histogram panel: the plot with its selectable range, and what the image and the selection hold

use crate::toolbar::dropdown::Picker as _;
use craft_behavior::{ColumnWidth, IconId};
use craft_imaging::ui::histogram::{ChannelColor, Histogram as Plot, HistogramData, HistogramScale, LevelRange, PlotHeight};
use craft_ui::buttons::ToggleButton;
use craft_ui::contract::{Bind, Entry, Gap, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::style::{DataChannel, TypeRole};
use egui::Ui;
use materialcraft_engine::HistogramChannel;
use serde_json::{Value, json};

use super::histogram::{BINS, Histogram, column, level};
use super::shown::Shown;
use crate::MaterialCraftApp;
use crate::i18n::{tr, trf};

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, shown: &Shown) {
    let channel = if shown.image.is_gray() { HistogramChannel::Luminance } else { app.session.view2d.histogram_channel };

    // The panel distinguishes pending readback from a lost device
    let counted = counted(app, ui.ctx(), shown, channel);
    let missing = counted.is_none().then(|| if shown.image.unreadable() { tr("The image could not be read from the GPU") } else { tr("Reading the image") });
    let histogram = counted.unwrap_or_else(|| {
        let series = if channel == HistogramChannel::Rgb { 3 } else { 1 };
        Histogram { series: vec![[0; BINS]; series], pixels: 0, used: [0.0, 0.0] }
    });
    let bits = if app.session.view2d.histogram_bits == 0 { shown.histogram_bits() } else { app.session.view2d.histogram_bits };
    let sqrt = app.session.view2d.histogram_sqrt;
    let selection = app.session.view2d.histogram_selection;

    let data = match &histogram.series[..] {
        [one] => HistogramData::tone(&one[..], ChannelColor::Channel(DataChannel::Luma)),
        [red, green, blue] => HistogramData::rgb([&red[..], &green[..], &blue[..]]),
        _ => HistogramData::tone(&[0_u32; 0][..], ChannelColor::Channel(DataChannel::Luma)),
    };
    let data = if sqrt { data.scale(HistogramScale::Sqrt) } else { data };

    let given = selection.map(|[low, high]| LevelRange::new(column(low) as f32, column(high) as f32));
    let used = LevelRange::new(column(histogram.used[0]) as f32, column(histogram.used[1]) as f32);
    let mut picked = None;
    let mut channel_pick = None;
    let mut bits_pick = None;
    let mut sqrt_pick = None;

    // Reserve room for both the plot and the readouts in a wide dock. In a split
    // dock, put the readouts below the plot so the range remains easy to drag.
    const SIDE_BY_SIDE_CONTROLS: f32 = 16.0;
    let wide = ui.available_width() >= craft_ui::runtime::env::Env::of(ui).tokens.size.control.md * SIDE_BY_SIDE_CONTROLS;
    let mut plot = |ui: &mut Ui, height| {
        let plot = Plot::new(tr("Histogram plot"), &data).height(height).selection(Bind::given(given)).used(used).show(ui);
        if let Some(now) = plot.selection.value() {
            picked = Some(*now);
        }
    };

    let mut details = |ui: &mut Ui| {
        let channels: &[HistogramChannel] = if shown.image.is_gray() { &[HistogramChannel::Luminance] } else { &HistogramChannel::ALL };
        let entries: Vec<Entry<usize>> = channels.iter().enumerate().map(|(at, each)| Entry::new(at, tr(each.label()).to_string())).collect();
        let at = channels.iter().position(|each| *each == channel).unwrap_or(0);
        let pick = Select::new(tr("Histogram channel"), Bind::given(at), &entries).show_picker(ui);
        channel_pick = pick.value().and_then(|at| channels.get(*at).copied());

        match missing {
            Some(missing) => {
                Text::new(missing).shade(Shade::Muted).show(ui);
            }
            None => statistics(ui, &histogram, selection, bits),
        }

        Row::new().gap(Gap::Section).show(ui, |ui, _| {
            let sizes = [8_u32, 16, 32];
            let entries: Vec<Entry<u32>> = sizes.iter().map(|each| Entry::new(*each, bits_label(*each))).collect();
            let pick = Select::new(tr("Histogram bit depth"), Bind::given(bits), &entries).show_picker(ui);
            bits_pick = pick.value().copied();

            // The check distinguishes the active scale when both states use the accent.
            sqrt_pick = ToggleButton::new(tr("Sqrt"), Bind::given(sqrt))
                .variant(crate::toolbar::ACCENT_TOGGLE)
                .on_icon(IconId::new("check"))
                .tooltip(tr("Plot the square root of the counts, so small counts stay visible"))
                .show(ui)
                .value()
                .copied();
        });
    };

    if wide {
        Row::new().fill().gap(Gap::Section).show(ui, |ui, _| {
            Stack::new().fill().show(ui, |ui, _| plot(ui, PlotHeight::Fill));
            Stack::new().show(ui, |ui, _| details(ui));
        });
    } else {
        crate::appearance::dialog::sections().show(ui, |ui, _| {
            plot(ui, PlotHeight::Standard);
            details(ui);
        });
    }

    if let Some(range) = picked {
        let fractions = range.map(|range| [fraction(range.start), fraction(range.end)]);
        app.run("view.2d", json!({"histogramSelection": fractions.map_or(Value::Null, |pair| json!(pair))}));
    }
    if let Some(channel) = channel_pick {
        app.run("view.2d", json!({"histogramChannel": channel.id()}));
    }
    if let Some(bits) = bits_pick {
        app.run("view.2d", json!({"histogramBits": bits}));
    }
    if let Some(sqrt) = sqrt_pick {
        app.run("view.2d", json!({"histogramSqrt": sqrt}));
    }
}

/// A level of the plot as a fraction of the range, the inverse of [`column`]
fn fraction(level: f32) -> f32 {
    level / (BINS - 1) as f32
}

/// The histogram of the shown image, counted once per image and channel. A device image counts once its host pixels
/// arrive, read back in the background while the panel is open; until then `None`
fn counted(app: &mut MaterialCraftApp, ctx: &egui::Context, shown: &Shown, channel: HistogramChannel) -> Option<Histogram> {
    let key = shown.key ^ (channel as u64 + 1).wrapping_mul(0x5851_f42d_4c95_7f2d);
    match &app.view2d.histogram {
        Some((cached, histogram)) if *cached == key => Some(histogram.clone()),
        _ => {
            let histogram = Histogram::of(shown.image.host_or_request(ctx)?, channel);
            app.view2d.histogram = Some((key, histogram.clone()));
            Some(histogram)
        }
    }
}

/// What the image and the selection hold, as label and value rows
fn statistics(ui: &mut Ui, histogram: &Histogram, selection: Option<[f32; 2]>, bits: u32) {
    let range = |low: f32, high: f32| format!("{}; {}", level(low, bits), level(high, bits));
    let selected = selection.map(|range| histogram.selected(range));
    let share = selected.map_or(0.0, |selected| selected.pixels as f64 * 100.0 / histogram.pixels.max(1) as f64);
    let lines = [
        (tr("Selected pixels"), format!("{} ({share:.2}%)", selected.map_or(0, |selected| selected.pixels))),
        (tr("Selected range"), selection.map_or_else(|| "-".to_string(), |[low, high]| range(low, high))),
        (tr("Selected max"), selected.map_or(0, |selected| selected.largest).to_string()),
        (tr("Pixels"), histogram.pixels.to_string()),
        (tr("Range"), range(0.0, 1.0)),
        (tr("Used range"), range(histogram.used[0], histogram.used[1])),
    ];
    Grid::new(&[ColumnWidth::Content, ColumnWidth::Content]).show(ui, |ui, _| {
        for (label, value) in &lines {
            Text::new(trf("{label}:", &[("label", label)])).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            Text::new(value.clone()).role(TypeRole::Caption).show(ui);
        }
    });
}

fn bits_label(bits: u32) -> String {
    format!("{bits} {}", tr("bits"))
}

#[cfg(test)]
mod gated_plane;

#[cfg(test)]
mod tests {
    use super::gated_plane::GatedPlane;
    use super::*;
    use std::sync::Arc;

    use materialcraft_engine::core::{NodeId, OutputFormat};
    use materialcraft_engine::image::Kind;
    use materialcraft_engine::nodes::atomic::MaterialImage;

    use crate::view2d::shown_image::ShownImage;

    fn device_shown(plane: Arc<GatedPlane>, key: u64) -> (Arc<MaterialImage>, Shown) {
        let image = Arc::new(MaterialImage::new([4, 4], Kind::Gray, OutputFormat::F32, plane, || None));
        let shown = Shown {
            node: NodeId(0),
            image: ShownImage::Device(Arc::clone(&image)),
            size: [4; 2],
            key,
            levels: None,
            bits: "32",
            refining_to: None,
            draft: false,
        };
        (image, shown)
    }

    #[test]
    fn the_histogram_of_a_device_image_waits_for_its_pixels_instead_of_counting_none() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let ctx = egui::Context::default();
        let plane = Arc::new(GatedPlane::default());
        let (image, shown) = device_shown(Arc::clone(&plane), 1);

        let gate = plane.gate.lock().unwrap();
        assert!(counted(&mut app, &ctx, &shown, HistogramChannel::Luminance).is_none(), "an empty count while the pixels are on their way");
        assert!(!shown.image.unreadable());
        drop(gate);

        // Wait for the readback already requested by the panel
        image.host();
        assert_eq!(counted(&mut app, &ctx, &shown, HistogramChannel::Luminance).map(|histogram| histogram.pixels), Some(16));

        let (lost, shown) = device_shown(Arc::new(GatedPlane { lost: true, ..GatedPlane::default() }), 2);
        assert!(lost.host().is_none());
        assert!(counted(&mut app, &ctx, &shown, HistogramChannel::Luminance).is_none() && shown.image.unreadable(), "a lost readback is not pending");
    }
}

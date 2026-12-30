use crate::toolbar::dropdown::Picker as _;
use craft_behavior::value::{EditEvent, EditEvents, Mixed};
use craft_imaging::ui::adjust::{Levels, LevelsEditor, LevelsFields, LevelsPart};
use craft_imaging::ui::histogram::{ChannelColor, HistogramData};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::display::{Shade, Text};
use craft_ui::style::DataChannel;
use egui::Ui;
use materialcraft_engine::HistogramChannel;
use materialcraft_engine::core::{Node, NodeId, Value};
use materialcraft_engine::eval::NodeOutput;
use materialcraft_engine::image::{Image, Kind};
use serde_json::json;
use std::sync::Arc;

use crate::MaterialCraftApp;
use crate::edit_commit;
use crate::i18n::tr;

/// Histogram bins (one per 8-bit level)
pub const BINS: usize = 256;

/// The parameters of the five handles, in the order of [`settings`] and [`PARTS`].
const IDS: [&str; 5] = ["in_low", "in_mid", "in_high", "out_low", "out_high"];

/// The editor's parts, in the order of [`IDS`].
const PARTS: [LevelsPart; 5] = [LevelsPart::InBlack, LevelsPart::Gamma, LevelsPart::InWhite, LevelsPart::OutBlack, LevelsPart::OutWhite];

/// The range the stored mid value is kept in, as a drag kept it.
const MID_RANGE: (f32, f32) = (0.01, 0.99);

/// Histograms of an image's values in 0..1, clamped: one for a gray image, else R, G and B
pub fn histogram(image: &Image) -> Vec<[u32; BINS]> {
    crate::view2d::channel_bins(image, HistogramChannel::Rgb)
}

fn component(channel: HistogramChannel) -> Option<usize> {
    match channel {
        HistogramChannel::Red => Some(0),
        HistogramChannel::Green => Some(1),
        HistogramChannel::Blue => Some(2),
        HistogramChannel::Alpha => Some(3),
        _ => None,
    }
}

fn bands(n: &Node, id: &str) -> [f32; 4] {
    let default = match id {
        "in_mid" => 0.5,
        "in_high" | "out_high" => 1.0,
        _ => 0.0,
    };
    n.params.get(id).and_then(Value::as_vec4).unwrap_or([default; 4])
}

fn settings(n: &Node, channel: HistogramChannel) -> [f32; 5] {
    IDS.map(|id| {
        let v = bands(n, id);
        component(channel).map_or_else(|| (v[0] + v[1] + v[2]) / 3.0, |i| v[i])
    })
}

/// The five scalar levels, using the first band for a per-channel setting.
pub fn values(n: &Node) -> [f32; 5] {
    settings(n, HistogramChannel::Red)
}

fn set_band(mut bands: [f32; 4], channel: HistogramChannel, value: f32) -> Value {
    if let Some(i) = component(channel) {
        bands[i] = value;
    } else {
        bands[..3].fill(value);
    }
    Value::Float4(bands)
}

/// The editor's gamma for a stored mid value: the reciprocal of the exponent the Levels node raises to
/// (`levels_fn`), so the editor's `transfer_at` draws the curve the node cooks.
fn gamma_of(mid: f32) -> f64 {
    let mid = f64::from(mid.clamp(MID_RANGE.0, MID_RANGE.1));
    if mid <= 0.5 { 9.0 - 16.0 * mid } else { 1.0 / (16.0 * mid - 7.0) }
}

/// The stored mid value of an editor gamma: the inverse of [`gamma_of`], kept in the range a drag kept it in.
fn mid_of(gamma: f64) -> f32 {
    let mid = if gamma >= 1.0 { (9.0 - gamma) / 16.0 } else { (1.0 / gamma + 7.0) / 16.0 };
    (mid as f32).clamp(MID_RANGE.0, MID_RANGE.1)
}

/// The histogram of what feeds the node's input, computed once per cooked result.
fn input_histogram(app: &mut MaterialCraftApp, ui: &Ui, node: NodeId, channel: HistogramChannel) -> Option<Arc<HistogramData>> {
    let graph = app.session.graph().ok()?;
    let connection = graph.input_of(node, "input")?;
    let port = app.session.output_ports(connection.from).iter().position(|port| *port == connection.from_port)?;
    let result = app.session.cooked.nodes.get(&connection.from)?;
    let output = result.outputs.get(port)?;
    let key = (result.key, port, channel);
    if let Some(data) = app.levels_histograms.get(&key) {
        return Some(data.clone());
    }

    let ink = ChannelColor::Channel(match channel {
        HistogramChannel::Red => DataChannel::Red,
        HistogramChannel::Green => DataChannel::Green,
        HistogramChannel::Blue => DataChannel::Blue,
        _ => DataChannel::Luma,
    });
    let host = |image: &Image| {
        let bins = crate::view2d::channel_bins(image, channel);
        match bins.as_slice() {
            [r, g, b] => Some(HistogramData::rgb([&r[..], &g[..], &b[..]])),
            [one] => Some(HistogramData::tone(&one[..], ink)),
            _ => None,
        }
    };
    let data = if let NodeOutput::Device(image) = output {
        let wake = || {
            let (ctx, viewport) = (ui.ctx().clone(), ui.ctx().viewport_id());
            move || ctx.request_repaint_of(viewport)
        };
        if image.kind == Kind::Gray || matches!(channel, HistogramChannel::Rgb | HistogramChannel::Red | HistogramChannel::Green | HistogramChannel::Blue) {
            image.request_histogram(wake());
            if !image.histogram_unavailable() {
                let bins = image.ready_histogram()?;
                if channel == HistogramChannel::Rgb
                    && let [r, g, b, ..] = bins
                {
                    Some(HistogramData::rgb([&r[..], &g[..], &b[..]]))
                } else {
                    let at = if image.kind == Kind::Gray { 0 } else { component(channel)? };
                    Some(HistogramData::tone(&bins.get(at)?[..], ink))
                }
            } else {
                image.request_host(wake());
                host(image.ready_host()?)
            }
        } else {
            image.request_host(wake());
            host(image.ready_host()?)
        }
    } else {
        host(output.ready_image()?)
    };
    let data = Arc::new(data?);

    // Evict obsolete cook results on a cache miss
    app.levels_histograms.retain(|(cooked, _, _), _| app.session.cooked.nodes.values().any(|live| live.key == *cooked));
    app.levels_histograms.insert(key, data.clone());
    Some(data)
}

/// The value of `part` in `levels`, as the node stores it.
fn part_value(levels: &Levels, part: LevelsPart) -> f32 {
    match part {
        LevelsPart::InBlack => levels.in_black as f32,
        LevelsPart::Gamma => mid_of(levels.gamma),
        LevelsPart::InWhite => levels.in_white as f32,
        LevelsPart::OutBlack => levels.out_black as f32,
        _ => levels.out_white as f32,
    }
}

/// Whether the gesture the events describe moves `part` away from `current`: an update that differs, or a commit or
/// set whose end differs from its start. A part the gesture did not touch sends nothing, so one drag does not rerun
/// the command for the other four.
fn moves(events: &EditEvents<Levels>, part: LevelsPart, current: f32) -> bool {
    let differs = |a: f32, b: f32| (a - b).abs() > 1e-6;
    events.iter().any(|event| match event {
        EditEvent::Update { value, .. } => differs(part_value(value, part), current),
        EditEvent::Commit { before, after, .. } | EditEvent::Set { before, after, .. } => match before {
            Mixed::Same(before) => differs(part_value(before, part), part_value(after, part)),
            Mixed::Mixed => differs(part_value(after, part), current),
        },
        EditEvent::Cancel { before: Some(Mixed::Same(before)), .. } => differs(part_value(before, part), current),
        _ => false,
    })
}

/// The editor for Levels node `n`
pub fn show(app: &mut MaterialCraftApp, ui: &mut Ui, n: &Node) {
    let mut channel = app.controls_for(n.id).histogram_channel;
    let choices: Vec<_> = HistogramChannel::ALL.into_iter().map(|c| craft_ui::contract::Entry::new(c, tr(c.label()))).collect();
    let _ = craft_ui::pickers::Select::new(tr("Histogram channel"), Bind::bound(&mut channel), &choices).show_picker(ui);
    app.controls_for(n.id).histogram_channel = channel;
    let mut current = settings(n, channel);
    if crate::cook::preview_ready(app)
        && let Some(cooked) = app.session.cooked.nodes.get(&n.id).filter(|r| r.error.is_none())
    {
        for (target, id) in current.iter_mut().zip(IDS) {
            if (n.functions.contains_key(id) || n.bindings.contains_key(id))
                && let Some(v) = cooked.parameters.get(id).and_then(Value::as_vec4)
            {
                *target = component(channel).map_or_else(|| (v[0] + v[1] + v[2]) / 3.0, |index| v[index]);
            }
        }
    }
    let levels = Levels::new(f64::from(current[0]), gamma_of(current[1]), f64::from(current[2]), f64::from(current[3]), f64::from(current[4]));
    let data = input_histogram(app, ui, n.id, channel);
    let mut editor = LevelsEditor::new(tr("Levels"), Bind::given(levels))
        .range(0.0..=1.0)
        .step(0.001)
        // Four steps of 0.001 keep the input ends 0.004 apart
        .min_gap(4.0)
        .gamma_range(gamma_of(MID_RANGE.1)..=gamma_of(MID_RANGE.0))
        .fields(LevelsFields::Never)
        .transfer();

    // Handles of parameters driven by an input or a function are left alone
    for (part, id) in PARTS.into_iter().zip(IDS) {
        if n.bindings.contains_key(id) || n.functions.contains_key(id) {
            editor = editor.locked(part);
        }
    }
    if let Some(data) = &data {
        editor = editor.histogram(data);
    }
    let events = editor.show(ui).edit.events;

    // Either driven endpoint prevents an atomic swap
    let driven = ["out_low", "out_high"].iter().any(|id| n.bindings.contains_key(*id) || n.functions.contains_key(*id));
    let invert = ui.add_enabled_ui(!driven, |ui| crate::properties::action_button(ui, tr("Invert output")).show(ui).clicked()).inner;
    if invert {
        app.run("graph.node.levels.invert", json!({"id": n.id.0}));
    }

    // Fitting requires an image and two undriven input ends
    let input_driven = ["in_low", "in_high"].iter().any(|id| n.bindings.contains_key(*id) || n.functions.contains_key(*id));
    let connected = app.session.graph().ok().and_then(|graph| graph.input_of(n.id, "input")).is_some();
    let auto = ui.add_enabled_ui(connected && !input_driven, |ui| crate::properties::action_button(ui, tr("Auto level")).show(ui).clicked()).inner;
    if auto {
        app.run("graph.node.levels.auto", json!({"id": n.id.0}));
    }
    if data.is_none() {
        let message = if connected { "The input histogram is unavailable" } else { "Connect an input to see its histogram" };
        let _ = Text::new(tr(message)).shade(Shade::Muted).show(ui);
    }

    // A gesture's start closes the previous undo step whichever part it moves
    if events.iter().any(|event| matches!(event, EditEvent::Begin { .. })) {
        app.session.finish_edit();
    }
    for (part, id) in writes(n, &levels, &events) {
        let part_events = events.clone().map(|levels| part_value(&levels, part));
        let _ =
            edit_commit::send(app, &part_events, "graph.node.param", |value| json!({"id": n.id.0, "param": id, "value": set_band(bands(n,id),channel,*value)}));
    }
}

/// The parts the gesture moves and their parameters. `shown` is the value the editor started from, so each part is
/// compared in the editor's own representation (a stored mid of 0 shows as 0.01 and is not a move). Parameters driven by
/// an input or a function are never written: writing one would drop its function.
fn writes(n: &Node, shown: &Levels, events: &EditEvents<Levels>) -> Vec<(LevelsPart, &'static str)> {
    PARTS
        .into_iter()
        .zip(IDS)
        .filter(|(_, id)| !n.bindings.contains_key(*id) && !n.functions.contains_key(*id))
        .filter(|(part, _)| moves(events, *part, part_value(shown, *part)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use materialcraft_engine::nodes::atomic::levels_fn;

    #[test]
    fn histogram_counts_every_value_once_per_channel() {
        let gray = Image::gray(4, 4, |x, _| x as f32 / 3.0);
        let h = histogram(&gray);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].iter().sum::<u32>(), 16);
        assert_eq!((h[0][0], h[0][85], h[0][170], h[0][255]), (4, 4, 4, 4));
        let color = Image::filled(2, 2, Kind::Color, [2.0, f32::NAN, -1.0, 0.5]);
        let h = histogram(&color);
        assert_eq!(h.len(), 3);
        // Out of range and NaN values land in the end bins
        assert_eq!((h[0][255], h[1][0], h[2][0]), (4, 4, 4));
    }

    #[test]
    fn histogram_handle_edits_touch_only_the_selected_bands() {
        let mut node = Node::new(NodeId(1), "levels", [0.0; 2]);
        let original = [0.1, 0.2, 0.3, 0.4];
        node.params.insert("out_low".into(), Value::Float4(original));

        assert!((settings(&node, HistogramChannel::Luminance)[3] - 0.2).abs() < 1e-6);
        assert_eq!(set_band(original, HistogramChannel::Luminance, 0.7), Value::Float4([0.7, 0.7, 0.7, 0.4]));
        assert_eq!(set_band(original, HistogramChannel::Red, 0.7), Value::Float4([0.7, 0.2, 0.3, 0.4]));
        assert_eq!(set_band(original, HistogramChannel::Alpha, 0.7), Value::Float4([0.1, 0.2, 0.3, 0.7]));
    }

    #[test]
    fn a_drag_writes_only_the_parts_it_moves() {
        use craft_behavior::value::GestureId;
        let mut node = Node::new(NodeId(1), "levels", [0.0, 0.0]);

        // A stored mid of 0 shows as 0.01: dragging output white must not write it back
        node.params.insert("in_mid".into(), Value::Float(0.0));
        let current = settings(&node, HistogramChannel::Luminance);
        let shown = Levels::new(f64::from(current[0]), gamma_of(current[1]), f64::from(current[2]), f64::from(current[3]), f64::from(current[4]));
        let mut dragged = shown;
        dragged.out_white = 0.7;
        let mut events = EditEvents::new();
        events.push(EditEvent::update(GestureId::new(1), dragged));

        assert_eq!(writes(&node, &shown, &events), vec![(LevelsPart::OutWhite, "out_high")]);

        // A function-driven parameter is never written, even when the gesture moves it
        node.functions.insert("out_high".into(), Default::default());

        assert!(writes(&node, &shown, &events).is_empty());
    }

    #[test]
    fn levels_curve_matches_the_engine_cook() {
        for mid in [0.1f32, 0.5, 0.9] {
            let mut node = Node::new(NodeId(1), "levels", [0.0, 0.0]);
            node.params.insert("in_mid".into(), Value::Float(mid));
            node.params.insert("in_low".into(), Value::Float(0.1));
            node.params.insert("in_high".into(), Value::Float(0.8));
            let [low, mid_value, high, out_low, out_high] = settings(&node, HistogramChannel::Luminance);
            let levels = Levels::new(f64::from(low), gamma_of(mid_value), f64::from(high), f64::from(out_low), f64::from(out_high));
            for step in 0..=10 {
                let x = step as f32 / 10.0;
                let drawn = levels.transfer_at(f64::from(x));
                let cooked = f64::from(levels_fn(x, low, mid_value, high, out_low, out_high));

                assert!((drawn - cooked).abs() < 1e-4, "mid {mid} at {x}: drawn {drawn}, cooked {cooked}");
            }
            assert!((mid_of(gamma_of(mid)) - mid).abs() < 1e-4);
        }
    }
}

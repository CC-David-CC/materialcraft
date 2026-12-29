//! The literal editor of one node parameter, a framework control per value type. Every edit goes through
//! `edit_commit::send`, so one gesture is one undo step.

mod curve_controls;
use super::caption::{caption, line, marked};
use crate::toolbar::dropdown::Picker as _;
use crate::view3d::property_colors::{self, Channels};
use crate::{MaterialCraftApp, i18n::tr};
use craft_behavior::IconId;
use craft_behavior::value::{EditEvent, EditEvents, GestureId};
use craft_color_ui::ui::gradient::{ColorStop, GradientEditor, GradientStops, StopRef, StopRows, StopRules};
use craft_imaging::ui::histogram::ChannelColor;
use craft_imaging::ui::{Curve as CurveShape, CurveChannel, CurveEditor, PointHandles};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::Text;
use craft_ui::form::{FieldDecimals, SliderField, SliderFieldLayout};
use craft_ui::layout_components::Stack;
use craft_ui::pickers::Select;
use craft_ui::runtime::env::UnitKind;
use craft_ui::text::TextField;
use craft_ui::value_drag::{AngleDial, AngleOrientation};
use egui::Ui;
use materialcraft_engine::GraphTarget;
use materialcraft_engine::core::{Curve, CurvePoint, Gradient, GradientKey, NodeId, Value};
use materialcraft_engine::nodes::ParameterDefinition;
use serde_json::{Value as JsonValue, json};

/// The top level of a curve's input and output in the editor: the engine's `0..1` scaled to whole levels.
const CURVE_LEVELS: u32 = 1000;
/// The most points a curve holds; the engine has no cap, so this is far above any curve a person draws.
const CURVE_MAX_POINTS: usize = 4096;
/// The widest span of a float range that still shows a decimal place per tenth; a wider one shows one decimal, a
/// narrower one three.
const COARSE_SPAN: f64 = 20.0;

/// Where a parameter row's edits go: the events, each carrying the parameter's value as `graph.node.param` takes it.
pub(crate) type Sender<'s> = &'s mut dyn FnMut(&mut MaterialCraftApp, &EditEvents<JsonValue>);

/// Hands `events` to `out`, `value` turning an event's value into the JSON a parameter takes.
fn send<T: Clone>(app: &mut MaterialCraftApp, out: Sender<'_>, events: &EditEvents<T>, value: impl Fn(&T) -> JsonValue) {
    if !events.is_empty() {
        out(app, &events.clone().map(|shown| value(&shown)));
    }
}

/// The editor's `shown` points (in `level` units) as an engine curve. The editor moves positions only, so each point
/// keeps the handles, broken-handle flags and lock of the `saved` point it came from: the saved point at the same
/// position, or, when the edit kept the count (a drag), a saved point no shown point sits on, in order, so a point
/// dragged past its neighbours keeps its own. An added point gets none.
fn with_saved_handles(saved: &Curve, shown: &[[f32; 2]], level: f32) -> Curve {
    let proposed = match_points(saved, shown, level);
    let locked = saved.points.iter().filter(|point| point.locked);
    if proposed.points.iter().filter(|point| point.locked).eq(locked) { proposed } else { saved.clone() }
}

fn send_curve(app: &mut MaterialCraftApp, out: Sender<'_>, events: &EditEvents<CurveShape>, current: &Curve, saved: &Curve, level: f32) {
    let edits = events.clone().map(|shown| with_saved_handles(saved, shown.points().unwrap_or_default(), level));
    if edits.value() == Some(current) {
        // A rejected drag must still close the previous gesture and its own undo group
        if edits.began() || edits.ended().is_some() {
            app.gesture_run = None;
            app.session.finish_edit();
        }
        return;
    }

    out(app, &edits.map(|curve| serde_json::to_value(Value::Curve(curve)).unwrap_or_default()));
}

fn match_points(saved: &Curve, shown: &[[f32; 2]], level: f32) -> Curve {
    let position = |point: &CurvePoint| [point.x * level, point.y * level];
    let moved = |point: &CurvePoint, [x, y]: [f32; 2]| CurvePoint {
        x: if point.x * level == x { point.x } else { x / level },
        y: if point.y * level == y { point.y } else { y / level },
        ..*point
    };

    // A drag usually moves a single point in place. Avoid building a lookup
    // table twice per update (the preview and the command). A move onto or
    // away from a duplicate still needs the file-order matching below.
    if saved.points.len() == shown.len() {
        let mut changed = saved.points.iter().map(position).zip(shown).enumerate().filter(|(_, (a, b))| a != *b);
        let Some((index, (before, &after))) = changed.next() else { return saved.clone() };
        if changed.next().is_none()
            && !saved.points.iter().enumerate().any(|(at, point)| {
                let xy = position(point);
                at != index && (xy == before || xy == after)
            })
        {
            let mut result = saved.clone();
            result.points[index] = moved(&saved.points[index], after);
            return result;
        }
    }

    // Take identical positions in file order. Keep duplicates in one index array so a drag
    // doesn't allocate a separate vector for every distinct point.
    let key = |xy: [f32; 2]| xy.map(|v| if v == 0.0 { 0 } else { v.to_bits() });
    let mut positions = std::collections::HashMap::with_capacity(saved.points.len());
    let mut next = vec![None; saved.points.len()];
    for (i, point) in saved.points.iter().enumerate().rev() {
        next[i] = positions.insert(key(position(point)), Some(i)).flatten();
    }
    let mut used = vec![false; saved.points.len()];
    let placed: Vec<_> = shown
        .iter()
        .map(|&xy| {
            let first = positions.get_mut(&key(xy))?;
            let index = (*first)?;
            *first = next[index];
            used[index] = true;
            Some(&saved.points[index])
        })
        .collect();
    let mut remaining = saved.points.iter().zip(used).filter_map(|(p, used)| (!used).then_some(p));
    let same_count = saved.points.len() == shown.len();
    let points = shown
        .iter()
        .zip(placed)
        .map(|(&[x, y], placed)| {
            let source = placed.or_else(|| if same_count { remaining.next() } else { None });
            match source {
                Some(point) => moved(point, [x, y]),
                None => CurvePoint::new(x / level, y / level),
            }
        })
        .collect();
    Curve { points }
}

/// The output of every input level `0..=levels` of the editor's `shown` points, as the engine evaluates the curve
/// with `saved`'s handles: the editor draws the curve the node cooks, not a plain smooth curve through the points.
fn preview_samples(saved: &Curve, shown: &[[f32; 2]], levels: u32) -> Vec<f32> {
    let level = levels.max(1) as f32;
    let curve = with_saved_handles(saved, shown, level);
    let mut sample = curve.sampler();

    (0..=levels).map(|input| sample(input as f32 / level) * level).collect()
}

/// Both the authored handles and the editor's live proposal affect the preview. A drag can
/// change either before a new revision reaches the panel.
#[derive(Clone, Copy)]
struct CurvePreview<'a> {
    saved: &'a Curve,
    shown: &'a [[f32; 2]],
}

impl std::hash::Hash for CurvePreview<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        let bits = |xy: [f32; 2]| xy.map(f32::to_bits);
        self.saved.points.len().hash(state);
        for &CurvePoint { x, y, left, right, left_broken, right_broken, locked } in &self.saved.points {
            (bits([x, y]), left.map(bits), right.map(bits), left_broken, right_broken, locked).hash(state);
        }
        self.shown.len().hash(state);
        for &point in self.shown {
            bits(point).hash(state);
        }
    }
}

#[derive(Default)]
struct PreviewSampler;

impl egui::cache::ComputerMut<CurvePreview<'_>, Vec<f32>> for PreviewSampler {
    fn compute(&mut self, key: CurvePreview<'_>) -> Vec<f32> {
        preview_samples(key.saved, key.shown, CURVE_LEVELS)
    }
}

/// Retain only the samples used by visible curves. The editor takes an owned output vector.
fn curve_preview(ctx: &egui::Context, saved: &Curve, shown: &[[f32; 2]]) -> Vec<f32> {
    type Samples = egui::cache::FrameCache<Vec<f32>, PreviewSampler>;
    ctx.memory_mut(|memory| memory.caches.cache::<Samples>().get(CurvePreview { saved, shown }).clone())
}

/// The original value supplies point and stop metadata throughout a gesture, even after a removal or reorder.
fn gesture_start<T: Clone + Send + Sync + 'static, E>(state: &mut egui::util::IdTypeMap, key: egui::Id, current: &T, events: &EditEvents<E>) -> T {
    let gesture = events.iter().find_map(EditEvent::id);

    // A disappearing editor may never receive its final event
    if events.began() {
        state.clear();
    }

    let stored = state.get_temp::<(GestureId, T)>(key);
    let start = match stored {
        Some((id, start)) if !events.began() && Some(id) == gesture => start,
        _ => current.clone(),
    };

    match gesture {
        _ if events.ended().is_some() => {
            state.clear();
        }
        Some(id) if events.began() => {
            state.insert_temp(key, (id, start.clone()));
        }
        _ => {}
    }

    start
}

/// Recover a whole-degree dial stop after the engine stores turns as f32.
fn dial_reading(degrees: f64) -> f64 {
    let reading = degrees.rem_euclid(360.0);
    let reading = if reading > 180.0 { reading - 360.0 } else { reading };

    // Only snap if the rounded direction encodes the exact stored turns
    let turns = degrees / 360.0;
    if turns_after_dial(turns, reading.round()) as f32 == turns as f32 { reading.round() } else { reading }
}

/// The angle in turns after the dial was pointed at `reading`: the direction the dial shows, reached from `turns` by
/// the shorter way, so the whole turns already stored stay.
fn turns_after_dial(turns: f64, reading: f64) -> f64 {
    let degrees = turns * 360.0;
    let change = (reading - degrees + 180.0).rem_euclid(360.0) - 180.0;
    (degrees + change) / 360.0
}

/// An angle row: a dial for its direction (0 left, clockwise) beside two sliders, turns and degrees, of the same value. The value is
/// stored in turns and never wrapped, so more than one turn stays as it was typed, up to the parameter's hard limits.
fn angle_row(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    out: Sender<'_>,
    node: NodeId,
    parameter: &ParameterDefinition,
    turns: f64,
    (lowest, highest): (f32, f32),
) {
    let key = (app.session.document_id, app.session.graph, node, parameter.id);
    let reset = app.session.graph().ok().and_then(|g| g.node(node).ok()).is_some_and(|n| !n.params.contains_key(parameter.id));
    let events = angle_control(ui, key, tr(parameter.label), turns, 0.0..=1.0, f64::from(lowest)..=f64::from(highest), reset);
    send(app, out, &events, |v| json!(v));
}

pub(crate) fn angle_control(
    ui: &mut Ui,
    key: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    turns: f64,
    nominal: std::ops::RangeInclusive<f64>,
    typed: std::ops::RangeInclusive<f64>,
    reset: bool,
) -> EditEvents<f32> {
    let degrees = turns * 360.0;
    let turns_label = format!("{label} {}", tr("in turns"));
    let drag = ui.make_persistent_id(("angle drag", &key));
    // Typing can extend either track up to the engine limits
    let range = soft_track(ui, key, nominal, turns, &typed, reset);
    let degree_range = range.start() * 360.0..=range.end() * 360.0;
    let limits = (*typed.start(), *typed.end());
    super::dial_and_sliders(ui)
        .fill_width()
        .show(ui, |ui, _| {
            let mut edits = dial_edits(ui, drag, label, turns, limits);
            let sliders = Stack::new().fill_width().show(ui, |ui, _| {
                let turn_field = slider(&turns_label, turns, range.clone(), 3).typed_range(typed.clone()).unit(tr("turns"));
                let mut events = super::slider_events(ui, |ui| turn_field.show(ui)).map(|shown| shown as f32);
                let degree_field =
                    slider(label, degrees, degree_range.clone(), 1).typed_range(limits.0 * 360.0..=limits.1 * 360.0).unit_kind(UnitKind::Degrees);
                events.extend(super::slider_events(ui, |ui| degree_field.show(ui)).map(|shown| (shown / 360.0) as f32));
                events
            });
            edits.extend(sliders.inner.unwrap_or_default());
            edits
        })
        .inner
        .unwrap_or_default()
}

fn dial_edits(ui: &mut Ui, drag: egui::Id, label: &str, turns: f64, (low, high): (f64, f64)) -> EditEvents<f32> {
    let degrees = turns * 360.0;
    // Echo the dial's own reading during a drag. Converting f32 turns back to degrees can
    // lose precision near noon or flip -180 to +180, which the dial treats as an external edit.
    let previous = ui.data(|data| data.get_temp::<(f32, f64)>(drag));
    let reading = previous.filter(|(stored, _)| f64::from(*stored) == turns).map_or_else(|| dial_reading(degrees - 90.0), |(_, angle)| angle);
    let env = craft_ui::runtime::env::Env::of(ui);
    let Some(dial) = crate::toolbar::angle_dial(ui, || {
        AngleDial::new(Bind::given(reading))
            .label(format!("{label} {}", tr("direction")))
            .range(-180.0..=180.0)
            .orientation(AngleOrientation::Clockwise)
            .value_text(env.units().text(UnitKind::Degrees, degrees, 0..=3))
    }) else {
        return EditEvents::new();
    };

    let id = dial.response.id;

    // Only update an attached dial because the sizing pass may omit it
    if ui.ctx().has_accesskit_node(id) {
        ui.ctx().accesskit_node_builder(id, |node| {
            node.set_numeric_value(degrees);
            node.set_min_numeric_value(low * 360.0);
            node.set_max_numeric_value(high * 360.0);
        });
    }

    // Assistive SetValue is absolute in the document's coordinate system
    let absolute = ui.input(|input| {
        input.raw.events.iter().rev().find_map(|event| {
            let egui::Event::AccessKitActionRequest(request) = event else { return None };
            if request.target_node == id.accesskit_id()
                && request.action == egui::accesskit::Action::SetValue
                && let Some(egui::accesskit::ActionData::NumericValue(value)) = request.data
                && value.is_finite()
            {
                Some(value)
            } else {
                None
            }
        })
    });
    let mut edits = EditEvents::new();
    if let Some(value) = absolute {
        let mut events = EditEvents::new();
        events.push(EditEvent::set(craft_behavior::value::Mixed::Same(turns), (value / 360.0).clamp(low, high), label.into(), None));
        edits.extend(events.map(|v| v as f32));
    } else {
        let to_turns = |reading| turns_after_dial(turns, reading + 90.0).clamp(low, high) as f32;
        match dial.events.iter().next_back() {
            Some(EditEvent::Update { value, .. }) => {
                ui.data_mut(|data| data.insert_temp(drag, (to_turns(*value), *value)));
            }
            Some(_) => ui.data_mut(|data| data.remove::<(f32, f64)>(drag)),
            None => {}
        }
        edits.extend(dial.events.map(to_turns));
    }

    edits
}

/// A slider field over `range` showing `decimals` places: the track, then the number on the same line, under the
/// row's caption.
pub(super) fn slider<'a>(label: &str, value: f64, range: std::ops::RangeInclusive<f64>, decimals: usize) -> SliderField<'a> {
    SliderField::new(label.to_owned(), Bind::given(value), range)
        .step(10f64.powi(-(decimals as i32)))
        .typed_decimals(decimals)
        // Zeros included, as 0.4.1's sliders showed them ("0.750", not "0.75")
        .field_decimals(FieldDecimals::Step)
        .layout(SliderFieldLayout::Inline)
}

/// Where a row's actions go: drawn at the end of its caption line.
pub(crate) type Actions<'s> = &'s mut dyn FnMut(&mut Ui);

/// One slider in a compound editor, such as a parent size axis or a gradient midpoint.
pub(super) fn slider_row(ui: &mut Ui, caption: &str, value: f64, range: std::ops::RangeInclusive<f64>, decimals: usize) -> EditEvents<f64> {
    super::caption::caption(ui, caption, false);
    super::slider_events(ui, |ui| slider(caption, value, range, decimals).show(ui))
}

/// Keep a soft track stable during dragging. An out-of-track value moves to the midpoint,
/// leaving the opposite endpoint fixed. Editing the declared range starts a fresh track.
pub(crate) fn soft_track(
    ui: &Ui,
    key: impl std::hash::Hash + std::fmt::Debug,
    nominal: std::ops::RangeInclusive<f64>,
    value: f64,
    limits: &std::ops::RangeInclusive<f64>,
    reset: bool,
) -> std::ops::RangeInclusive<f64> {
    let id = ui.make_persistent_id(("slider track", key));
    let bounds = egui::Id::unique((nominal.start().to_bits(), nominal.end().to_bits(), limits.start().to_bits(), limits.end().to_bits()));
    ui.data_mut(|data| {
        let stored = data.get_temp::<(egui::Id, f64, f64)>(id);
        let (mut low, mut high) = match stored {
            Some((previous, low, high)) if !reset && previous == bounds => (low, high),
            _ => (*nominal.start(), *nominal.end()),
        };

        if value < low {
            low = (2.0 * value - high).max(*limits.start());
        }
        if value > high {
            high = (2.0 * value - low).min(*limits.end());
        }
        if low != *nominal.start() || high != *nominal.end() {
            data.insert_temp(id, (bounds, low, high));
        } else if stored.is_some() {
            data.remove::<(egui::Id, f64, f64)>(id);
        }

        low..=high
    })
}

fn controller(app: &MaterialCraftApp, target: GraphTarget, node: NodeId, id: &str) -> Option<Value> {
    let owner = target.get(&app.session).ok()?.node(node).ok()?;
    if owner.functions.contains_key(id) || owner.bindings.contains_key(id) {
        return (target == GraphTarget::active(&app.session)).then(|| super::parameter_control::evaluated(app, node, id, None)).flatten();
    }
    owner.params.get(id).or_else(|| materialcraft_engine::nodes::find(&owner.def)?.param(id).map(|p| &p.default)).cloned()
}

/// The literal editor of a parameter as the parameter's row shows it: its caption above its control, italic with a
/// trailing " *" while `unsaved`, and `actions` at the caption line's end.
pub(super) fn param_row(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    node: NodeId,
    definition: &str,
    parameter: &ParameterDefinition,
    current: &Value,
    unsaved: bool,
    actions: Actions<'_>,
) {
    param_row_at(app, ui, GraphTarget::active(&app.session), node, definition, parameter, current, unsaved, actions);
}

pub(super) fn param_row_at(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    target: GraphTarget,
    node: NodeId,
    definition: &str,
    parameter: &ParameterDefinition,
    current: &Value,
    unsaved: bool,
    actions: Actions<'_>,
) {
    let mut out = |app: &mut MaterialCraftApp, events: &EditEvents<JsonValue>| {
        let _ = crate::edit_commit::send(
            app,
            events,
            "graph.node.param",
            |shown| json!({"document":target.document,"graph":target.graph,"id": node.0, "param": parameter.id, "value": shown}),
        );
    };
    if let Some(owner) = target.get(&app.session).ok().and_then(|graph| graph.node(node).ok()) {
        let label = tr(parameter.label);
        if let Some(choices) = parameter.modes.or_else(|| (parameter.id == "color_mode").then_some(["Color", "Grayscale"]))
            && let Value::Bool(color) = current
        {
            let name = if parameter.id == "color_mode" { tr("Color Mode") } else { label };
            line(ui, |ui| caption(ui, name, unsaved), actions);
            let modes = [Entry::new(true, tr(choices[0])), Entry::new(false, tr(choices[1]))];
            let events = super::input::button_choices(ui, name, Bind::given(*color), &modes);
            send(app, &mut out, &events, |value| json!(value));
            return;
        }

        let grayscale = controller(app, target, node, "color_mode").as_ref().and_then(Value::as_bool) == Some(false);
        let gray = match (owner.def.as_str(), parameter.id) {
            ("input_grayscale", "default") => current.as_vec4().map(|rgba| rgba[0]),
            ("uniform", "color") | ("text", "background" | "font_color") | ("svg" | "fx_map", "background") if grayscale => {
                current.as_vec4().map(|[r, g, b, _]| (r + g + b) / 3.0)
            }
            ("bitmap", "padding") if grayscale => current.as_vec4().map(materialcraft_engine::image::luminance),
            ("grayscale_conversion", "matte") => current.as_f32(),
            _ => None,
        };
        if let Some(level) = gray {
            line(ui, |ui| caption(ui, label, unsaved), actions);
            let events = property_colors::grayscale(app, ui, (target, node, parameter.id), label, level);
            send(app, &mut out, &events, |v| match current {
                Value::Float(_) => json!(v),
                _ if *v == level => json!(current.as_vec4()),
                // Editing a scalar gray source authors an opaque level. Compositing
                // colors retain the opacity of their stored fallback.
                _ if matches!(definition, "uniform" | "input_grayscale") => json!([v, v, v, 1.0]),
                _ => json!([v, v, v, current.as_vec4().map_or(1.0, |c| c[3])]),
            });
            return;
        }
    }
    let numeric_limits = materialcraft_engine::nodes::numeric_limits(definition, parameter).unwrap_or((f32::MIN, f32::MAX));
    literal_at(app, ui, target, node, parameter, current, unsaved, numeric_limits, &mut out, actions);
}

/// `param_row` with the edits handed to `out`: the FX-Map's node parameters share the material node's rows.
pub(crate) fn param_row_with(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    node: NodeId,
    parameter: &ParameterDefinition,
    current: &Value,
    unsaved: bool,
    numeric_limits: (f32, f32),
    out: Sender<'_>,
    actions: Actions<'_>,
) {
    literal_at(app, ui, GraphTarget::active(&app.session), node, parameter, current, unsaved, numeric_limits, out, actions);
}

fn literal_at(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    target: GraphTarget,
    node: NodeId,
    parameter: &ParameterDefinition,
    current: &Value,
    unsaved: bool,
    numeric_limits: (f32, f32),
    out: Sender<'_>,
    actions: Actions<'_>,
) {
    let label = tr(parameter.label);

    // The checkbox uses its visible caption as its accessible name, without an unsaved mark
    match current {
        Value::Bool(value) => {
            let events = line(ui, |ui| super::caption::checkbox_control(ui, label, *value, true), &mut *actions).unwrap_or_default();
            send(app, out, &events, |shown| json!(shown));
            return;
        }

        Value::Function(_) => {
            let warning = target
                .get(&app.session)
                .ok()
                .and_then(|graph| graph.node(node).ok())
                .filter(|_| target == GraphTarget::active(&app.session))
                .and_then(|owner| super::node::cook_warning(app, owner, Some(parameter.id)));
            line(ui, |ui| super::caption::with_warning(app, ui, warning.as_deref(), |ui| caption(ui, label, unsaved)), &mut *actions);
        }

        Value::PatternGraph(graph) => {
            let count = graph.nodes.len();
            line(
                ui,
                |ui| {
                    let text = Text::new(format!("{}: {count} nodes", marked(label, unsaved))).role(craft_ui::style::TypeRole::BodyStrong);
                    let _ = if unsaved { text.italic() } else { text }.show(ui);
                },
                &mut *actions,
            );
            return;
        }

        _ => {
            line(ui, |ui| caption(ui, label, unsaved), &mut *actions);
        }
    }

    match current {
        Value::Float(value) if parameter.angle => angle_row(app, ui, out, node, parameter, f64::from(*value), numeric_limits),
        Value::Float(value) => {
            let nominal = f64::from(parameter.min)..=f64::from(parameter.max);
            let key = (target.document, target.graph, node, parameter.id);
            let owner = target.get(&app.session).ok().and_then(|g| g.node(node).ok());
            let fixed = owner.is_some_and(|n| {
                matches!((n.def.as_str(), parameter.id), ("hsl", _) | ("blend", "opacity") | ("gradient_dynamic", "position") | ("gradient_map", "smoothness"))
            });
            let decimals = if f64::from(parameter.max) - f64::from(parameter.min) > COARSE_SPAN { 1 } else { 3 };
            let limits = f64::from(numeric_limits.0)..=f64::from(numeric_limits.1);
            let limits = if fixed { nominal.clone() } else { limits };
            let reset = owner.is_some_and(|n| !n.params.contains_key(parameter.id));
            let range = soft_track(ui, key, nominal, f64::from(*value), &limits, reset);
            let step = 10f64.powi(-decimals);
            let field = SliderField::new(label.to_owned(), Bind::given(f64::from(*value)), range)
                .layout(SliderFieldLayout::Inline)
                .step(if parameter.id == "intensity" { 0.01 } else { step })
                .pointer_model_step(step)
                .round_trip_f32(true)
                .typed_range(limits);
            let events = super::slider_events(ui, |ui| field.show(ui));
            send(app, out, &events, |shown| json!(*shown as f32));
        }
        Value::Int(integer) => {
            let range = f64::from(parameter.min).min(f64::from(*integer))..=f64::from(parameter.max).max(f64::from(*integer));
            let limits = f64::from(numeric_limits.0).max(f64::from(i32::MIN))..=f64::from(numeric_limits.1).min(f64::from(i32::MAX));
            let events = super::slider_events(ui, |ui| slider(label, f64::from(*integer), range, 0).typed_range(limits).show(ui));

            // Send Begin to close the previous undo step even when the value has not changed
            send(app, out, &events, |shown| json!(shown.round() as i32));
        }
        Value::Bool(_) | Value::PatternGraph(_) => {}
        Value::Float2(_) | Value::Float3(_) | Value::Float4(_) | Value::Int2(_) | Value::Int3(_) | Value::Int4(_) => {
            let names: Option<&[&str]> = match parameter.id {
                "crop" | "render_region" | "tiling_region" => Some(&["Left", "Right", "Top", "Bottom"]),
                "patternsize" => Some(&["Width", "Height"]),
                _ => None,
            };
            let events = if names.is_some() || matches!(current, Value::Float2(_) | Value::Int2(_)) {
                let track = if names.is_some() || matches!(parameter.id, "branchoffset" | "frameoffset") {
                    0.0..=1.0
                } else {
                    f64::from(parameter.min)..=f64::from(parameter.max)
                };
                let limits = f64::from(numeric_limits.0)..=f64::from(numeric_limits.1);
                crate::value_editor::component_sliders(ui, current, names, track, limits)
            } else {
                crate::value_editor::show(ui, current)
            };
            send(app, out, &events, |shown| json!(shown));
        }
        Value::Color(color) => {
            let events = property_colors::graph_input(app, ui, (target, node, parameter.id), label, *color, Channels::Rgba);
            send(app, out, &events, |value| json!(value));
        }
        Value::Enum(selected) => {
            let entries: Vec<Entry<u32>> = parameter.options.iter().enumerate().map(|(index, option)| Entry::new(index as u32, tr(option))).collect();
            let unknown = format!("{} ({selected})", tr("Unknown option"));
            let events = super::picker(ui, || Select::new(label, Bind::given(*selected), &entries).placeholder(unknown.clone()));
            send(app, out, &events, |shown| json!(shown));
        }
        Value::Text(text) if parameter.id == "crop_shape" => {
            let mut entries = vec![
                Entry::new(String::new(), tr("Rectangle")),
                Entry::new("disabled".to_string(), tr("Disabled")),
                Entry::new("ellipse".to_string(), tr("Ellipse")),
            ];
            if !matches!(text.as_str(), "" | "rectangle" | "disabled" | "ellipse") {
                entries.push(Entry::new(text.clone(), text.clone()));
            }
            let selected = if text == "rectangle" { String::new() } else { text.clone() };
            let events = super::picker(ui, || Select::new(label, Bind::given(selected.clone()), &entries));
            send(app, out, &events, |shown| json!(shown));
        }
        Value::Text(text) if parameter.resource => {
            use materialcraft_engine::formats::{ResourceKind, resource_kind};
            let owner = target.get(&app.session).ok().and_then(|graph| graph.node(node).ok());
            let is_svg_node = owner.is_some_and(|node| node.def == "svg");
            let unresolved = owner.and_then(|node| node.params.get("unresolved_resource"));
            let selected = if let Some(Value::Text(reference)) = unresolved {
                Text::new(format!("{} · {}", tr("Unresolved resource"), reference)).tone(craft_theme::variant::Tone::Bad).show(ui);
                reference.clone()
            } else {
                text.clone()
            };
            let kind = if is_svg_node { ResourceKind::Svg } else { ResourceKind::Bitmap };
            let mut entries = vec![Entry::new(String::new(), tr("None"))];
            let mut matched = selected.is_empty();
            for resource in target.package(&app.session).ok().into_iter().flat_map(|package| &package.resources) {
                if resource_kind(&resource.file) == kind && !resource.bytes.is_empty() {
                    matched |= resource.name == selected;
                    entries.push(Entry::new(resource.name.clone(), resource.name.clone()));
                }
            }
            if !matched {
                entries.push(Entry::new(selected.clone(), format!("{} ({})", selected, tr("Unavailable"))).enabled(false));
            }
            let events = super::picker(ui, || Select::new(label, Bind::given(selected.clone()), &entries));
            send(app, out, &events, |shown| json!(shown));

            let (import_label, import_command) =
                if is_svg_node { (tr("Import SVG..."), "file.importVector") } else { (tr("Import bitmap..."), "file.importBitmap") };
            if target == GraphTarget::active(&app.session) && super::action_button(ui, import_label).icon(IconId::new("mc-folder")).show(ui).clicked() {
                crate::menus::invoke(app, ui.ctx(), import_command);
            }
        }
        Value::Text(text) if parameter.id == "fontdata" => {
            let mut text = text.clone();
            let mut entries = vec![
                Entry::new(String::new(), tr("None").to_string()),
                Entry::new(materialcraft_engine::nodes::atomic::BUILTIN_STROKE_FONT.to_owned(), tr("Built-in stroke font (MaterialCraft only)").to_string()),
            ];
            entries.extend(
                target
                    .package(&app.session)
                    .ok()
                    .into_iter()
                    .flat_map(|p| &p.resources)
                    .filter(|resource| {
                        resource
                            .file
                            .rsplit_once('.')
                            .is_some_and(|(_, extension)| ["ttf", "otf", "ttc", "otc"].iter().any(|known| extension.eq_ignore_ascii_case(known)))
                    })
                    .map(|resource| Entry::new(resource.name.clone(), resource.name.clone())),
            );
            let events = craft_ui::pickers::ComboBox::new(label, Bind::bound(&mut text), &entries).sizing(Sizing::FillWidth).show_picker(ui).edit.events;
            send(app, out, &events, |shown| json!(shown));
        }
        Value::Text(text) => {
            let field = TextField::new(label, Bind::given(text.clone())).sizing(Sizing::FillWidth);
            let field = if matches!(parameter.id, "description" | "text") { field.lines(3) } else { field };
            let events = field.show(ui).events;
            send(app, out, &events, |shown| json!(shown));
        }
        Value::Curve(curve) => {
            let level = CURVE_LEVELS as f32;
            let key = ui.make_persistent_id(("curve gesture", target.document, target.graph, node, parameter.id));
            let revision = app.session.revision();

            // Replay the exact proposal so f32 scaling cannot cancel the drag
            let previous = app.parameter_gesture.get_temp::<(u64, CurveShape)>(key);
            let shape = match previous {
                Some((accepted, shape)) if accepted == revision => shape,
                _ => CurveShape::smooth(curve.points.iter().map(|point| [point.x * level, point.y * level]).collect()),
            };
            let channels = [CurveChannel::new(label, ChannelColor::Accent)];
            let ctx = ui.ctx().clone();

            let output = CurveEditor::new(label, Bind::given(shape))
                .channels(&channels)
                .handles(PointHandles::Round)
                .fields(false)
                .bars(false)
                .levels(CURVE_LEVELS)
                .max_points(CURVE_MAX_POINTS)
                .sampler(|points: &[[f32; 2]]| curve_preview(&ctx, curve, points))
                .show(ui);
            let events = output.edit.events;
            if let Some(index) = output.selected
                && events.is_empty()
            {
                ui.push_id((key, index), |ui| curve_controls::show(app, ui, curve, index, out));
            }

            if !events.is_empty() {
                let saved = gesture_start(&mut app.parameter_gesture, key, curve, &events);
                send_curve(app, out, &events, curve, &saved, level);
                if events.ended().is_none()
                    && app.session.revision() != revision
                    && let Some(shown) = events.landed()
                {
                    app.parameter_gesture.insert_temp(key, (app.session.revision(), shown.clone()));
                }
            }
        }
        Value::Gradient(gradient) => {
            let key = ui.make_persistent_id(("gradient gesture", target.document, target.graph, node, parameter.id));
            let revision = app.session.revision();
            let gray = controller(app, target, node, "color_mode").as_ref().and_then(Value::as_bool) == Some(false);
            let smooth = controller(app, target, node, "interpolation").as_ref().and_then(Value::as_i32) == Some(1);
            let preview = |[r, g, b, a]: [f32; 4]| {
                let rgb = if gray { [(r + g + b) / 3.0; 3] } else { [r, g, b] };
                Srgba::from_rgb_array(rgb).with_alpha(a)
            };
            let previous = app.parameter_gesture.get_temp::<(u64, GradientStops)>(key);
            let stops = match previous {
                Some((accepted, stops)) if accepted == revision => stops,
                _ => GradientStops::new(
                    gradient
                        .keys
                        .iter()
                        .enumerate()
                        .map(|(index, stop)| ColorStop::new(stop.pos, preview(stop.color)).with_midpoint(stop.midpoint).with_tag(index as u64 + 1))
                        .collect(),
                ),
            };

            let output =
                GradientEditor::new(label, Bind::given(stops)).rules(StopRules::new(StopRows::Combined)).midpoints(smooth).opacity_midpoints(false).show(ui);
            let events = &output.edit.events;
            if !events.is_empty() {
                let saved = gesture_start(&mut app.parameter_gesture, key, gradient, events);
                send(app, out, events, |shown| {
                    let keys = shown
                        .color
                        .iter()
                        .map(|stop| {
                            let source = stop.tag.checked_sub(1).and_then(|tag| saved.keys.get(tag as usize));
                            let rgb = if let Some(source) = source
                                && preview(source.color).to_rgb_array() == stop.color.to_rgb_array()
                            {
                                [source.color[0], source.color[1], source.color[2]]
                            } else {
                                stop.color.to_rgb_array()
                            };
                            GradientKey { pos: stop.location, color: [rgb[0], rgb[1], rgb[2], stop.color.a], midpoint: stop.midpoint }
                        })
                        .collect();
                    serde_json::to_value(Value::Gradient(Gradient { keys })).unwrap_or_default()
                });

                // Present the accepted tags in their new order for the rest of the gesture
                if events.ended().is_none()
                    && app.session.revision() != revision
                    && let Some(shown) = events.landed()
                {
                    app.parameter_gesture.insert_temp(key, (app.session.revision(), shown.clone()));
                }
            }
            if let Some(StopRef::Color(index)) = output.selected
                && let Some(stop) = gradient.keys.get(index)
            {
                if smooth && index + 1 < gradient.keys.len() {
                    let edits = slider_row(ui, tr("Segment midpoint"), f64::from(stop.midpoint), 0.0..=1.0, 3);
                    send(app, out, &edits, |value| {
                        let mut updated = gradient.clone();
                        updated.keys[index].midpoint = *value as f32;
                        json!(Value::Gradient(updated))
                    });
                }
                // The stop's own well and keyboard activation open the same picker as a color parameter
                let owner = (target, node, parameter.id, index);
                if output.color_requested.is_some() {
                    property_colors::open(app, ui, owner);
                }
                let edits = if gray {
                    let [r, g, b, alpha] = stop.color;
                    let level = (r + g + b) / 3.0;
                    property_colors::grayscale(app, ui, owner, tr("Stop color"), level).map(|v| if v == level { stop.color } else { [v, v, v, alpha] })
                } else {
                    property_colors::graph_input(app, ui, owner, tr("Stop color"), stop.color, Channels::Rgba)
                };
                send(app, out, &edits, |color| {
                    let mut updated = gradient.clone();
                    updated.keys[index].color = *color;
                    serde_json::to_value(Value::Gradient(updated)).unwrap_or_default()
                });
            }
        }
        Value::Function(function) => {
            if target == GraphTarget::active(&app.session) {
                super::function_card::show(app, ui, node, parameter.id, function);
            } else {
                super::function_card::show_at(app, ui, target, node, parameter.id, function);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_lock_survives_deletion_and_drag_gestures_on_the_plot() {
        let mut curve = Curve::default();
        curve.points[0].locked = true;
        assert_eq!(with_saved_handles(&curve, &[[1.0; 2]], 1.0), curve);
        assert_eq!(with_saved_handles(&curve, &[[0.2; 2], [1.0; 2]], 1.0), curve);
        let moved = with_saved_handles(&curve, &[[0.0; 2], [0.8; 2]], 1.0);
        assert_eq!(moved.points[0], curve.points[0]);
        assert_ne!(moved.points[1], curve.points[1]);
    }

    #[test]
    fn dragging_a_locked_curve_point_never_writes_a_value() {
        use craft_behavior::value::Mixed;

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let mut curve = Curve::default();
        curve.points[0].locked = true;
        let gesture = GestureId::new(1);
        let before = Mixed::Same(CurveShape::smooth(vec![[0.0; 2], [1.0; 2]]));
        let proposal = CurveShape::smooth(vec![[0.2; 2], [1.0; 2]]);
        let mut drag = EditEvents::new();
        drag.push(EditEvent::begin(gesture, before.clone(), "Curve".into(), None));
        drag.push(EditEvent::update(gesture, proposal.clone()));
        let release = EditEvents::from(EditEvent::commit(gesture, before, proposal));

        for events in [drag, release] {
            send_curve(&mut app, &mut |_, edits| assert!(edits.value().is_none()), &events, &curve, &curve, 1.0);
        }
    }

    #[test]
    fn changing_slider_bounds_does_not_restore_a_stale_expansion() {
        let context = egui::Context::default();
        let mut output = context.run_ui(Default::default(), |ui| {
            let track = |max, value| soft_track(ui, "intensity", 0.0..=max, value, &(-100.0..=100.0), false);
            let expanded = track(1.0, 5.0);

            assert!(expanded.contains(&5.0));
            assert_eq!(track(1.0, 0.5), expanded);

            let changed = track(2.0, 0.5);
            let restored = track(1.0, 0.5);

            assert!(!changed.contains(&5.0));
            assert!(!restored.contains(&5.0));
        });
        output.textures_delta.clear();
    }

    #[test]
    fn a_new_gesture_releases_an_abandoned_snapshot() {
        use std::sync::Arc;

        let mut state = egui::util::IdTypeMap::default();
        let first = Arc::new(Curve::default());
        let previous = Arc::downgrade(&first);
        let mut begin = |key, curve: &Arc<Curve>| {
            let mut events = EditEvents::new();
            events.push(EditEvent::begin(GestureId::new(key), craft_behavior::value::Mixed::Same(()), "Curve".into(), None));
            gesture_start(&mut state, egui::Id::unique(key), curve, &events);
        };

        begin(1, &first);
        drop(first);

        assert!(previous.upgrade().is_some());

        begin(2, &Arc::new(Curve::default()));

        assert!(previous.upgrade().is_none());
    }

    fn gray_gradient_harness() -> (egui_kittest::Harness<'static, MaterialCraftApp>, NodeId, Gradient) {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let added = app.run("graph.node.add", json!({"def": "gradient_map", "params": {"color_mode": false}})).unwrap();
        let node = NodeId(added["id"].as_u64().unwrap());
        let gradient = Gradient {
            keys: vec![
                GradientKey::new(0.15, [0.75, 0.0, 0.0, 0.25]),
                GradientKey::new(0.55, [0.0, 0.75, 0.0, 0.6]),
                GradientKey::new(0.9, [0.0, 0.0, 0.75, 1.0]),
            ],
        };
        app.session.graph_mut().unwrap().node_mut(node).unwrap().params.insert("gradient".into(), Value::Gradient(gradient.clone()));
        app.session.reset_history();
        let parameter = materialcraft_engine::nodes::find("gradient_map").unwrap().param("gradient").unwrap();
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(480.0, 600.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            })
            .build_ui_state(
                move |ui, app: &mut MaterialCraftApp| {
                    let value = app.session.graph().unwrap().node(node).unwrap().params["gradient"].clone();
                    param_row(app, ui, node, "gradient_map", parameter, &value, false, &mut |_| {});
                },
                app,
            );
        harness.run();
        (harness, node, gradient)
    }

    fn stored_gradient(app: &MaterialCraftApp, node: NodeId) -> Gradient {
        let Value::Gradient(gradient) = &app.session.graph().unwrap().node(node).unwrap().params["gradient"] else { panic!("gradient parameter") };
        gradient.clone()
    }

    #[test]
    fn crossing_gray_gradient_stops_keeps_their_original_colors() {
        use egui::{Event, Modifiers, PointerButton};
        use egui_kittest::kittest::Queryable;

        let (mut harness, node, original) = gray_gradient_harness();
        let first = harness.get_by_label("Color stop 1 of 3").rect().center();
        let second = harness.get_by_label("Color stop 2 of 3").rect().center();
        let third = harness.get_by_label("Color stop 3 of 3").rect().center();
        let position = |fraction| second.lerp(third, fraction);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };

        harness.event(Event::PointerMoved(first));
        harness.step();
        harness.event(button(first, true));
        harness.step();
        harness.event(Event::PointerMoved(first.lerp(second, 0.25)));
        harness.run_steps(2);
        let mut previous = original.keys[1].pos;
        for fraction in [0.25, 0.6] {
            harness.event(Event::PointerMoved(position(fraction)));
            harness.run_steps(2);
            let live = stored_gradient(harness.state(), node);

            assert!(live.keys[1].pos > previous, "the drag must continue after crossing: {live:?}");
            previous = live.keys[1].pos;
        }
        harness.event(button(position(0.6), false));
        harness.run();

        let gradient = stored_gradient(harness.state(), node);

        assert_eq!(gradient.keys.iter().map(|key| key.color).collect::<Vec<_>>(), [original.keys[1].color, original.keys[0].color, original.keys[2].color]);
        assert!(gradient.keys[1].pos > original.keys[1].pos);
        harness.state_mut().run("edit.undo", json!({})).unwrap();

        assert_eq!(stored_gradient(harness.state(), node), original);
    }

    #[test]
    fn gray_gradient_intensity_edits_keep_stop_opacity() {
        use egui::{Event, Key, Modifiers, accesskit::Role};
        use egui_kittest::kittest::Queryable;

        let (mut harness, node, original) = gray_gradient_harness();
        harness.get_by_role_and_label(Role::SpinButton, "Grayscale").click();
        harness.run();
        harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        harness.event(Event::Text("0.5".into()));
        harness.key_press(Key::Enter);
        harness.run();

        let gradient = stored_gradient(harness.state(), node);

        assert_eq!(gradient.keys[0].color, [0.5, 0.5, 0.5, original.keys[0].color[3]]);
        assert_eq!(gradient.keys[1..], original.keys[1..]);
    }

    #[test]
    fn a_multi_turn_dial_drag_crosses_the_seam_in_one_edit() {
        drag_angle_across_seam("directional_warp", "Warp angle direction", 10.0);
    }

    #[test]
    fn a_directional_blur_dial_keeps_angles_above_the_slider_limits() {
        drag_angle_across_seam("directional_blur", "Angle direction", 40.0);
    }

    fn drag_angle_across_seam(definition: &'static str, label: &str, initial: f32) {
        use egui::{Event, Modifiers, PointerButton, accesskit::Role};
        use egui_kittest::{
            Harness,
            kittest::{By, Queryable},
        };

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let added = app.run("graph.node.add", json!({"def": definition, "params": {"angle": initial}})).unwrap();
        let node = NodeId(added["id"].as_u64().unwrap());
        app.session.reset_history();
        let parameter = materialcraft_engine::nodes::find(definition).unwrap().param("angle").unwrap();
        let angle = move |app: &MaterialCraftApp| app.session.graph().unwrap().node(node).unwrap().params["angle"].as_f32().unwrap();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(420.0, 400.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            })
            .build_ui_state(
                move |ui, app: &mut MaterialCraftApp| {
                    param_row(app, ui, node, definition, parameter, &Value::Float(angle(app)), false, &mut |_| {});
                },
                app,
            );

        harness.run();
        let face = harness.get(By::new().role(Role::Slider).label(label)).rect();
        let point = |degrees| face.center() + AngleOrientation::Clockwise.direction(degrees) * (face.height() * 0.4);
        let button = |degrees, pressed| Event::PointerButton { pos: point(degrees), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };

        harness.event(Event::PointerMoved(point(-45.0)));
        harness.step();
        harness.event(button(-45.0, true));
        harness.step();
        for degrees in [1.0, 90.0, 170.0, -170.0] {
            harness.event(Event::PointerMoved(point(degrees)));
            harness.step();
        }
        harness.event(button(-170.0, false));
        harness.run();

        assert!(angle(harness.state()) > initial + 0.5, "the drag continues past the half turn");
        harness.state_mut().run("edit.undo", json!({})).unwrap();

        assert_eq!(angle(harness.state()), initial);
        assert!(!harness.state().session.can_undo());
    }

    /// Guards the dial against losing whole turns or turning the wrong way: pointing it where it already points keeps
    /// the stored value, and pointing it a quarter turn clockwise adds a quarter turn.
    #[test]
    fn the_dial_keeps_whole_turns_and_turns_clockwise() {
        for turns in [0.0, 0.4, 1.5, -0.25, 400.0] {
            let kept = turns_after_dial(turns, dial_reading(turns * 360.0));

            assert!((kept - turns).abs() < 1e-6, "{turns} turns became {kept}");
        }
        let right = turns_after_dial(0.0, 90.0);

        assert!(right > 0.0 && right < 0.5, "a quarter turn clockwise is positive, not {right}");
        assert!(turns_after_dial(0.0, -90.0) < 0.0, "counter-clockwise is negative");

        // A dragged reading written back as f32 turns reads as the same reading
        for turns in [0.0, -10.0, 10.0, 32.0] {
            let stored = turns_after_dial(turns, 1.0) as f32;

            assert_eq!(dial_reading(f64::from(stored) * 360.0), 1.0);
        }
    }

    /// Guards against an edit sending bare positions: the file's handles and broken-handle flags would be lost on
    /// every point, changing the curve's shape on save.
    #[test]
    fn a_curve_edit_keeps_the_saved_handles_of_its_points() {
        let level = CURVE_LEVELS as f32;
        let handled = |x: f32, y: f32| CurvePoint { left: Some([x - 0.05, y]), right: Some([x + 0.05, y]), left_broken: true, ..CurvePoint::new(x, y) };
        let saved = Curve { points: vec![handled(0.0, 0.25), handled(0.5, 0.5), handled(1.0, 0.75)] };
        let shown = |points: &[[f32; 2]]| points.iter().map(|[x, y]| [x * level, y * level]).collect::<Vec<_>>();

        let dragged = with_saved_handles(&saved, &shown(&[[0.0, 0.25], [0.6, 0.4], [1.0, 0.75]]), level);
        assert!(dragged.points.iter().zip(&saved.points).all(|(edited, saved)| edited.left == saved.left && edited.left_broken));
        assert!(dragged.points[1].x > saved.points[1].x);

        let added = with_saved_handles(&saved, &shown(&[[0.0, 0.25], [0.25, 0.3], [0.5, 0.5], [1.0, 0.75]]), level);
        assert!(added.points[1].left.is_none());
        assert!([0, 2, 3].iter().all(|&index| added.points[index].right.is_some()));
    }

    #[test]
    fn duplicate_curve_points_keep_their_handles_in_file_order() {
        let first = CurvePoint { left: Some([0.1, 0.2]), ..CurvePoint::new(0.5, 0.5) };
        let second = CurvePoint { right: Some([0.7, 0.8]), ..CurvePoint::new(0.5, 0.5) };
        let saved = Curve { points: vec![first, second, CurvePoint::new(1.0, 1.0)] };
        let edited = with_saved_handles(&saved, &[[0.0, 0.0], [0.5, 0.5], [0.5, 0.5], [1.0, 1.0]], 1.0);

        assert_eq!(&edited.points[1..], &saved.points);
    }

    #[test]
    fn moving_the_first_duplicate_leaves_its_metadata_at_the_original_position() {
        let first = CurvePoint { right_broken: true, ..CurvePoint::new(0.5, 0.5) };
        let second = CurvePoint { left_broken: true, ..CurvePoint::new(0.5, 0.5) };
        let saved = Curve { points: vec![first, second] };
        let edited = with_saved_handles(&saved, &[[0.4, 0.5], [0.5, 0.5]], 1.0);
        assert_eq!(edited.points[1], first);
        assert!(edited.points[0].left_broken);
        assert!(!edited.points[0].right_broken);
    }

    #[test]
    fn a_curve_preview_tracks_live_positions_and_handle_only_edits() {
        let ctx = egui::Context::default();
        let mut curve = Curve::default();
        let level = CURVE_LEVELS as f32;
        let shown = [[0.0, 0.0], [level, level]];
        let original = curve_preview(&ctx, &curve, &shown);
        let moved = [[0.0, 0.0], [level, level * 0.5]];
        let proposal = curve_preview(&ctx, &curve, &moved);

        assert_ne!(proposal, original);
        assert_eq!(proposal, preview_samples(&curve, &moved, CURVE_LEVELS));

        curve.points[0].right = Some([0.0, 1.0]);
        let bent = curve_preview(&ctx, &curve, &shown);
        assert_ne!(bent, original);
        assert_eq!(bent, preview_samples(&curve, &shown, CURVE_LEVELS));

        curve.points[0].right_broken = true;
        assert_eq!(curve_preview(&ctx, &curve, &shown), preview_samples(&curve, &shown, CURVE_LEVELS));
    }

    /// Guards against reading the handles from the curve as the engine holds it mid-drag: a point dragged off the plot
    /// is removed there, so bringing it back in the same drag would give it none.
    #[test]
    fn a_point_dragged_off_and_back_keeps_its_handles() {
        let level = CURVE_LEVELS as f32;
        let handled = |x: f32, y: f32| CurvePoint { left: Some([x - 0.05, y]), right: Some([x + 0.05, y]), left_broken: true, ..CurvePoint::new(x, y) };
        let saved = Curve { points: vec![handled(0.0, 0.25), handled(0.5, 0.5), handled(1.0, 0.75)] };
        let shape = |points: &[[f32; 2]]| CurveShape::smooth(points.iter().map(|[x, y]| [x * level, y * level]).collect());
        let (mut state, key, gesture) = (egui::util::IdTypeMap::default(), egui::Id::unique("curve"), GestureId::new(7));

        // The drag leaves the plot: the engine's curve loses the middle point
        let mut off = EditEvents::new();
        off.push(EditEvent::begin(gesture, craft_behavior::value::Mixed::Same(shape(&[[0.0, 0.25], [0.5, 0.5], [1.0, 0.75]])), "Curve".into(), None));
        off.push(EditEvent::update(gesture, shape(&[[0.0, 0.25], [1.0, 0.75]])));
        let start = gesture_start(&mut state, key, &saved, &off);
        let removed = with_saved_handles(&start, off.landed().and_then(CurveShape::points).unwrap_or_default(), level);

        assert_eq!(removed.points.len(), 2);

        // The same drag returns to the plot before release
        let mut back = EditEvents::new();
        back.push(EditEvent::commit(
            gesture,
            craft_behavior::value::Mixed::Same(shape(&[[0.0, 0.25], [0.5, 0.5], [1.0, 0.75]])),
            shape(&[[0.0, 0.25], [0.6, 0.4], [1.0, 0.75]]),
        ));
        let start = gesture_start(&mut state, key, &removed, &back);
        let returned = with_saved_handles(&start, back.landed().and_then(CurveShape::points).unwrap_or_default(), level);

        assert_eq!(returned.points[1].left, saved.points[1].left, "the returned point keeps its handles");
        assert!(returned.points[1].left_broken);

        // The gesture's end forgets its start
        assert!(state.get_temp::<(GestureId, Curve)>(key).is_none());
    }

    /// Guards against restoring metadata by index: a point dragged past its neighbour keeps its own handles, and the
    /// neighbour keeps its own.
    #[test]
    fn a_point_moved_past_its_neighbour_keeps_its_own_handles() {
        let level = CURVE_LEVELS as f32;
        let handled =
            |x: f32, y: f32, broken: bool| CurvePoint { left: Some([x - 0.05, y]), right: Some([x + 0.05, y]), left_broken: broken, ..CurvePoint::new(x, y) };
        let saved = Curve { points: vec![handled(0.2, 0.2, false), handled(0.5, 0.5, true), handled(0.8, 0.8, false)] };

        // The middle point comes back at x = 0.1, before the first one
        let shown = [[0.1 * level, 0.4 * level], [0.2 * level, 0.2 * level], [0.8 * level, 0.8 * level]];
        let returned = with_saved_handles(&saved, &shown, level);

        assert_eq!(returned.points[0].left, saved.points[1].left, "the moved point keeps its own handles");
        assert!(returned.points[0].left_broken);
        assert_eq!(returned.points[1].left, saved.points[0].left, "the point it moved past keeps its own");
        assert!(!returned.points[1].left_broken);
        assert_eq!(returned.points[2].left, saved.points[2].left);
    }

    /// Guards against previewing every curve as the same smooth shape: two curves on the same points with different
    /// handles draw differently, each as the engine evaluates it.
    #[test]
    fn the_curve_preview_follows_the_stored_handles() {
        let level = CURVE_LEVELS as f32;
        let plain = Curve { points: vec![CurvePoint::new(0.0, 0.0), CurvePoint::new(1.0, 1.0)] };
        let bent = Curve { points: vec![CurvePoint { right: Some([0.0, 1.0]), ..CurvePoint::new(0.0, 0.0) }, CurvePoint::new(1.0, 1.0)] };
        let shown = [[0.0, 0.0], [level, level]];

        let (plain_samples, bent_samples) = (preview_samples(&plain, &shown, CURVE_LEVELS), preview_samples(&bent, &shown, CURVE_LEVELS));

        assert_eq!(plain_samples.len(), CURVE_LEVELS as usize + 1);
        let middle = CURVE_LEVELS as usize / 2;
        assert!((plain_samples[middle] - plain.eval(0.5) * level).abs() < 1e-3, "the straight curve stays straight");
        assert!((bent_samples[middle] - bent.eval(0.5) * level).abs() < 1e-3, "the preview is the engine's curve");
        assert!(bent_samples[middle] > plain_samples[middle] + 1.0, "the handle bends the preview");
    }
}

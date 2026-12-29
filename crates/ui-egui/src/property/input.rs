//! The editor of one exposed graph input's value: a framework control per value type. The control's edit events go
//! to the caller's `send`, which decides the command, the commit-only route or the draft they reach.

use crate::view3d::property_colors::{self, Channels};
use craft_behavior::value::EditEvents;
use craft_ui::choice::{Segmented, SegmentedLook};
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::form::{FieldDecimals, SliderField, SliderFieldLayout};
use craft_ui::layout_components::Stack;
use craft_ui::pickers::Select;
use craft_ui::runtime::env::Label;
use craft_ui::text::{NumberField, TextField};
use egui::Ui;
use materialcraft_engine::core::{ExposedParameter, ParameterEditor, Value};
use std::ops::RangeInclusive;

/// The captions of a vector's components, in index order.
const AXES: [&str; 4] = ["X", "Y", "Z", "W"];

/// Craft lays out segments with the height of an input. Button groups share the push button height.
pub(crate) fn install_button_choices(looks: &mut craft_ui::contract::Looks) {
    fn install<T: craft_behavior::Value>(looks: &mut craft_ui::contract::Looks) {
        use craft_ui::{contract::Component as _, style::UiTokens};
        looks.style::<Segmented<'_, T>>(|cx, key| {
            if !crate::appearance::is_graphite_style(cx) {
                return Segmented::style(cx, key);
            }

            let mut tokens = cx.tokens.tokens().as_ref().clone();
            tokens.size.control.sm = tokens.size.button;
            tokens.size.control.md = tokens.size.button;
            tokens.space.gap.item = 0.0;
            tokens.space.gap.tight = 0.0;
            let tokens = UiTokens::new(tokens.into(), cx.mode(), cx.contrast(), cx.density());
            let mut sized = *cx;
            sized.tokens = &tokens;
            Segmented::style(&sized, key)
        });
    }
    install::<bool>(looks);
    install::<craft_ui::patterns::form_dialogs::NameMode>(looks);
    install::<i32>(looks);
    install::<super::graph::InputTab>(looks);
}

/// Give every choice a button face while keeping one keyboard stop for the group.
pub(crate) fn button_choices<'a, T: craft_behavior::Value>(
    ui: &mut Ui,
    label: impl Into<Label>,
    mut value: Bind<'a, T>,
    entries: &'a [Entry<T>],
) -> EditEvents<T> {
    let label = label.into();
    let mut show = |ui: &mut Ui| Segmented::new(label.clone(), value.reborrowed(), entries).look(SegmentedLook::Buttons).sizing(Sizing::FillWidth).show(ui);
    let env = craft_ui::runtime::env::Env::of(ui);
    if !crate::appearance::is_graphite(&env) {
        return show(ui).events;
    }
    // Animated faces gate the held shade themselves and still need it during release.
    // Static faces keep the pointer gate so a quick click never shows the held shade.
    let pressed = crate::appearance::motion::enabled(&env) || crate::toolbar::ButtonHeld::visible(&env);
    let theme = super::section::themes(ui).map(|themes| if pressed { themes.choices_pressed } else { themes.choices }).unwrap_or_default();
    Stack::new()
        .fill_width()
        .theme(theme)
        .show(ui, |ui, _| {
            // The plate keeps the neutral surface continuous under the animated faces
            let plate = ui.painter().add(egui::Shape::Noop);
            let shown = show(ui);

            // The faces and radio states come from the selection before this pass's edit.
            // Let the caller apply the edit, then show the updated selection in the same frame.
            if shown.events.landed().is_some() {
                craft_ui::runtime::frame::discard_pass(ui.ctx(), "Properties choice changed");
            }
            if !craft_ui::runtime::measure::active(ui.ctx()) {
                let radius = craft_ui::style::UiTokens::corner(env.tokens.shape.radius.button);
                let fill = craft_ui::style::rgba_color(env.tokens.color.surface.control);
                ui.painter().set(plate, egui::Shape::rect_filled(shown.response.rect, radius, fill));
                join_faces(ui, plate, shown.response.rect);
            }
            shown.events
        })
        .inner
        .unwrap_or_default()
}

/// Craft gives every segment the same four round corners. Keep the outer pair at each end,
/// using the painted positions so a right-to-left row needs no special case
fn join_faces(ui: &Ui, plate: egui::layers::ShapeIdx, row: egui::Rect) {
    let pixel = 1.0 / ui.ctx().pixels_per_point();
    let layer = ui.layer_id();
    ui.ctx().graphics_mut(|layers| {
        let Some(list) = layers.get_mut(layer) else { return };
        for index in plate.0 + 1..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(index), |entry| {
                let egui::Shape::Rect(face) = &mut entry.shape else { return };
                if face.fill == egui::Color32::TRANSPARENT || (face.rect.height() - row.height()).abs() > pixel {
                    return;
                }

                if face.rect.left() > row.left() + pixel {
                    face.corner_radius.nw = 0;
                    face.corner_radius.sw = 0;
                }
                if face.rect.right() < row.right() - pixel {
                    face.corner_radius.ne = 0;
                    face.corner_radius.se = 0;
                }
            });
        }
    });
}

/// One control per exposed input value under its caption, italic with a trailing " *" while `unsaved`, with `actions`
/// at the caption line's end; its edits, as whole values, go to `send` once when there are any. The description is the
/// tooltip of the whole editor.
pub(super) fn input_editor(
    app: &mut crate::MaterialCraftApp,
    ui: &mut Ui,
    exposed: &ExposedParameter,
    current: &Value,
    unsaved: bool,
    actions: super::parameter::Actions<'_>,
    send: impl FnOnce(&mut crate::MaterialCraftApp, &EditEvents<Value>),
) {
    let label = Label::from(materialcraft_engine::core::exposed_label(exposed).to_owned());
    let stack = Stack::new().id_salt(exposed.id.as_str()).fill_width();
    let stack = if exposed.description.is_empty() { stack } else { stack.tooltip(exposed.description.clone()) };
    let events = stack
        .show(ui, |ui, _| {
            // Leave the unsaved mark out of the accessible checkbox label
            if let Value::Bool(value) = current
                && exposed.widget.as_ref().is_none_or(|w| w.name != "enumbuttons")
            {
                let line = super::caption::line(ui, |ui| super::caption::checkbox_control(ui, label.clone(), *value, true), &mut *actions);
                return line.unwrap_or_default().map(Value::Bool);
            }

            super::caption::line(ui, |ui| super::caption::caption(ui, label.as_str(), unsaved), &mut *actions);
            input_control(app, ui, exposed, current, &label, false)
        })
        .inner
        .unwrap_or_default();
    if !events.is_empty() {
        send(app, &events);
    }
}

pub(crate) fn edit_input_value(
    app: &mut crate::MaterialCraftApp,
    ui: &mut Ui,
    exposed: &ExposedParameter,
    current: &Value,
    label: &Label,
) -> EditEvents<Value> {
    input_control(app, ui, exposed, current, label, true)
}

pub(super) fn input_control(
    app: &mut crate::MaterialCraftApp,
    ui: &mut Ui,
    exposed: &ExposedParameter,
    current: &Value,
    label: &Label,
    wire_default: bool,
) -> EditEvents<Value> {
    if let Some(widget) = exposed.widget.as_ref().filter(|w| w.name == "enumbuttons") {
        if let Value::Bool(on) = current {
            let text = |key: &str, fallback: &str| {
                widget.options.iter().find(|(k, _)| k == key).map(|(_, s)| s.clone()).unwrap_or_else(|| crate::i18n::tr(fallback).to_owned())
            };
            let entries = [Entry::new(false, text("label0", "False")), Entry::new(true, text("label1", "True"))];
            return button_choices(ui, label.clone(), Bind::given(*on), &entries).map(Value::Bool);
        }

        if let Value::Int(n) = current {
            let mut entries: Vec<_> = exposed.option_values.iter().copied().zip(&exposed.options).map(|(n, l)| Entry::new(n, l.clone())).collect();
            if !exposed.option_values.contains(n) {
                entries.push(Entry::new(*n, n.to_string()));
            }
            return button_choices(ui, label.clone(), Bind::given(*n), &entries).map(Value::Int);
        }
    }
    if let Value::Float(v) = current {
        match exposed.editor() {
            ParameterEditor::Angle => {
                let (track, limits) = ranges(exposed);
                let limits = limits.unwrap_or_else(|| track.clone());
                return super::parameter::angle_control(ui, &exposed.id, label.as_str(), f64::from(*v), track, limits, false).map(Value::Float);
            }
            ParameterEditor::Color => return property_colors::grayscale(app, ui, &exposed.id, label.as_str(), *v).map(Value::Float),
            _ => {}
        }
    }
    if exposed.editor() == ParameterEditor::Input {
        return numeric_fields(ui, exposed, current, label, wire_default);
    }

    if exposed.editor() == ParameterEditor::Color
        && let Some(value) = current.as_vec4().filter(|_| matches!(current, Value::Float3(_) | Value::Float4(_)))
    {
        let four = matches!(current, Value::Float4(_));
        let events = property_colors::graph_input(app, ui, &exposed.id, label.as_str(), value, if four { Channels::Rgba } else { Channels::Rgb });
        return events.map(|[r, g, b, a]| if four { Value::Float4([r, g, b, a]) } else { Value::Float3([r, g, b]) });
    }

    // A list whose stored values are not 0, 1, 2, … keeps an integer value and shows its option names
    if let Value::Int(selected) = current
        && exposed.editor() == ParameterEditor::Dropdown
    {
        let mut entries = Vec::new();
        let mut listed = false;
        for (index, option) in exposed.options.iter().enumerate() {
            let stored = exposed.option_values.get(index).copied().unwrap_or(index as i32);
            listed |= stored == *selected;
            entries.push(Entry::new(stored, option.clone()));
        }
        if !listed {
            entries.push(Entry::new(*selected, selected.to_string()));
        }
        return super::picker(ui, || Select::new(label.clone(), Bind::given(*selected), &entries)).map(Value::Int);
    }

    match current {
        Value::Float(value) => {
            let field = slider(ui, exposed, label.as_str(), f64::from(*value), false, wire_default).layout(SliderFieldLayout::Inline);
            super::slider_events(ui, |ui| field.show(ui)).map(|shown| Value::Float(shown as f32))
        }
        Value::Int(value) => {
            let field = slider(ui, exposed, label.as_str(), f64::from(*value), true, false).layout(SliderFieldLayout::Inline);
            super::slider_events(ui, |ui| field.show(ui)).map(|shown| Value::Int(shown.round() as i32))
        }
        Value::Bool(value) => super::caption::checkbox_control(ui, label.clone(), *value, true).map(Value::Bool),
        Value::Text(text) => {
            let field = TextField::new(label.clone(), Bind::given(text.clone())).sizing(Sizing::FillWidth);
            let multiline = exposed.widget.as_ref().is_some_and(|widget| widget.options.iter().any(|(name, value)| name == "multiline" && value == "1"));
            let field = if multiline { field.lines(4) } else { field };
            field.show(ui).events.map(Value::Text)
        }
        Value::Enum(selected) => {
            // The options are the input author's words, shown as they are
            let mut entries: Vec<Entry<u32>> = exposed.options.iter().enumerate().map(|(index, option)| Entry::new(index as u32, option.clone())).collect();
            if *selected as usize >= entries.len() {
                entries.push(Entry::new(*selected, selected.to_string()));
            }
            super::picker(ui, || Select::new(label.clone(), Bind::given(*selected), &entries)).map(Value::Enum)
        }
        Value::Color(color) => property_colors::graph_input(app, ui, &exposed.id, label.as_str(), *color, Channels::Rgba).map(Value::Color),
        other => numeric_fields(ui, exposed, other, label, wire_default),
    }
}

/// The track and typed range of a number: the limits the input author set, with a limit that is not a number
/// replaced by `0.0` or `1.0`. A value typed beyond a soft limit extends that end of the track.
fn ranges(exposed: &ExposedParameter) -> (RangeInclusive<f64>, Option<RangeInclusive<f64>>) {
    let finite = |limit: f32, fallback: f64| if limit.is_finite() { f64::from(limit) } else { fallback };
    let (min, max) = (finite(exposed.min, 0.0), finite(exposed.max, 1.0));
    let (low, high) = (min.min(max), min.max(max));
    if exposed.clamp { (low..=high, None) } else { (low..=high, Some(f64::from(f32::MIN)..=f64::from(f32::MAX))) }
}

/// The whole-number bounds used by the model's clamp, with a single value for an empty interval.
fn integer_bounds(range: &RangeInclusive<f64>) -> RangeInclusive<f64> {
    let min = range.start().ceil() as i32;
    let max = (range.end().floor() as i32).max(min);
    f64::from(min)..=f64::from(max)
}

/// The input's step as the decimal it was written as: an `f32` step widened as is reads 0.1 as 0.100000001490116, and
/// the field would show nine decimals for it.
fn step_of(exposed: &ExposedParameter) -> f64 {
    let step = exposed.step();
    step.to_string().parse().unwrap_or(f64::from(step))
}

/// A wire default retains the entire stored float. Published controls can specify a snapping step.
fn slider<'a>(ui: &Ui, exposed: &ExposedParameter, name: &str, value: f64, integer: bool, exact_float: bool) -> SliderField<'a> {
    let (mut track, mut typed) = ranges(exposed);
    if integer {
        if exposed.clamp {
            track = integer_bounds(&track);
        } else {
            typed = Some(f64::from(i32::MIN)..=f64::from(i32::MAX));
        }
    }

    let track = match &typed {
        Some(limits) => super::parameter::soft_track(ui, (&exposed.id, name), track, value, limits, false),
        None => track,
    };

    // Preserve trailing zeros at the step precision
    let step = step_of(exposed);
    let step = if integer { step.round().max(1.0) } else { step };
    let field = SliderField::new(name.to_owned(), Bind::given(value), track).step(step).pointer_model_step(step).field_decimals(FieldDecimals::Step);
    let field = if integer { field.typed_decimals(0) } else { field };
    let field = if exact_float { field.round_trip_f32(true) } else { field };
    match typed {
        Some(typed) => field.typed_range(typed),
        None => field,
    }
}

/// The numbers of `value` and whether they are integers; `None` for a value that is not a number or a vector of them.
fn split(value: &Value) -> Option<(Vec<f64>, bool)> {
    let floats = |values: &[f32]| Some((values.iter().map(|&number| f64::from(number)).collect(), false));
    let ints = |values: &[i32]| Some((values.iter().map(|&number| f64::from(number)).collect(), true));
    match value {
        Value::Float(number) => floats(&[*number]),
        Value::Float2(values) => floats(values),
        Value::Float3(values) => floats(values),
        Value::Float4(values) | Value::Color(values) => floats(values),
        Value::Int(number) => ints(&[*number]),
        Value::Int2(values) => ints(values),
        Value::Int3(values) => ints(values),
        Value::Int4(values) => ints(values),
        _ => None,
    }
}

/// One field per number of `value`, each edit carrying the whole value; a value that is no number goes to the
/// function value editor.
fn numeric_fields(ui: &mut Ui, exposed: &ExposedParameter, value: &Value, label: &Label, wire_default: bool) -> EditEvents<Value> {
    let Some((numbers, integer)) = split(value) else { return crate::value_editor::show(ui, value) };
    let scalar_label = [label.as_str()];
    let names: &[&str] = if numbers.len() == 1 { &scalar_label } else { &AXES[..numbers.len()] };
    let mut events = EditEvents::new();
    for (index, (number, name)) in numbers.into_iter().zip(names.iter().copied()).enumerate() {
        let key = format!("label{index}");
        let name = if names.len() > 1 {
            exposed.widget.as_ref().and_then(|w| w.options.iter().find(|(k, v)| *k == key && !v.is_empty())).map_or(name, |(_, v)| v.as_str())
        } else {
            name
        };
        events.extend(number_field(ui, exposed, name, number, integer, wire_default).map(|typed| crate::value_editor::with_component(value, index, typed)));
    }
    events
}

/// A number field named `name`, or a slider field when the input's editor is a slider. A vector's component slider
/// spans the row as every other slider of the panel does, named by its axis.
fn number_field(ui: &mut Ui, exposed: &ExposedParameter, name: &str, number: f64, integer: bool, wire_default: bool) -> EditEvents<f64> {
    if exposed.editor() == ParameterEditor::Slider {
        let field = slider(ui, exposed, name, number, integer, wire_default && !integer).layout(SliderFieldLayout::Inline);
        return super::slider_events(ui, |ui| field.show(ui));
    }

    let (track, _) = ranges(exposed);
    let track = if integer { integer_bounds(&track) } else { track };
    let field = NumberField::new(name.to_owned(), Bind::given(Some(number))).sizing(Sizing::FillWidth);
    let field = if integer {
        field.scrub_step(step_of(exposed)).fixed_decimals(0).commit_decimals(0)
    } else {
        field.step(step_of(exposed)).round_trip_f32(wire_default)
    };

    // The range holds typed values only when the input clamps
    let field = if exposed.clamp {
        field.range(track)
    } else if integer {
        field.range(f64::from(i32::MIN)..=f64::from(i32::MAX))
    } else {
        field
    };
    super::number_events(field.show(ui), ui).map(|typed| typed.unwrap_or(number))
}

/// Pins number formatting to `en-US` for `build_ui_state` harnesses, which keep this input across passes.
#[cfg(test)]
pub(super) fn install_decimal_point_runtime(ctx: &egui::Context) {
    crate::MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");

    let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &[]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag("en-US"));
    let info = craft_host::AppInfo { id: "materialcraft", name: "MaterialCraft", version: materialcraft_engine::VERSION };
    let host = std::sync::Arc::new(craft_host::Host::builder(info).i18n(std::sync::Arc::new(i18n)).build());

    craft_ui::shell::embed::before_input(ctx, |_| {
        let mut input = craft_ui::runtime::frame::FrameInput::new(craft_ui::runtime::env::RootEnv::default());
        input.host = Some(host);
        input
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MaterialCraftApp, state::UiState};
    use egui_kittest::{
        Harness,
        kittest::{By, NodeT as _, Queryable},
    };
    use serde_json::json;

    /// An app to send edits through, and the value the editor shows.
    struct State {
        app: MaterialCraftApp,
        value: Value,
    }

    #[test]
    fn exposed_sliders_apply_step_and_allow_values_outside_soft_limits() {
        for (clamp, expected) in [(false, 1.5), (true, 1.0)] {
            let input: ExposedParameter = serde_json::from_value(json!({
                "id": "amount", "label": "Amount", "default": {"t": "float", "v": 0.5},
                "min": 0.0, "max": 1.0, "step": 0.25, "clamp": clamp
            }))
            .unwrap();
            let state = State { app: MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default()), value: Value::Float(0.5) };
            let mut harness = Harness::builder().with_step_dt(1.0 / 60.0).with_context_setup(install_decimal_point_runtime).build_ui_state(
                |ui, state: &mut State| {
                    let State { app, value } = state;
                    let shown = value.clone();
                    input_editor(app, ui, &input, &shown, false, &mut |_| {}, |_, events| {
                        for event in events.iter() {
                            event.apply(value);
                        }
                    });
                },
                state,
            );

            harness.run();

            let field = harness
                .get_all(By::new().label("Amount"))
                .find(|node| matches!(node.accesskit_node().role(), egui::accesskit::Role::TextInput | egui::accesskit::Role::SpinButton))
                .expect("the slider's number field");
            field.click();
            harness.run();
            harness.key_combination_modifiers(egui::Modifiers::COMMAND, &[egui::Key::A]);
            harness.event(egui::Event::Text("1.38".into()));
            harness.key_press(egui::Key::Enter);
            harness.run();

            assert_eq!(harness.state().value, Value::Float(expected), "clamp={clamp}");
        }
    }

    #[test]
    fn integer_slider_emits_whole_values_inside_fractional_clamps() {
        check_integer_input(ParameterEditor::Slider, Value::Int(1), "Amount");
    }

    #[test]
    fn integer_field_emits_whole_values_inside_fractional_clamps() {
        check_integer_input(ParameterEditor::Input, Value::Int2([1, 2]), "X");
    }

    fn check_integer_input(editor: ParameterEditor, initial: Value, label: &str) {
        let mut input = ExposedParameter::new("amount", initial.clone());
        input.label = "Amount".into();
        input.min = 0.2;
        input.max = 2.8;
        input.clamp = true;
        input.editor = Some(editor);
        let state = State { app: MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default()), value: initial.clone() };
        let mut harness = Harness::builder().with_context_setup(install_decimal_point_runtime).build_ui_state(
            |ui, state: &mut State| {
                let State { app, value } = state;
                let shown = value.clone();
                let events = edit_input_value(app, ui, &input, &shown, &Label::from("Amount"));
                for event in events.iter() {
                    event.apply(value);
                }
            },
            state,
        );
        harness.run();

        for (typed, expected) in [("9", 2), ("-9", 1)] {
            let field = harness
                .get_all(By::new().label(label))
                .find(|node| matches!(node.accesskit_node().role(), egui::accesskit::Role::TextInput | egui::accesskit::Role::SpinButton))
                .unwrap();
            field.click();
            harness.run();
            harness.key_combination_modifiers(egui::Modifiers::COMMAND, &[egui::Key::A]);
            harness.event(egui::Event::Text(typed.into()));
            harness.key_press(egui::Key::Enter);
            harness.run();

            assert_eq!(harness.state().value, crate::value_editor::with_component(&initial, 0, f64::from(expected)), "{editor:?}: {typed}");
        }
    }

    #[test]
    fn a_tenth_step_shows_one_decimal_in_a_vector_slider() {
        let input: ExposedParameter = serde_json::from_value(json!({
            "id": "size", "label": "Pixel size", "default": {"t": "float2", "v": [1.0, 1.0]},
            "min": 0.0, "max": 2.0, "step": 0.1, "editor": "slider"
        }))
        .unwrap();
        let state = State { app: MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default()), value: Value::Float2([1.0, 1.0]) };
        let mut harness = Harness::builder().with_context_setup(install_decimal_point_runtime).build_ui_state(
            |ui, state: &mut State| {
                let State { app, value } = state;
                let shown = value.clone();
                input_editor(app, ui, &input, &shown, false, &mut |_| {}, |_, _| {});
            },
            state,
        );

        harness.run();

        let shown: Vec<String> =
            harness.get_all(By::new().label("X")).filter_map(|node| node.accesskit_node().value().map(|value| value.to_string())).collect();
        assert!(shown.iter().any(|value| value == "1.0"), "the X field shows 1.0 for a step of 0.1: {shown:?}");
    }
}

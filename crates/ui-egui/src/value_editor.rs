//! The value field editor every literal row uses: number fields per component, a check box or a text field. It
//! returns the controls' edit events, each carrying the whole value with its edited component replaced, so a caller
//! sends them through `edit_commit::send` and the undo step closes on commit.

use craft_behavior::value::EditEvents;
use craft_ui::contract::{Bind, FieldLayout, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing};
use craft_ui::form::{Field, FieldGroup, SliderField, SliderFieldLayout};
use craft_ui::layout_components::Row;
use craft_ui::text::{NumberField, TextField};
use egui::Ui;
use materialcraft_engine::core::Value;

use crate::i18n::tr;

/// The caption of a value with one field.
static VALUE: [&str; 1] = ["Value"];
/// The captions of a vector's components, in index order.
static AXES: [&str; 4] = ["X", "Y", "Z", "W"];
/// The captions of a colour's channels, in index order.
static CHANNELS: [&str; 4] = ["Red", "Green", "Blue", "Alpha"];

/// Edit a value in one row: a vector's components share the row's width equally, each named by its letter inside its
/// field (X, Y, Z, W or the colour's channels), so the row never wraps onto a second line.
pub(crate) fn show(ui: &mut Ui, value: &Value) -> EditEvents<Value> {
    Row::new().fill_width().show(ui, |ui, _| fields(ui, value)).inner.unwrap_or_default()
}

/// The numeric components of a value, in index order.
enum Parts<'a> {
    Floats(&'a mut [f32]),
    Ints(&'a mut [i32]),
}

impl Parts<'_> {
    fn numbers(self) -> (Vec<f64>, bool) {
        match self {
            Self::Floats(values) => (values.iter().map(|&v| f64::from(v)).collect(), false),
            Self::Ints(values) => (values.iter().map(|&v| f64::from(v)).collect(), true),
        }
    }
}

/// The components of `value` and their captions; `None` for a value that is not a number or a vector of them.
fn parts(value: &mut Value) -> Option<(Parts<'_>, &'static [&'static str])> {
    Some(match value {
        Value::Float(v) => (Parts::Floats(std::slice::from_mut(v)), &VALUE[..]),
        Value::Float2(v) => (Parts::Floats(&mut v[..]), &AXES[..2]),
        Value::Float3(v) => (Parts::Floats(&mut v[..]), &AXES[..3]),
        Value::Float4(v) => (Parts::Floats(&mut v[..]), &AXES[..]),
        Value::Color(v) => (Parts::Floats(&mut v[..]), &CHANNELS[..]),
        Value::Int(v) => (Parts::Ints(std::slice::from_mut(v)), &VALUE[..]),
        Value::Int2(v) => (Parts::Ints(&mut v[..]), &AXES[..2]),
        Value::Int3(v) => (Parts::Ints(&mut v[..]), &AXES[..3]),
        Value::Int4(v) => (Parts::Ints(&mut v[..]), &AXES[..]),
        _ => return None,
    })
}

/// `value` with component `index` set to `number`, rounded for an integer component.
pub(crate) fn with_component(value: &Value, index: usize, number: f64) -> Value {
    let mut value = value.clone();
    match parts(&mut value) {
        Some((Parts::Floats(components), _)) => {
            if let Some(component) = components.get_mut(index) {
                *component = number as f32;
            }
        }
        Some((Parts::Ints(components), _)) => {
            if let Some(component) = components.get_mut(index) {
                *component = number.round() as i32;
            }
        }
        None => {}
    }
    value
}

/// Function constants and Input Value defaults use scalar or vector tracks. An authored clamp also bounds typing.
pub(crate) fn literal(ui: &mut Ui, value: &Value, track: std::ops::RangeInclusive<f64>, clamp: bool) -> EditEvents<Value> {
    let limits = match value {
        Value::Float(_) | Value::Float2(_) | Value::Float3(_) | Value::Float4(_) => f64::from(f32::MIN)..=f64::from(f32::MAX),
        Value::Int(_) | Value::Int2(_) | Value::Int3(_) | Value::Int4(_) => f64::from(i32::MIN)..=f64::from(i32::MAX),
        _ => return show(ui, value),
    };

    let limits = if clamp { track.clone() } else { limits };
    component_sliders(ui, value, None, track, limits)
}

/// A track and editable number for each component, in document order. Typing can reach the full model limits
/// independently of the pointer grid. Only the component being edited changes.
pub(crate) fn component_sliders(
    ui: &mut Ui,
    value: &Value,
    names: Option<&[&str]>,
    track: std::ops::RangeInclusive<f64>,
    limits: std::ops::RangeInclusive<f64>,
) -> EditEvents<Value> {
    let mut shown = value.clone();
    let Some((parts, axes)) = parts(&mut shown) else { return EditEvents::new() };
    let (numbers, integer) = parts.numbers();
    let named = names.is_some();
    let names = names.unwrap_or(axes);
    let mut events = EditEvents::new();
    let mut rows = |ui: &mut Ui| {
        let layout = (named && names.len() > 1).then(|| {
            let labels = names.iter().map(|name| tr(name)).collect::<Vec<_>>();
            crate::properties::output_size::AxisRows::new(ui, &labels, &[], false)
        });
        for (index, (number, name)) in numbers.iter().copied().zip(names).enumerate() {
            let name = tr(name);
            let row = |ui: &mut Ui| {
                let range = crate::properties::parameter::soft_track(ui, (index, name), track.clone(), number, &limits, false);
                let field = SliderField::new(name.to_owned(), Bind::given(number), range).layout(SliderFieldLayout::Inline).typed_range(limits.clone());
                let field = if integer { field.step(1.0).typed_decimals(0) } else { field.step(0.001).pointer_model_step(0.001).round_trip_f32(true) };
                crate::properties::slider_events(ui, |ui| {
                    if let Some(layout) = &layout {
                        let rect = layout.row(ui, index, name, "", true);
                        field.field_sizing(Sizing::Content).show_at(ui, rect)
                    } else {
                        field.show(ui)
                    }
                })
            };
            let edit = if names.len() == 1 || named {
                row(ui)
            } else {
                Field::new(name.to_owned()).layout(FieldLayout::Beside).show(ui, |ui, _| row(ui)).inner.unwrap_or_default()
            };
            events.extend(edit.map(|number| with_component(value, index, number)));
        }
    };
    if names.len() == 1 {
        rows(ui);
    } else {
        FieldGroup::new(tr("Components")).show(ui, |ui, _| rows(ui));
    }
    events
}

fn fields(ui: &mut Ui, value: &Value) -> EditEvents<Value> {
    match value {
        Value::Bool(on) => {
            let side = SideLabel::new().layout(FieldLayout::After).kind(LabelKind::Hidden);
            Field::new(tr("Value"))
                .side(side)
                .show(ui, |ui, _| crate::toolbar::checkbox::toggle(ui, tr("Value"), *on).map(Value::Bool))
                .inner
                .unwrap_or_default()
        }
        Value::Text(text) => TextField::new(tr("Value"), Bind::given(text.clone())).sizing(Sizing::FillWidth).show(ui).events.map(Value::Text),
        _ => numbers(ui, value),
    }
}

/// One number field per component, each edit carrying the whole value.
fn numbers(ui: &mut Ui, value: &Value) -> EditEvents<Value> {
    let mut shown = value.clone();
    let Some((components, captions)) = parts(&mut shown) else { return EditEvents::new() };
    let (numbers, integer) = components.numbers();
    let mut events = EditEvents::new();
    let vector = captions.len() > 1;
    for (index, (number, caption)) in numbers.into_iter().zip(captions).enumerate() {
        let caption = tr(caption);

        // Vector components use their field’s leading slot for the axis name
        let edits = if vector {
            Field::new(caption)
                .layout(FieldLayout::Inside)
                .sizing(Sizing::FillWidth)
                .show(ui, |ui, _| number_field(ui, caption, number, integer))
                .inner
                .unwrap_or_default()
        } else {
            number_field(ui, caption, number, integer)
        };
        events.extend(edits.map(|typed| with_component(value, index, typed.unwrap_or(number))));
    }
    events
}

/// Whether `number`, a stored `f32` widened to `f64`, is a whole number of hundredths: 0.1 is, though it is not exactly
/// ten hundredths.
pub(crate) fn in_hundredths(number: f64) -> bool {
    ((number * 100.0).round() / 100.0) as f32 == number as f32
}

/// A number field named `caption`: a float shows up to 3 decimals and moves by hundredths; an integer shows whole
/// numbers, steps by 1 and scrubs a tenth per point.
fn number_field(ui: &mut Ui, caption: &'static str, number: f64, integer: bool) -> EditEvents<Option<f64>> {
    let field = NumberField::new(caption, Bind::given(Some(number))).sizing(Sizing::FillWidth);
    // At least two decimals and at most three ("0.00", "0.125"), as 0.4.1's fields showed.
    let two = in_hundredths(number);
    let field = if integer {
        field.scrub_step(0.1).fixed_decimals(0).commit_decimals(0)
    } else if two {
        field.step(0.01).fixed_decimals(2)
    } else {
        field.step(0.01).max_decimals(3)
    };
    crate::properties::number_events(field.show(ui), ui)
}

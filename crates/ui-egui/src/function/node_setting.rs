//! Labelled controls for the function nodes whose stored value is an encoded setting: a swizzle's source components,
//! a sampler's image index and mode, and a while loop's iteration limit. The stored values stay as they were, so
//! a graph saves and reloads the same.

use crate::toolbar::dropdown::Picker as _;
use craft_behavior::value::EditEvents;
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::form::{FieldDecimals, SliderField, SliderFieldLayout};
use craft_ui::pickers::Select;
use egui::Ui;
use materialcraft_engine::core::Value;
use materialcraft_engine::nodes::function::FunctionScope;

use crate::i18n::tr;
use crate::properties::caption;
use crate::value_editor::with_component;

/// The captions of the components of a swizzle's result and of the source components it can read, in index order.
static AXES: [&str; 4] = ["X", "Y", "Z", "W"];
/// The slider's track for a while loop's limit; a typed value may reach past it.
const LOOP_LIMIT_TRACK: std::ops::RangeInclusive<f64> = 0.0..=256.0;

/// What a function node's setting is, by the node's operation id.
enum NodeSetting {
    Swizzle,
    Sampler,
    LoopLimit,
}

fn setting(op: &str) -> Option<NodeSetting> {
    match op {
        "swizzle1" | "swizzle2" | "swizzle3" | "swizzle4" | "iswizzle1" | "iswizzle2" | "iswizzle3" | "iswizzle4" => Some(NodeSetting::Swizzle),
        "samplecol" | "samplelum" => Some(NodeSetting::Sampler),
        "while" => Some(NodeSetting::LoopLimit),
        _ => None,
    }
}

/// A sampler's mode as the filtering and addressing the evaluator reads from it (`operation.rs`): 0 is nearest with
/// repeat, 2 nearest with clamp, 3 bilinear with clamp, and every other value bilinear with repeat.
pub(crate) fn sample_mode_parts(mode: i32) -> (bool, bool) {
    match mode {
        0 => (false, false),
        2 => (false, true),
        3 => (true, true),
        _ => (true, false),
    }
}

/// The sampler's mode for bilinear or nearest filtering and clamped or repeated addressing.
pub(crate) fn sample_mode(bilinear: bool, clamp: bool) -> i32 {
    i32::from(bilinear) | (i32::from(clamp) << 1)
}

/// `value`, a sampler's `[image input, mode]`, with the mode replaced and the image input kept.
pub(crate) fn with_sample_mode(value: &Value, mode: i32) -> Value {
    crate::value_editor::with_component(value, 1, f64::from(mode))
}

/// Draw the controls for node operation `op` holding `value` in a function of `scope`; `None` when the operation has
/// no labelled controls.
pub(crate) fn show(ui: &mut Ui, op: &str, value: &Value, scope: FunctionScope, images: Option<&[i32]>) -> Option<EditEvents<Value>> {
    Some(match (setting(op)?, value) {
        (NodeSetting::Swizzle, _) => swizzle(ui, &swizzle_selectors(value, swizzle_width(op))?),
        (NodeSetting::Sampler, Value::Int2([image, mode])) => sampler(ui, value, *image, *mode, scope, images),
        (NodeSetting::LoopLimit, Value::Int(limit)) => loop_limit(ui, *limit),
        _ => return None,
    })
}

/// The number of components a swizzle's result has: the digit its operation id ends in.
fn swizzle_width(op: &str) -> usize {
    op.chars().last().and_then(|digit| digit.to_digit(10)).map_or(1, |digit| digit.clamp(1, 4) as usize)
}

/// The source selectors of a swizzle with `width` result components, read from the stored value as the evaluator
/// reads it: a single number selects the same source for every component and a shorter vector is padded with 0.
/// `None` for a value that is no integer selector.
fn swizzle_selectors(value: &Value, width: usize) -> Option<Vec<i32>> {
    let lanes = match value {
        Value::Int(a) => [*a; 4],
        Value::Int2([a, b]) => [*a, *b, 0, 0],
        Value::Int3([a, b, c]) => [*a, *b, *c, 0],
        Value::Int4(lanes) => *lanes,
        _ => return None,
    };

    Some(lanes.into_iter().take(width).collect())
}

/// The stored value of a swizzle with these selectors, one per result component.
fn swizzle_value(selectors: &[i32]) -> Value {
    match *selectors {
        [a] => Value::Int(a),
        [a, b] => Value::Int2([a, b]),
        [a, b, c] => Value::Int3([a, b, c]),
        _ => Value::Int4(std::array::from_fn(|index| selectors.get(index).copied().unwrap_or(0))),
    }
}

/// One source component per result component of the swizzle. The source's width is not known to the panel, so
/// all four sources are offered.
fn swizzle(ui: &mut Ui, selectors: &[i32]) -> EditEvents<Value> {
    let sources: Vec<Entry<i32>> = AXES.iter().zip(0..).map(|(axis, index)| Entry::new(index, tr(axis))).collect();
    let mut events = EditEvents::new();
    for (index, (source, axis)) in selectors.iter().copied().zip(AXES).enumerate() {
        let picked = caption::field(ui, tr(axis))
            .show(ui, |ui, _| Select::new(tr(axis), Bind::given(source), &sources).sizing(Sizing::FillWidth).show_picker(ui).events)
            .inner
            .unwrap_or_default();
        events.extend(picked.map(|source| {
            let mut changed = selectors.to_vec();
            changed[index] = source;
            swizzle_value(&changed)
        }));
    }
    events
}

/// Whether a sampler of `scope` reads its mode as plain filtering: any nonzero mode is bilinear and the addressing
/// comes from the node's tiling, so the mode holds no addressing choice.
fn filtering_only(scope: FunctionScope) -> bool {
    matches!(scope, FunctionScope::Node | FunctionScope::RandomSeed)
}

/// The image input's index and the filtering of a sampler, and its addressing where the scope has that choice.
fn sampler(ui: &mut Ui, value: &Value, image: i32, mode: i32, scope: FunctionScope, images: Option<&[i32]>) -> EditEvents<Value> {
    let filtering_only = filtering_only(scope);
    let (bilinear, clamp) = if filtering_only { (mode != 0, false) } else { sample_mode_parts(mode) };
    let filtering = [Entry::new(false, tr("Nearest")), Entry::new(true, tr("Bilinear"))];
    let addressing = [Entry::new(false, tr("Repeat")), Entry::new(true, tr("Clamp"))];
    let mut events = EditEvents::new();

    let picked = caption::field(ui, tr("Image input"))
        .show(ui, |ui, _| {
            if let Some(images) = images {
                let choices: Vec<_> = images.iter().map(|&index| Entry::new(index, index.to_string())).collect();
                Select::new(tr("Image input"), Bind::given(image), &choices).placeholder(image.to_string()).sizing(Sizing::FillWidth).show_picker(ui).events
            } else {
                // Caller-supplied images of reusable functions are only known at invocation
                craft_ui::text::NumberField::new(tr("Image input"), Bind::given(Some(f64::from(image))))
                    .sizing(Sizing::FillWidth)
                    .fixed_decimals(0)
                    .commit_decimals(0)
                    .range(0.0..=f64::from(i32::MAX))
                    .show(ui)
                    .edit
                    .events
                    .map(|typed| typed.map_or(image, |number| number as i32))
            }
        })
        .inner
        .unwrap_or_default();
    events.extend(picked.map(|index| with_component(value, 0, f64::from(index))));

    let picked = caption::field(ui, tr("Filtering"))
        .show(ui, |ui, _| Select::new(tr("Filtering"), Bind::given(bilinear), &filtering).sizing(Sizing::FillWidth).show_picker(ui).events)
        .inner
        .unwrap_or_default();
    events.extend(picked.map(|bilinear| with_sample_mode(value, sample_mode(bilinear, clamp))));

    if filtering_only {
        return events;
    }

    let picked = caption::field(ui, tr("Addressing"))
        .show(ui, |ui, _| Select::new(tr("Addressing"), Bind::given(clamp), &addressing).sizing(Sizing::FillWidth).show_picker(ui).events)
        .inner
        .unwrap_or_default();
    events.extend(picked.map(|clamp| with_sample_mode(value, sample_mode(bilinear, clamp))));
    events
}

/// A while loop's maximum iteration count; a negative limit means no limit.
fn loop_limit(ui: &mut Ui, limit: i32) -> EditEvents<Value> {
    let field = SliderField::new(tr("Maximum iterations"), Bind::given(f64::from(limit)), LOOP_LIMIT_TRACK)
        .layout(SliderFieldLayout::Inline)
        .step(1.0)
        .field_decimals(FieldDecimals::Step)
        .typed_range(f64::from(i32::MIN)..=f64::from(i32::MAX));
    crate::properties::show_slider(ui, field).edit.events.map(|shown| Value::Int(shown.round() as i32))
}

#[cfg(test)]
mod tests {
    use super::{filtering_only, sample_mode, sample_mode_parts, swizzle_selectors, swizzle_value, swizzle_width, with_sample_mode};
    use crate::value_editor::with_component;
    use materialcraft_engine::core::Value;
    use materialcraft_engine::nodes::function::FunctionScope;

    /// Guards the sampler's stored mode (the engine reads the same encoding): every filtering and addressing pair
    /// survives a round trip, no two pairs share a mode, and the default mode 0 stays nearest with repeat.
    #[test]
    fn a_sampler_mode_round_trips_its_filtering_and_addressing() {
        let pairs = [(false, false), (true, false), (false, true), (true, true)];
        let modes: Vec<i32> = pairs.iter().map(|&(bilinear, clamp)| sample_mode(bilinear, clamp)).collect();
        for (pair, mode) in pairs.iter().zip(&modes) {
            assert_eq!(sample_mode_parts(*mode), *pair);
        }
        let mut distinct = modes.clone();
        distinct.sort_unstable();
        distinct.dedup();

        assert_eq!(distinct.len(), pairs.len(), "modes {modes:?}");
        assert_eq!(sample_mode_parts(0), (false, false), "an untouched sampler stays nearest with repeat");
        assert_eq!(sample_mode_parts(4), (true, false), "other stored modes read as the evaluator reads them: bilinear with repeat");
    }

    /// Changing a sampler's mode keeps its image input and the other way round; a swizzle edit moves one component.
    #[test]
    fn an_edit_changes_only_its_own_component() {
        let sampler = Value::Int2([3, 0]);
        let changed = with_sample_mode(&sampler, sample_mode(true, true));
        let Value::Int2([image, mode]) = changed else { panic!("still an Int2: {changed:?}") };

        assert_eq!(image, 3);
        assert_ne!(mode, 0);

        let swizzle = Value::Int4([0, 1, 2, 3]);

        assert_eq!(with_component(&swizzle, 2, 0.0), Value::Int4([0, 1, 0, 3]));
    }

    /// A swizzle has as many selectors as its result has components, however wide its stored value is: a single
    /// number repeats, a shorter vector is padded with 0 and a wider one is cut, and an edit stores the result's width.
    #[test]
    fn a_swizzle_shows_one_selector_per_result_component() {
        assert_eq!(swizzle_width("swizzle3"), 3);
        assert_eq!(swizzle_width("iswizzle1"), 1);
        assert_eq!(swizzle_selectors(&Value::Int(1), 2), Some(vec![1, 1]));
        assert_eq!(swizzle_selectors(&Value::Int2([2, 3]), 4), Some(vec![2, 3, 0, 0]));
        assert_eq!(swizzle_selectors(&Value::Int4([3, 2, 1, 0]), 1), Some(vec![3]));
        assert_eq!(swizzle_selectors(&Value::Float(1.0), 2), None);
        assert_eq!(swizzle_value(&[1, 0]), Value::Int2([1, 0]));
        assert_eq!(swizzle_value(&[2]), Value::Int(2));
    }

    /// Only a function that runs on a processor's images has an addressing choice; elsewhere the mode is plain filtering.
    #[test]
    fn a_node_function_sampler_has_no_addressing_choice() {
        assert!(filtering_only(FunctionScope::Node));
        assert!(filtering_only(FunctionScope::RandomSeed));
        assert!(!filtering_only(FunctionScope::PixelProcessor));
        assert!(!filtering_only(FunctionScope::FxMap));
    }
}

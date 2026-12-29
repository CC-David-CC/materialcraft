use crate::i18n::tr;
use craft_behavior::Proposal;
use craft_theme::variant::Tone;
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::{Shade, Text};
use craft_ui::notices::Notice;
use craft_ui::runtime::env::Env;
use egui::{Align, Layout, Rect, Ui, UiBuilder};
use materialcraft_engine::{
    FunctionGraphTarget,
    core::{FunctionGraph, Graph},
};

/// Output diagnostics sit over the lower left of the view, independent of graph zoom and the toolbar's layout.
pub(super) fn show(ui: &mut Ui, canvas: Rect, document: &Graph, target: &FunctionGraphTarget, graph: &FunctionGraph) {
    let messages = materialcraft_engine::function_inspection::warnings_for(document, target, graph);
    let expected = materialcraft_engine::function_output::expected_type(document, target);
    if messages.is_empty() && expected.is_none() {
        return;
    }
    let env = Env::of(ui);
    let area = canvas.shrink(env.tokens.space.pad.regular);
    if !area.is_positive() {
        return;
    }

    // Bound the notices to the text so their tooltips do not span the whole canvas.
    let tip = tr("Choose an output of the expected type and connect it to a value source, such as a constant or variable input");
    let mut warnings: Vec<_> = messages.iter().map(|message| Notice::new(Tone::Warn, tr(message).to_owned()).tooltip(tip)).collect();
    let mut label = expected.map(|kind| Text::new(format!("{}: {}", tr("Expected output"), tr(kind.label()))).shade(Shade::Muted));
    let width = warnings
        .iter_mut()
        .map(|warning| warning.measure_in(ui, Proposal::Ideal).x)
        .chain(label.iter_mut().map(|text| text.measure_in(ui, Proposal::Ideal).x))
        .fold(0.0, f32::max)
        .ceil()
        .min(area.width());

    // A separate interaction layer would intercept clicks that should focus the canvas.
    let mut corner =
        ui.new_child(UiBuilder::new().id_salt("function-output").max_rect(area.with_max_x(area.left() + width)).layout(Layout::bottom_up(Align::Min)));
    corner.set_clip_rect(ui.clip_rect().intersect(canvas));
    corner.spacing_mut().item_spacing.y = env.tokens.space.gap.tight;
    for warning in warnings.into_iter().rev() {
        warning.show(&mut corner);
    }
    if let Some(text) = label {
        text.show(&mut corner);
    }
}

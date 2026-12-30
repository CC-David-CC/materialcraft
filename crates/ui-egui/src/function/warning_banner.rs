use crate::{MaterialCraftApp, i18n::tr};
use craft_behavior::Proposal;
use craft_theme::variant::Tone;
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::{Shade, Text};
use craft_ui::notices::Notice;
use craft_ui::runtime::env::Env;
use egui::{Align, Layout, Rect, Ui, UiBuilder};
use materialcraft_engine::{
    FunctionGraphTarget,
    core::{FunctionGraph, FunctionNode, Graph},
};

/// Output diagnostics sit over the lower left of the view, independent of graph zoom and the toolbar's layout.
pub(super) fn show(
    app: &MaterialCraftApp,
    ui: &mut Ui,
    canvas: Rect,
    document: &Graph,
    target: &FunctionGraphTarget,
    graph: &FunctionGraph,
    inspected: Option<u32>,
) {
    let messages = materialcraft_engine::function_inspection::warnings_for(document, target, graph);
    let tip = tr("Choose an output of the expected type and connect it to a value source, such as a constant or variable input");
    let mut warnings: Vec<_> = messages.iter().map(|message| Notice::new(Tone::Warn, tr(message).to_owned()).tooltip(tip)).collect();
    if let Some(node) = inspected.and_then(|id| graph.node(id))
        && let Some(message) = node_warning(document, target, node)
        && !messages.contains(&message)
    {
        warnings.push(Notice::new(Tone::Warn, message));
    }

    if let FunctionGraphTarget::GraphBase { parameter } = target
        && crate::cook::preview_ready(app)
        && let Some((failed, message)) = &app.session.cooked.graph_base_error
        && failed == parameter
        && !messages.contains(message)
    {
        warnings.push(Notice::new(Tone::Bad, tr(message).to_owned()));
    }

    let expected = materialcraft_engine::function_output::expected_type(document, target);
    if warnings.is_empty() && expected.is_none() {
        return;
    }

    let env = Env::of(ui);
    let area = canvas.shrink(env.tokens.space.pad.regular);
    if !area.is_positive() {
        return;
    }

    // Bound the notices to the text so their tooltips do not span the whole canvas
    let mut label = expected.map(|kind| Text::new(format!("{}: {}", tr("Expected output"), tr(kind.label()))).shade(Shade::Muted));
    let width = warnings
        .iter_mut()
        .map(|warning| warning.measure_in(ui, Proposal::Ideal).x)
        .chain(label.iter_mut().map(|text| text.measure_in(ui, Proposal::Ideal).x))
        .fold(0.0, f32::max)
        .ceil()
        .min(area.width());

    // A separate interaction layer would intercept clicks that should focus the canvas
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

/// A selected node can have a problem even if it does not contribute to the output.
fn node_warning(document: &Graph, target: &FunctionGraphTarget, node: &FunctionNode) -> Option<String> {
    if let Some(Err(error)) = &node.source {
        return Some(error.clone());
    }

    if node.missing.is_some() {
        return Some(format!("{} `{}`", tr("Missing function operation"), node.op));
    }

    let index = materialcraft_engine::function_inspection::missing_image_input(document, target, node)?;
    if index < 0 {
        return Some(format!("{} {index}", tr("Invalid image input")));
    }

    if matches!(target, FunctionGraphTarget::GraphBase { .. }) {
        return Some(tr("Graph base functions have no image inputs. Sampling returns zero.").to_owned());
    }

    Some(format!("{} {index} · {}", tr("Image input"), tr("No source connected. Sampling returns zero.")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use materialcraft_engine::core::{BaseParameter, Value};

    #[test]
    fn graph_base_failure_is_visible_without_any_material_nodes() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let mut seed = FunctionGraph::default();
        seed.output = Some(seed.add_constant(Value::Float(1.0)));
        app.session.graph_mut().unwrap().seed_function = Some(seed);
        app.session.cook();

        let mut harness = Harness::builder()
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            })
            .build_ui_state(
                |ui, app: &mut MaterialCraftApp| {
                    let document = app.session.graph().unwrap();
                    let target = FunctionGraphTarget::GraphBase { parameter: BaseParameter::RandomSeed };
                    show(app, ui, ui.max_rect(), document, &target, target.in_graph(document).unwrap(), None);
                },
                app,
            );
        harness.run();

        assert!(harness.query_by_label_contains("graph random seed:").is_some());
    }
}

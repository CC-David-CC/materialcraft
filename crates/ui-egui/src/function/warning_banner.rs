use crate::{MaterialCraftApp, i18n::tr};
use craft_behavior::Proposal;
use craft_theme::variant::Tone;
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::{Shade, Text};
use craft_ui::notices::Notice;
use craft_ui::runtime::env::Env;
use egui::{Align, Layout, Rect, Ui, UiBuilder};
use materialcraft_engine::{
    FunctionGraphTarget, GraphTarget,
    core::{FunctionGraph, FunctionNode, Graph, Value},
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
        && let Some(message) = node_warning(app, document, target, node)
        && !messages.contains(&message)
    {
        warnings.push(Notice::new(Tone::Warn, message));
    }
    if let FunctionGraphTarget::GraphBase { parameter } = target
        && crate::cook::preview_ready(app)
    {
        let prefix = format!("graph {}", parameter.label().to_ascii_lowercase());
        if let Some(message) = app.session.cooked.nodes.values().filter_map(|node| node.error.as_ref()).find(|message| message.starts_with(&prefix))
            && !messages.contains(message)
        {
            warnings.push(Notice::new(Tone::Bad, tr(message).to_owned()));
        }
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

    // Bound the notices to the text so their tooltips do not span the whole canvas.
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

/// A selected node can have a problem even if it does not contribute to the output.
fn node_warning(app: &MaterialCraftApp, document: &Graph, target: &FunctionGraphTarget, node: &FunctionNode) -> Option<String> {
    if let Some(Err(error)) = &node.source {
        return Some(error.clone());
    }
    if node.missing.is_some() {
        return Some(format!("{} `{}`", tr("Missing function operation"), node.op));
    }
    if !matches!(node.op.as_str(), "samplecol" | "samplelum") {
        return None;
    }
    if matches!(target, FunctionGraphTarget::GraphBase { .. }) {
        return Some(tr("Graph base functions have no image inputs. Sampling returns zero.").to_owned());
    }
    let Value::Int2([index, _]) = node.value.as_ref()? else { return None };
    let owner = document.node(target.owner()?).ok()?;
    let package = GraphTarget::active(&app.session).package(&app.session).ok()?;
    let pattern = matches!(target, FunctionGraphTarget::Pattern { .. });
    (!image_connected(package, document, owner, pattern, *index))
        .then(|| format!("{} {index} · {}", tr("Image input"), tr("No source connected. Sampling returns zero.")))
}

fn image_connected(
    package: &materialcraft_engine::core::Package,
    graph: &materialcraft_engine::core::Graph,
    owner: &materialcraft_engine::core::Node,
    pattern: bool,
    index: i32,
) -> bool {
    if let Some(prefix) = materialcraft_engine::nodes::image_input_prefix(&owner.def) {
        if owner.def == "fx_map" && !pattern && index == 0 {
            return graph.input_of(owner.id, "background").is_some();
        }

        let slot = index.saturating_sub(i32::from(owner.def == "fx_map" && !pattern));
        return graph.input_of(owner.id, &format!("{prefix}{slot}")).is_some();
    }

    materialcraft_engine::eval::ports(package, graph, owner)
        .0
        .into_iter()
        .filter(|port| port.value_type.is_none())
        .nth(usize::try_from(index).unwrap_or(usize::MAX))
        .is_some_and(|port| graph.input_of(owner.id, &port.id).is_some())
}

mod base_section;
use crate::toolbar::dropdown::Picker as _;
use base_section::base_section;

use super::caption::marked;
use super::{parameter::param_row, section};
use crate::graph::{NodePalette, NodeType};
use crate::{MaterialCraftApp, edit_commit, i18n::tr};
use craft_behavior::IconId;
use craft_behavior::value::EditEvents;
use craft_theme::Srgba;
use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::choice::{Swatch, SwatchShape};
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing, Trigger};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::Row;
use craft_ui::menu::Menu;
use craft_ui::pickers::Select;
use craft_ui::runtime::env::Env;
use craft_ui::style::{StyleCx, TypeRole};
use craft_ui::text::TextField;
use egui::Ui;
use materialcraft_engine::core::{BaseParameter, Node, ParameterInheritance, Value};
use materialcraft_engine::nodes::ParameterDescriptor;
use serde_json::json;

/// Parameter functions carry their identifier in the evaluator's diagnostic. Processor
/// functions compile directly, so their diagnostics have no parameter prefix.
pub(super) fn cook_warning(app: &MaterialCraftApp, node: &Node, parameter: Option<&str>) -> Option<String> {
    let message = app.session.cooked.nodes.get(&node.id)?.error.as_deref()?;
    let affected = if let Some((id, _)) = message.strip_prefix("function of `").and_then(|text| text.split_once("`: ")) {
        (node.functions.contains_key(id) || node.base.functions.keys().any(|key| key.identifier() == id)).then_some(id)
    } else if matches!(node.def.as_str(), "pixel_processor" | "value_processor") {
        Some("function")
    } else {
        None
    };
    (affected == parameter).then(|| tr(message).to_owned())
}

/// A diagnostic without a matching field belongs on the first section of the node.
pub(super) fn node_section(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    id: &str,
    title: &str,
    warning: Option<&str>,
    mut body: impl FnMut(&mut MaterialCraftApp, &mut Ui),
) {
    if let Some(message) = warning {
        let mut pressed = false;
        super::with_controls(ui, id, title, |ui| pressed |= super::caption::warning_button(ui, message), |ui| body(app, ui));
        if pressed {
            app.toast_only(message.to_owned(), true);
        }
    } else {
        section(ui, id, title, |ui| body(app, ui));
    }
}

pub(super) fn identity(app: &mut MaterialCraftApp, ui: &mut Ui, target: materialcraft_engine::GraphTarget, node: &Node) {
    super::section::section_closed(ui, "node-identity", tr("Node details"), |ui| {
        let definition = materialcraft_engine::nodes::find(&node.def);
        let color = {
            let env = Env::of(ui);
            let cx = StyleCx::of_env(ui.ctx(), &env);
            NodePalette::from_style(&cx).tone(NodeType::Material(&node.def))
        };

        let label = node.label.clone();
        let events = Row::new()
            .show(ui, |ui, _| {
                let _ = Swatch::new(tr("Node colour"), Srgba::from(color)).shape(SwatchShape::Bar).read_only(true).show(ui);
                TextField::new(tr("Node label"), Bind::given(label.clone())).role(TypeRole::BodyStrong).sizing(Sizing::FillWidth).show(ui).events.clone()
            })
            .inner
            .unwrap_or_default();
        let _ = edit_commit::send(
            app,
            &events,
            "graph.node.rename",
            |label| json!({"document":target.document,"graph":target.graph,"id": node.id.0, "label": label}),
        );
        if let Some(definition) = definition
            && !definition.description.is_empty()
        {
            let _ = Text::new(tr(definition.description)).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        }
        if let Some((_, source)) = target.package(&app.session).ok().and_then(|p| p.instance_graph(node)) {
            Text::new(source.sbs_path()).show(ui);
        }
    });
}

pub(super) fn portal(app: &mut MaterialCraftApp, ui: &mut Ui, target: materialcraft_engine::GraphTarget, node: &Node, warning: Option<&str>) {
    node_section(app, ui, "specific", tr("Specific parameters"), warning, |app, ui| {
        let Ok(graph) = target.get(&app.session) else { return };
        let options = graph.nodes.iter().filter(|n| n.id != node.id && n.def == "dot").filter_map(|n| Some((n.id.0, n.portal.as_deref()?.name.clone())));
        let source = graph.input_of(node.id, "input").map(|w| w.from.0);
        let (name, link) = super::portal::fields(ui, node.portal.as_deref(), source, options);
        let _ = edit_commit::send(app, &name, "graph.node.portal", |v| json!({"document":target.document,"graph":target.graph,"id":node.id.0,"name":v}));
        let _ = edit_commit::send(app, &link, "graph.node.portal", |v| json!({"document":target.document,"graph":target.graph,"id":node.id.0,"source":v}));
    });
}

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, node: &Node) {
    let definition = materialcraft_engine::nodes::find(&node.def);

    let mut warning = cook_warning(app, node, None);
    if warning.is_none()
        && let Some(error) = app.session.cooked.nodes.get(&node.id).and_then(|result| result.error.as_deref())
    {
        // The owning section can be collapsed or showing a different view.
        Text::new(tr(error).to_owned()).tone(Tone::Bad).show(ui);
    }
    let snapshot = super::caption::saved_graph(app).cloned();
    let saved = snapshot.as_ref().and_then(|graph| graph.node(node.id).ok());

    // A node that makes no image has no image base parameters
    if has_image_base(&node.def) {
        let unsaved = BaseParameter::ALL.map(|p| saved.is_some_and(|saved| super::parameter_control::base_changed(saved, node, p)));
        base_section(app, ui, node, unsaved, warning.take());
    }

    if node.is_graph_port() {
        super::graph_port::show(app, ui, node, warning.as_deref());
        return;
    }

    if node.def == "dot" {
        portal(app, ui, materialcraft_engine::GraphTarget::active(&app.session), node, warning.as_deref());
        return;
    }

    // The node's parameters come before its value inputs
    'own: {
        // Compare against the saved package to mark unsaved parameters
        let unsaved = |id: &str| saved.is_some_and(|saved| super::parameter_control::specific_changed(saved, node, id));
        if node.def == "graph_instance" {
            let any = saved.is_some_and(|saved| saved.params != node.params || saved.functions != node.functions || saved.bindings != node.bindings);
            section(ui, "instance", &marked(tr("Instance parameters"), any), |ui| instance_params(app, ui, node, saved));
            break 'own;
        }

        let Some(definition) = definition else { break 'own };

        if definition.params.is_empty() {
            break 'own;
        }

        let driven = |id: &str| node.functions.contains_key(id) || node.bindings.contains_key(id);
        // A vector driver overrides all four channel weights during evaluation.
        let combined_weights = node.def == "grayscale_conversion" && driven("weights");
        let parameters: Vec<_> = inspector_parameters(definition)
            .into_iter()
            .filter(|p| !combined_weights || !matches!(p.id, "red" | "green" | "blue" | "alpha"))
            .map(|p| (p, driven(p.id) || active(app, node, definition, p.id)))
            .collect();
        let any = definition.params.iter().any(|p| unsaved(p.id)) || (combined_weights && unsaved("weights"));
        let mut expose = None;
        let mut auto = false;
        let mut edit_pattern = false;
        super::section::with_controls(
            ui,
            "specific",
            &marked(tr("Specific parameters"), any),
            |ui| {
                if node.def == "fx_map" {
                    let literal = !node.functions.contains_key("opacity") && !node.bindings.contains_key("opacity");
                    auto |= Button::new(tr("Auto level")).enabled(literal).show(ui).clicked();
                    edit_pattern |= Button::new(tr("Edit")).show(ui).clicked();
                }
                // Offer the same graph-input dialog as a row, for active literal controls.
                let choices: Vec<_> = parameters
                    .iter()
                    .filter(|(p, enabled)| *enabled && !driven(p.id) && !p.resource && materialcraft_engine::core::ValueType::of(&p.default).is_some())
                    .map(|(p, _)| Entry::new(p.id, tr(p.label)))
                    .collect();
                if !choices.is_empty() {
                    let label = tr("Expose as graph input");
                    let help = super::ExposeParameterDialog::help();
                    let button =
                        crate::toolbar::option_button(IconId::new("mc-overflow")).label(label).tooltip(format!("{label}\n{help}")).description(help).show(ui);
                    if let Some(id) = Menu::new(label).opened_by(&button.response, Trigger::Press).pick(ui, &choices).picked {
                        expose = Some(id);
                    }
                }
            },
            |ui| {
                if node.def == "levels" {
                    let mut values = app.controls_for(node.id).levels_values;
                    let modes = [Entry::new(false, tr("Histogram")), Entry::new(true, tr("Values"))];
                    let _ = super::input::button_choices(ui, tr("Levels view"), Bind::bound(&mut values), &modes);
                    app.controls_for(node.id).levels_values = values;
                    if !values {
                        crate::levels_editor::show(app, ui, node);
                        for (parameter, _) in &parameters {
                            if driven(parameter.id) {
                                specific_row(app, ui, node, parameter, unsaved(parameter.id));
                            }
                        }
                        return;
                    }
                }

                if combined_weights && let Some(descriptor) = ParameterDescriptor::for_node(&app.session.pkg, node, "weights") {
                    super::parameter_control::row(app, ui, node, &descriptor, None, |_, _, _| {});
                }

                for (parameter, enabled) in &parameters {
                    if parameter.id == "background"
                        && matches!(node.def.as_str(), "fx_map" | "text" | "svg")
                        && app.session.graph().is_ok_and(|graph| graph.input_of(node.id, "background").is_some())
                    {
                        Text::new(tr("A wire supplies the background. Disconnect it to use the stored color.")).role(TypeRole::Caption).show(ui);
                    }
                    super::enabled_fields(ui, *enabled, |ui| {
                        if parameter.id == "matrix" && matches!(node.def.as_str(), "transformation" | "text") && !driven(parameter.id) {
                            let current = node.params.get(parameter.id).unwrap_or(&parameter.default);
                            super::transform_action::show(app, ui, node.id, parameter.id, current);
                            super::section::section_closed(ui, "transform-matrix", tr("Edit matrix values"), |ui| {
                                specific_row(app, ui, node, parameter, unsaved(parameter.id));
                            });
                        } else {
                            specific_row(app, ui, node, parameter, unsaved(parameter.id));
                        }
                    });
                }
                if node.def == "curve" {
                    let graph = app.session.graph().ok();
                    let color = graph
                        .and_then(|g| {
                            g.input_of(node.id, "input").map(|w| materialcraft_engine::nodes::graph_interface::output_type(g, w.from, &w.from_port) == 1)
                        })
                        .unwrap_or(false);
                    let channels = materialcraft_engine::nodes::atomic::CURVE_CHANNELS;
                    let choices: Vec<_> = if color {
                        channels.iter().enumerate().map(|(i, (_, label))| Entry::new(i, tr(label))).collect()
                    } else {
                        vec![Entry::new(0, tr("Luminance"))]
                    };
                    let mut selected = if color { app.controls_for(node.id).curve_channel } else { 0 };
                    let _ = craft_ui::pickers::Select::new(tr("Curve channel"), Bind::bound(&mut selected), &choices).show_picker(ui);
                    if color {
                        app.controls_for(node.id).curve_channel = selected;
                    }
                    if let Some(p) = channels.get(selected).and_then(|(key, _)| definition.param(key)) {
                        specific_row(app, ui, node, p, unsaved(p.id));
                    }
                }
            },
        );
        if let Some(id) = expose
            && let Err(message) = super::parameter_control::expose(app, node.id, id)
        {
            app.toast(message, true);
        }
        if auto {
            app.run("graph.node.fx_map.auto_level", json!({"id":node.id.0}));
        }
        if edit_pattern {
            app.run("graph.select", json!({"ids":[node.id.0]}));
            crate::graph::actions::invoke(app, ui.ctx(), "graph.node.edit", &serde_json::Value::Null);
        }
    }
    crate::value_input_editor::show(app, ui, node);
    identity(app, ui, materialcraft_engine::GraphTarget::active(&app.session), node);
}

/// Presentation order for composite inspectors. The catalog still owns the parameter types, ranges and editors.
fn inspector_parameters(def: &materialcraft_engine::nodes::NodeDefinition) -> Vec<&materialcraft_engine::nodes::ParameterDefinition> {
    let order: &[&str] = match def.id {
        "bitmap" => &["resource", "resize_method", "colour_space", "color_mode", "resize_mode", "alignment", "padding"],
        "blend" => &["opacity", "mode", "alpha", "color_blending", "crop_shape", "crop"],
        "curve" => &["expose", "repeat"],
        "distance" => &["color_mode", "distance", "combine", "metric"],
        "gradient_dynamic" => &["repeat", "orientation", "position"],
        "gradient_map" => &["color_mode", "repeat", "interpolation", "smoothness", "gradient"],
        "fx_map" => &["color_mode", "background", "render_region", "tiling_region", "cull_outside", "roughness", "opacity"],
        "pixel_processor" => &["color_mode", "function"],
        "svg" => &["resource", "color_mode", "background"],
        "text" => &["color_mode", "text", "fontdata", "fontsize", "alignment", "matrix", "position", "background", "font_color"],
        "transformation" => &["matrix", "offset", "mip_mode", "mip_level", "matte", "filtering"],
        "levels" => &["in_low", "in_mid", "in_high", "out_low", "out_high", "clamp_intermediate"],
        _ => return def.params.iter().collect(),
    };

    order.iter().filter_map(|id| def.param(id)).collect()
}

/// One node parameter's row; a parameter that accepts a function is drawn with its function control.
pub(super) fn specific_row(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    node: &materialcraft_engine::core::Node,
    parameter: &materialcraft_engine::nodes::ParameterDefinition,
    changed: bool,
) {
    let current = node.params.get(parameter.id).unwrap_or(&parameter.default);
    if let Some(descriptor) = ParameterDescriptor::for_node(&app.session.pkg, node, parameter.id)
        && descriptor.supports_function
    {
        super::parameter_control::row(app, ui, node, &descriptor, None, |app, ui, actions| {
            param_row(app, ui, node.id, &node.def, parameter, current, changed, actions)
        });
    } else {
        super::caption::function_parameter(ui);
        param_row(app, ui, node.id, &node.def, parameter, current, changed, &mut |_| {});
    }
}

/// Whether the node produces an image of its own to which base parameters apply.
fn has_image_base(def: &str) -> bool {
    !matches!(def, "input_value" | "output" | "dot")
}

/// Pixel size can be edited independently on each axis even when output dimensions are linked.
pub(super) fn pixel_size(ui: &mut Ui, size: [f32; 2]) -> EditEvents<Value> {
    // The base parameter permits signed sizes outside the usual unit track
    let limit = f64::from(materialcraft_engine::core::BaseParameters::MAX_PIXEL_SIZE);
    crate::value_editor::component_sliders(ui, &Value::Float2(size), Some(&["Pixel width", "Pixel height"]), 0.0..=1.0, -limit..=limit)
}

/// The seed track covers nonnegative 15-bit values. Typing retains the full signed range for nodes.
pub(super) fn seed_slider(ui: &mut Ui, seed: f64, minimum: i32) -> EditEvents<f64> {
    let limits = f64::from(minimum)..=f64::from(i32::MAX);
    let track = super::parameter::soft_track(ui, "seed", 0.0..=f64::from(i16::MAX), seed, &limits, false);
    super::slider_events(ui, |ui| super::parameter::slider(tr("Random seed"), seed, track, 0).typed_range(limits).show(ui))
}

fn base_params(app: &mut MaterialCraftApp, ui: &mut Ui, node: &materialcraft_engine::core::Node, image_input: Option<bool>) {
    base_params_at(app, ui, materialcraft_engine::GraphTarget::active(&app.session), node, image_input);
}

pub(super) fn background_base(app: &mut MaterialCraftApp, ui: &mut Ui, target: materialcraft_engine::GraphTarget, node: &materialcraft_engine::core::Node) {
    base_params_at(app, ui, target, node, image_input_at(app, target, node));
}

fn base_params_at(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    target: materialcraft_engine::GraphTarget,
    node: &materialcraft_engine::core::Node,
    image_input: Option<bool>,
) {
    let active = target == materialcraft_engine::GraphTarget::active(&app.session);
    for parameter in BaseParameter::ALL {
        let descriptor = ParameterDescriptor::base(parameter);
        let driven = if active {
            super::parameter_control::row(app, ui, node, &descriptor, Some((parameter, image_input.is_some())), |_, _, _| {})
        } else {
            let label = tr(parameter.label());
            let mut picked = None;
            super::caption::variable_line(ui, label, |ui| {
                picked = super::parameter_control::inheritance_menu(ui, label, parameter.inheritance(&node.base), image_input.is_some(), None).picked;
            });
            let driven = ui.push_id(parameter, |ui| super::parameter_control::background(app, ui, target, node, &descriptor, Some(parameter))).inner;
            if let Some(mode) = picked {
                let mut params = json!({"document":target.document,"graph":target.graph,"id":node.id,"param":parameter.identifier(),"inheritance":mode});
                if parameter == BaseParameter::OutputSize && !driven {
                    params["value"] = json!(super::output_size::initial(node.base.size_mode, node.base.size, mode));
                }
                edit_commit::run_alone(app, "graph.node.base", params);
            }
            driven
        };
        if driven {
            continue;
        }

        ui.push_id(parameter, |ui| {
            let events = match parameter {
                BaseParameter::OutputSize => {
                    size_control(app, ui, target, node, image_input == Some(true));
                    return;
                }
                BaseParameter::PixelSize => pixel_size(ui, node.base.pixel_size),
                BaseParameter::RandomSeed => seed_slider(ui, f64::from(node.base.seed), i32::MIN).map(|seed| Value::Int(seed.round() as i32)),
                BaseParameter::Format | BaseParameter::PixelRatio | BaseParameter::Tiling => {
                    let absolute = parameter.inheritance(&node.base) == ParameterInheritance::Absolute;
                    let mut value = parameter.value(&node.base);
                    if active
                        && !absolute
                        && let Some(result) = app.session.cooked.nodes.get(&node.id)
                    {
                        value = match parameter {
                            BaseParameter::Format => {
                                parameter.value(&materialcraft_engine::core::BaseParameters { format: result.base.format, ..Default::default() })
                            }
                            BaseParameter::PixelRatio => Value::Int(result.base.pixel_ratio),
                            BaseParameter::Tiling => Value::Int(i32::from(result.base.tiling[0]) | (i32::from(result.base.tiling[1]) << 1)),
                            _ => value,
                        };
                    }

                    let entries: Vec<_> = descriptor.options.iter().enumerate().map(|(index, label)| Entry::new(index as i32, tr(label).to_owned())).collect();
                    super::picker(ui, || Select::new(tr(parameter.label()), Bind::given(value.as_i32().unwrap_or_default()), &entries).enabled(absolute))
                        .map(Value::Int)
                }
            };
            let _ = edit_commit::send(
                app,
                &events,
                "graph.node.base",
                |value| json!({"document":target.document,"graph":target.graph,"id": node.id, "param": parameter.identifier(), "value": value}),
            );
        });
    }
}

fn size_control(app: &mut MaterialCraftApp, ui: &mut Ui, target: materialcraft_engine::GraphTarget, node: &materialcraft_engine::core::Node, connected: bool) {
    use materialcraft_engine::core::SizeMode;

    let key = (target, node.id);
    let linked = app.node_controls.get(&key).and_then(|state| state.linked).unwrap_or(node.base.size[0] == node.base.size[1]);
    let mode = match node.base.size_mode {
        SizeMode::RelativeToInput if !connected => SizeMode::RelativeToParent,
        mode => mode,
    };
    let next = super::output_size::show(
        app,
        ui,
        node.base.size,
        mode,
        linked,
        "graph.node.base",
        |size| json!({"document":target.document,"graph":target.graph,"id": node.id, "param": "outputsize", "value": size}),
    );

    if next != linked {
        app.node_controls.entry(key).or_default().linked = Some(next);
    }
}

/// None for sources. An image port enables input inheritance even before a wire supplies its dimensions.
fn image_input(app: &MaterialCraftApp, node: &materialcraft_engine::core::Node) -> Option<bool> {
    image_input_at(app, materialcraft_engine::GraphTarget::active(&app.session), node)
}

fn image_input_at(app: &MaterialCraftApp, target: materialcraft_engine::GraphTarget, node: &materialcraft_engine::core::Node) -> Option<bool> {
    let definition = materialcraft_engine::nodes::find(&node.def);
    if !node.disabled && definition.is_some_and(|def| def.generator) {
        return None;
    }

    let graph = target.get(&app.session).ok()?;
    let package = target.package(&app.session).ok()?;
    let primary = materialcraft_engine::eval::primary_image_input(package, node);
    let (inputs, _) = materialcraft_engine::eval::ports(package, graph, node);
    let mut eligible =
        inputs.iter().filter(|port| port.kind != materialcraft_engine::nodes::PortKind::Value && primary.is_none_or(|id| id == port.id)).peekable();
    eligible.peek()?;
    Some(eligible.any(|port| graph.input_of(node.id, &port.id).is_some()))
}

fn instance_params(app: &mut MaterialCraftApp, ui: &mut Ui, node: &Node, saved: Option<&Node>) {
    super::instance::show(app, ui, materialcraft_engine::GraphTarget::active(&app.session), node, saved);
}

/// An inactive literal stays visible and disabled. A driven one always keeps its actions.
fn active(app: &MaterialCraftApp, node: &materialcraft_engine::core::Node, definition: &materialcraft_engine::nodes::NodeDefinition, id: &str) -> bool {
    active_at(app, materialcraft_engine::GraphTarget::active(&app.session), node, definition, id)
}

pub(super) fn active_at(
    app: &MaterialCraftApp,
    target: materialcraft_engine::GraphTarget,
    node: &Node,
    definition: &materialcraft_engine::nodes::NodeDefinition,
    id: &str,
) -> bool {
    let graph = target.get(&app.session);
    if node.def == "sharpen" && id == "keep_alpha" {
        return graph.is_ok_and(|g| {
            g.input_of(node.id, "input").is_none_or(|wire| materialcraft_engine::nodes::graph_interface::output_type(g, wire.from, &wire.from_port) != 2)
        });
    }

    let cooked = (target == materialcraft_engine::GraphTarget::active(&app.session) && crate::cook::preview_ready(app))
        .then(|| app.session.cooked.nodes.get(&node.id))
        .flatten()
        .filter(|result| result.error.is_none());
    if node.def == "transformation" && id == "matte" {
        return cooked.is_none_or(|result| result.base.tiling != [true, true]);
    }
    let value = |id: &str| {
        if node.functions.contains_key(id) || node.bindings.contains_key(id) {
            return cooked.and_then(|result| result.parameters.get(id));
        }
        node.params.get(id).or_else(|| definition.param(id).map(|p| &p.default))
    };
    applies(&node.def, id, value, |port| graph.as_ref().is_ok_and(|g| g.input_of(node.id, port).is_some()))
}

/// Whether parameter `id` of a `def` node affects the result, given the node's other values. Rows that do not are
/// shown disabled, as the cook functions ignore them.
fn applies<'a>(def: &str, id: &str, value: impl Fn(&str) -> Option<&'a Value>, connected: impl Fn(&str) -> bool) -> bool {
    match (def, id) {
        // Only fitted images can both leave padding and resample the source
        ("bitmap", "alignment" | "padding") => value("resize_mode").is_none_or(|mode| mode.as_i32() != Some(0)),
        ("bitmap", "resize_method") => value("resize_mode").is_none_or(|mode| mode.as_i32() != Some(2)),
        // Combining needs a source image to combine with
        ("distance", "combine") => connected("source"),
        ("curve", "expose") => !connected("input"),
        ("fx_map" | "svg" | "text", "background") => !connected("background"),
        ("gradient_map", "smoothness") => value("interpolation").is_none_or(|mode| mode.as_i32() == Some(1)),
        ("blend", "crop") => !matches!(value("crop_shape"),Some(Value::Text(shape)) if shape=="disabled"),
        // The matte level only fills transparent pixels when alpha is flattened
        // A driven controller (no literal value) keeps the row enabled
        ("grayscale_conversion", "matte") => value("flatten_alpha").is_none_or(|flatten| flatten.as_bool() == Some(true)),
        // The fixed mip level applies only in manual mip mode
        ("transformation", "mip_level") => value("mip_mode").is_none_or(|mode| mode.as_i32() == Some(1)),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::super::input::install_decimal_point_runtime;
    use super::*;
    use egui_kittest::{
        Harness,
        kittest::{By, NodeT as _, Queryable},
    };
    use materialcraft_engine::core::NodeId;

    /// Guards rows whose controller is driven: the cook may switch them on, so they stay enabled.
    #[test]
    fn a_driven_controller_keeps_its_dependent_row_enabled() {
        let off = Value::Bool(false);
        let literal = |id: &str| (id == "flatten_alpha").then_some(&off);

        assert!(!applies("grayscale_conversion", "matte", literal, |_| true), "a literal off disables the row");
        assert!(applies("grayscale_conversion", "matte", |_| None, |_| true), "a driven controller keeps it enabled");
    }

    #[test]
    fn bitmap_placement_controls_follow_the_resize_mode() {
        for (mode, placed, resampled) in
            [(Some(Value::Enum(0)), false, true), (Some(Value::Enum(1)), true, true), (Some(Value::Enum(2)), true, false), (None, true, true)]
        {
            let value = |id: &str| (id == "resize_mode").then_some(mode.as_ref()).flatten();

            assert_eq!(applies("bitmap", "padding", value, |_| false), placed);
            assert_eq!(applies("bitmap", "alignment", value, |_| false), placed);
            assert_eq!(applies("bitmap", "resize_method", value, |_| false), resampled);
        }
    }

    /// Guards each base enum showing its own value: a fresh node's Pixel ratio reads production's default, Stretch,
    /// whatever the dropdowns before it show.
    #[test]
    fn base_enums_show_their_own_values() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let id = NodeId(app.run("graph.node.add", json!({"def": "curve"})).unwrap()["id"].as_u64().unwrap());
        let mut harness = Harness::builder()
            .with_size(egui::vec2(260.0, 900.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(
                move |ui, app: &mut MaterialCraftApp| {
                    let node = app.session.graph().unwrap().node(id).unwrap().clone();
                    let input = image_input(app, &node);
                    base_params(app, ui, &node, input);
                },
                app,
            );
        harness.run();
        let shown: Vec<String> = harness.get_all(By::new().role(egui::accesskit::Role::ComboBox)).filter_map(|select| select.value()).collect();

        assert!(shown.iter().any(|value| value == "Stretch"), "the Pixel ratio select shows its default: {shown:?}");
        assert!(!shown.iter().any(|value| value == "Square"), "no select shows another parameter's value: {shown:?}");
    }

    /// Guards production's row layout: a parameter row's caption shows once (its row names it without a label of its
    /// own), every vector slider starts at the panel's edge whatever its caption's width, and a base enum's select
    /// fills the panel's width.
    #[test]
    fn parameter_rows_show_one_caption_and_line_up() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.session.graph_mut().unwrap().name = "Source".into();
        app.run("graph.node.add", json!({"def": "output"})).unwrap();
        for (id, label) in [("gap", "Gap"), ("middle", "Middle size")] {
            let input = json!({"id": id, "label": label, "default": {"t": "float2", "v": [0.5, 0.5]}, "editor": "slider"});
            app.run("graph.exposed.add", input).unwrap();
        }
        app.run("file.new", json!({"name": "Target", "template": "empty"})).unwrap();
        let instance = NodeId(app.run("graph.instance.add", json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap());
        let width = 420.0;
        let mut harness = Harness::builder()
            .with_size(egui::vec2(width, 1400.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(
                move |ui, app: &mut MaterialCraftApp| {
                    let node = app.session.graph().unwrap().node(instance).unwrap().clone();
                    let input = image_input(app, &node);
                    base_params(app, ui, &node, input);
                    instance_params(app, ui, &node, None);
                },
                app,
            );

        harness.run();

        for label in ["Gap", "Middle size", "Output format"] {
            let shown = harness.get_all(By::new().label(label)).filter(|node| node.accesskit_node().role() == egui::accesskit::Role::Label).count();

            assert_eq!(shown, 1, "{label} shows one caption");
        }
        let starts: Vec<f32> = harness.get_all(By::new().role(egui::accesskit::Role::Slider).label("X")).map(|slider| slider.rect().left()).collect();

        assert!(starts.len() >= 2 && starts.iter().all(|start| (start - starts[0]).abs() < 0.5), "the vector sliders start in one column: {starts:?}");
        let select = harness.get_all(By::new().role(egui::accesskit::Role::ComboBox)).map(|select| select.rect().width()).fold(0.0, f32::max);

        assert!(select > width / 2.0, "a base enum's select fills the panel: {select}");
    }

    #[test]
    fn instance_properties_show_current_source_values_and_local_overrides() {
        // Keep rounding tolerance below the exposed float's default step of 0.01
        const DISPLAY_TOLERANCE: f64 = 1e-3;

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.session.graph_mut().unwrap().name = "Source".into();
        app.run("graph.node.add", json!({"def": "output"})).unwrap();
        app.run("graph.exposed.add", json!({"id": "amount", "label": "Amount", "default": 0.25})).unwrap();
        app.run("graph.exposed.set", json!({"id": "amount", "value": 0.75})).unwrap();
        app.run("file.new", json!({"name": "Target", "template": "empty"})).unwrap();
        let instance = NodeId(app.run("graph.instance.add", json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap());
        let mut harness = Harness::builder().with_size(egui::vec2(420.0, 200.0)).with_context_setup(install_decimal_point_runtime).build_ui_state(
            move |ui, app: &mut MaterialCraftApp| {
                let node = app.session.graph().unwrap().node(instance).unwrap().clone();
                instance_params(app, ui, &node, None);
            },
            app,
        );
        let shown_amount = |harness: &Harness<'_, MaterialCraftApp>| {
            let field = harness.get(By::new().role(egui::accesskit::Role::SpinButton).label("Amount"));
            field.value().and_then(|text| text.parse::<f64>().ok())
        };

        harness.run();

        assert!((shown_amount(&harness).unwrap() - 0.75).abs() < DISPLAY_TOLERANCE);

        harness.state_mut().run("graph.node.param", json!({"id": instance, "param": "amount", "value": 0.5})).unwrap();
        harness.run();

        assert!((shown_amount(&harness).unwrap() - 0.5).abs() < DISPLAY_TOLERANCE);
    }

    /// Guards #452: inputs the instanced graph groups appear under their group's heading, so equal labels in
    /// different groups stay apart, and ungrouped inputs stay outside any group.
    #[test]
    fn instance_inputs_appear_under_their_graph_groups() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.session.graph_mut().unwrap().name = "Source".into();
        app.run("graph.node.add", json!({"def": "output"})).unwrap();
        app.run("graph.exposed.add", json!({"id": "mix", "label": "Mix", "default": 0.5})).unwrap();
        app.run("graph.exposed.add", json!({"id": "diffuse_contrast", "label": "Contrast", "group": "Diffuse", "default": 0.25})).unwrap();
        app.run("graph.exposed.add", json!({"id": "opacity", "label": "Opacity", "default": 0.5})).unwrap();
        app.run("graph.exposed.add", json!({"id": "height_contrast", "label": "Contrast", "group": "Height", "default": 0.25})).unwrap();
        app.run("graph.exposed.add", json!({"id": "diffuse_hue", "label": "Hue", "group": "Diffuse", "default": 0.5})).unwrap();
        app.run("graph.exposed.add", json!({"id": "gain", "label": "", "default": 0.5})).unwrap();

        app.run("file.new", json!({"name": "Target", "template": "empty"})).unwrap();
        let instance = NodeId(app.run("graph.instance.add", json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap());
        let mut harness = Harness::builder()
            .with_size(egui::vec2(420.0, 900.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(
                move |ui, app: &mut MaterialCraftApp| {
                    let node = app.session.graph().unwrap().node(instance).unwrap().clone();
                    instance_params(app, ui, &node, None);
                },
                app,
            );

        harness.run();
        let top = |label: &str| harness.get_all(By::new().label(label)).map(|node| node.rect().min.y).fold(f32::INFINITY, f32::min);
        let fields: Vec<f32> = harness.get_all(By::new().role(egui::accesskit::Role::SpinButton).label("Contrast")).map(|node| node.rect().min.y).collect();
        let (diffuse, hue, opacity, height) = (top("Diffuse"), top("Hue"), top("Opacity"), top("Height"));

        assert_eq!(fields.len(), 2);
        assert!(top("Mix") < diffuse, "the ungrouped input comes before the groups");
        assert!(fields.iter().any(|&y| y > diffuse && y < hue), "the first Contrast precedes Hue in Diffuse");
        assert!(hue < opacity && opacity < height, "Opacity stays between the complete Diffuse group and Height");
        assert!(fields.iter().any(|&y| y > height), "the other sits in Height");
        assert!(top("gain").is_finite());
        assert!(top("Parameter actions: gain").is_finite());
        assert!(top("Parameter actions: Mix").is_finite());
    }

    /// Guards #453: an instance hides an input while its visibility condition is false and shows it once the
    /// controlling input changes.
    #[test]
    fn instance_inputs_follow_their_visibility_conditions() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.session.graph_mut().unwrap().name = "Source".into();
        app.run("graph.node.add", json!({"def": "output"})).unwrap();
        app.run("graph.exposed.add", json!({"id": "mode", "label": "Mode", "default": 0})).unwrap();
        app.run("graph.exposed.add", json!({"id": "amount", "label": "Amount", "default": 0.5})).unwrap();
        let graph = app.session.graph_mut().unwrap();
        if let Some(amount) = graph.exposed.iter_mut().find(|entry| entry.id == "amount") {
            amount.visible_if = "input[\"mode\"] == 1".into();
        }
        app.run("file.new", json!({"name": "Target", "template": "empty"})).unwrap();
        let instance = NodeId(app.run("graph.instance.add", json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap());
        let mut harness = Harness::builder()
            .with_size(egui::vec2(420.0, 400.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(
                move |ui, app: &mut MaterialCraftApp| {
                    let node = app.session.graph().unwrap().node(instance).unwrap().clone();
                    instance_params(app, ui, &node, None);
                },
                app,
            );

        harness.run();
        let shown = |harness: &Harness<'_, MaterialCraftApp>| harness.query_all(By::new().label("Amount")).count() > 0;

        assert!(!shown(&harness), "hidden while mode is 0");

        harness.state_mut().run("graph.node.param", json!({"id": instance, "param": "mode", "value": 1})).unwrap();
        harness.run();

        assert!(shown(&harness), "shown once mode is 1");
    }

    #[test]
    fn instance_visibility_reads_a_wired_value_and_keeps_literal_priority() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.session.graph_mut().unwrap().name = "Source".into();
        app.run("graph.node.add", json!({"def": "output"})).unwrap();
        app.run("graph.exposed.add", json!({"id": "mode", "label": "Mode", "default": {"t": "int", "v": 0}})).unwrap();
        app.run("graph.exposed.add", json!({"id": "amount", "label": "Amount", "default": 0.5})).unwrap();
        app.run("graph.node.add", json!({"def": "input_value", "params": {"identifier": "mode", "default": {"t": "int", "v": 0}}})).unwrap();
        app.session.graph_mut().unwrap().exposed.iter_mut().find(|entry| entry.id == "amount").unwrap().visible_if = "input[\"mode\"] == 1".into();
        app.run("file.new", json!({"name": "Target", "template": "empty", "size": 16})).unwrap();
        let instance = NodeId(app.run("graph.instance.add", json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap());
        let source = NodeId(app.run("graph.node.add", json!({"def": "value_processor"})).unwrap()["id"].as_u64().unwrap());
        let function = materialcraft_engine::core::FunctionGraph::constant(Value::Int(1));
        app.run("graph.function.set", json!({"target": {"kind": "parameter", "node": source, "parameter": "function"}, "function": function})).unwrap();
        app.run("graph.connect", json!({"from": source, "to": instance, "toPort": "mode"})).unwrap();
        app.session.cook();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(420.0, 400.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(
                move |ui, app: &mut MaterialCraftApp| {
                    let node = app.session.graph().unwrap().node(instance).unwrap().clone();
                    instance_params(app, ui, &node, None);
                },
                app,
            );
        harness.run();
        let shown = |harness: &Harness<'_, MaterialCraftApp>| harness.query_all(By::new().label("Amount")).count() > 0;

        assert!(harness.state().session.cooked.nodes[&instance].error.is_none());
        assert_eq!(harness.state().session.cooked.value(source, 0), Some(&Value::Int(1)));
        assert!(shown(&harness), "mode is supplied by the cooked wire");

        harness.state_mut().run("graph.function.set", json!({"target": {"kind": "parameter", "node": source, "parameter": "function"}, "function": materialcraft_engine::core::FunctionGraph::constant(Value::Int(0))})).unwrap();
        harness.state_mut().session.cook();
        harness.run();

        assert!(!shown(&harness), "the new cooked wire hides the input");

        harness.state_mut().session.dirty = true;
        harness.run();

        assert!(shown(&harness), "an unavailable cooked value leaves the input visible");

        let function = materialcraft_engine::core::FunctionGraph::constant(Value::Int(1));
        harness
            .state_mut()
            .run("graph.function.set", json!({"target": {"kind": "parameter", "node": source, "parameter": "function"}, "function": function}))
            .unwrap();
        harness.state_mut().run("graph.node.param", json!({"id": instance, "param": "mode", "value": 0})).unwrap();
        harness.state_mut().session.cook();
        harness.run();

        assert!(harness.state().session.cooked.nodes[&instance].error.is_none());
        assert_eq!(harness.state().session.cooked.value(source, 0), Some(&Value::Int(1)));
        assert!(!shown(&harness), "a stored argument takes priority over the wire");
    }

    /// Guards the review of #453: a condition reads an integer exactly and a float as the decimal it was typed as.
    #[test]
    fn visibility_conditions_compare_stored_numbers_exactly() {
        use materialcraft_engine::graph_visibility::condition_number;

        let shown = |condition: &str, value: Value| materialcraft_engine::core::visibility::visible(condition, |_| condition_number(&value));

        assert!(shown("input.x == 16777217", Value::Int(16777217)));
        assert!(shown("input.x == 0.1", Value::Float(0.1)));
        assert!(!shown("input.x == 0.1", Value::Float(0.2)));
    }

    /// Guards the review of #453: an input a function drives is not judged by its stale literal, so it stays shown while
    /// no cooked value is current.
    #[test]
    fn a_driven_input_stays_shown_while_it_has_no_cooked_value() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.session.graph_mut().unwrap().name = "Source".into();
        app.run("graph.node.add", json!({"def": "output"})).unwrap();
        app.run("graph.exposed.add", json!({"id": "mode", "label": "Mode", "default": 0})).unwrap();
        app.run("graph.exposed.add", json!({"id": "amount", "label": "Amount", "default": 0.5})).unwrap();
        let graph = app.session.graph_mut().unwrap();
        if let Some(amount) = graph.exposed.iter_mut().find(|entry| entry.id == "amount") {
            amount.visible_if = "input[\"mode\"] == 1".into();
        }
        app.run("file.new", json!({"name": "Target", "template": "empty"})).unwrap();
        let instance = NodeId(app.run("graph.instance.add", json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap());
        if let Some(node) = app.session.graph_mut().unwrap().nodes.iter_mut().find(|node| node.id == instance) {
            node.functions.insert("mode".into(), Default::default());
        }
        let mut harness = Harness::builder()
            .with_size(egui::vec2(420.0, 400.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(
                move |ui, app: &mut MaterialCraftApp| {
                    let node = app.session.graph().unwrap().node(instance).unwrap().clone();
                    instance_params(app, ui, &node, None);
                },
                app,
            );

        harness.run();

        assert!(harness.query_all(By::new().label("Amount")).count() > 0);
    }

    /// Guards #454: an integer list whose stored values skip numbers shows its option names, not a number slider.
    #[test]
    fn an_instance_list_with_its_own_values_shows_the_option_names() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.session.graph_mut().unwrap().name = "Source".into();
        app.run("graph.node.add", json!({"def": "output"})).unwrap();
        app.run("graph.exposed.add", json!({"id": "startup", "label": "Startup", "default": {"t": "int", "v": 10}})).unwrap();
        let graph = app.session.graph_mut().unwrap();
        if let Some(startup) = graph.exposed.iter_mut().find(|entry| entry.id == "startup") {
            startup.options = vec!["First".into(), "Tenth".into(), "Custom".into()];
            startup.option_values = vec![0, 10, 1000];
        }
        app.run("file.new", json!({"name": "Target", "template": "empty"})).unwrap();
        let instance = NodeId(app.run("graph.instance.add", json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap());
        let mut harness = Harness::builder()
            .with_size(egui::vec2(420.0, 300.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(
                move |ui, app: &mut MaterialCraftApp| {
                    let node = app.session.graph().unwrap().node(instance).unwrap().clone();
                    instance_params(app, ui, &node, None);
                },
                app,
            );

        harness.run();

        assert!(
            harness.query_all(By::new().value("Tenth")).count() + harness.query_all(By::new().label("Tenth")).count() > 0,
            "the stored 10 shows as its name"
        );
        assert_eq!(harness.query_all(By::new().role(egui::accesskit::Role::SpinButton).label("Startup")).count(), 0, "no number field");
    }

    /// Guards #462: the matte level is disabled until flatten alpha is on, as the cook ignores it before.
    #[test]
    fn the_matte_level_is_disabled_until_alpha_is_flattened() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let id = NodeId(app.run("graph.node.add", json!({"def": "grayscale_conversion"})).unwrap()["id"].as_u64().unwrap());
        let mut harness = Harness::builder()
            .with_size(egui::vec2(320.0, 1400.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(
                move |ui, app: &mut MaterialCraftApp| {
                    let node = app.session.graph().unwrap().node(id).unwrap().clone();
                    show(app, ui, &node);
                },
                app,
            );

        harness.run();
        let check = |harness: &Harness<'_, MaterialCraftApp>, disabled: bool| {
            use egui::accesskit::Role;
            for (role, label) in [(Role::ColorWell, "Matte level"), (Role::Slider, "Grayscale"), (Role::SpinButton, "Grayscale")] {
                let control = harness.get_by_role_and_label(role, label);

                assert_eq!(control.accesskit_node().is_disabled(), disabled, "{label} ({role:?})");
            }
        };
        check(&harness, true);
        harness.state_mut().run("graph.node.param", json!({"id": id, "param": "flatten_alpha", "value": true})).unwrap();
        harness.run();
        check(&harness, false);
    }

    /// The node properties of a fresh Blur in a harness.
    fn blur_harness() -> Harness<'static, MaterialCraftApp> {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let id = NodeId(app.run("graph.node.add", json!({"def": "blur"})).unwrap()["id"].as_u64().unwrap());
        app.session.modified = false;

        Harness::builder().with_size(egui::vec2(320.0, 1200.0)).with_context_setup(install_decimal_point_runtime).build_ui_state(
            move |ui, app: &mut MaterialCraftApp| {
                let node = app.session.graph().unwrap().node(id).unwrap().clone();
                show(app, ui, &node);
            },
            app,
        )
    }

    #[test]
    fn both_axes_fit_beside_one_link_when_the_dock_narrows() {
        use egui::accesskit::Role;
        let mut h = blur_harness();
        for width in [270.0, 180.0] {
            h.set_size(egui::vec2(width, 1200.0));
            h.run();
            let link = h.get_by_role_and_label(Role::Button, "Link width and height").rect();
            let axes = ["Width", "Height"].map(|name| h.get_by_role_and_label(Role::Slider, name).rect());
            assert!((link.width() - link.height()).abs() < 1.0);
            assert!(link.center().y > axes[0].center().y && link.center().y < axes[1].center().y);
            assert!(axes.iter().all(|track| track.width() > link.width() && track.right() <= link.left()));
            assert_eq!(axes[0].x_range(), axes[1].x_range());
            let scales = h.query_all_by_role_and_label(Role::Label, "Parent x 1").map(|node| node.rect()).collect::<Vec<_>>();
            assert_eq!(scales.len(), axes.len());
            assert!(scales.iter().all(|scale| scale.right() <= link.left() && scale.width() > link.width()));
            let first = h.get_by_role_and_label(Role::Label, "Width").rect();
            if width > 200.0 {
                assert!(first.y_range().intersects(axes[0].y_range()));
            } else {
                assert!(first.bottom() <= axes[0].top());
            }
        }
    }

    #[test]
    fn size_captions_include_the_smallest_absolute_size() {
        let mut harness = blur_harness();
        let graph = harness.state_mut().session.graph_mut().unwrap();
        graph.nodes[0].base.size_mode = materialcraft_engine::core::SizeMode::Absolute;
        graph.nodes[0].base.size = [0, 1];

        harness.run();

        assert!(harness.query_by_role_and_label(egui::accesskit::Role::Slider, "Width").is_some());
        assert!(harness.query_by_role_and_label(egui::accesskit::Role::Label, "1 px").is_some());
    }

    #[test]
    fn size_captions_include_the_largest_relative_offset() {
        let mut harness = blur_harness();
        let graph = harness.state_mut().session.graph_mut().unwrap();
        graph.nodes[0].base.size_mode = materialcraft_engine::core::SizeMode::RelativeToInput;
        graph.nodes[0].base.size = [13, 0];

        harness.run();

        let width = harness.get_by_role_and_label(egui::accesskit::Role::Label, "Width").rect();
        let scale = harness.get_by_role_and_label(egui::accesskit::Role::Label, "Parent x 8192").rect();

        assert!(scale.left() >= width.right() && scale.y_range().intersects(width.y_range()));

        let app = harness.state_mut();
        let blur = app.session.graph().unwrap().nodes[0].id;
        let source = app.run("graph.node.add", json!({"def":"uniform"})).unwrap()["id"].as_u64().unwrap();
        app.run("graph.connect", json!({"from":source,"fromPort":"output","to":blur.0,"toPort":"input"})).unwrap();
        harness.run();

        assert!(harness.query_by_role_and_label(egui::accesskit::Role::Label, "Input x 8192").is_some());
    }

    #[test]
    fn relinking_an_unequal_node_size_copies_width_once_and_keeps_height_read_only() {
        use egui::accesskit::Role;

        let mut harness = blur_harness();
        let app = harness.state_mut();
        app.session.graph_mut().unwrap().nodes[0].base.size = [-1, 0];
        app.session.reset_history();
        harness.run();
        assert!(!harness.get_by_role_and_label(Role::Slider, "Height").accesskit_node().is_disabled());
        harness.get_by_role_and_label(Role::Button, "Link width and height").click();
        harness.run();

        assert_eq!(harness.state().session.graph().unwrap().nodes[0].base.size, [-1, -1]);
        assert!(harness.get_by_role_and_label(Role::Slider, "Height").accesskit_node().is_disabled());
        harness.state_mut().run("edit.undo", json!({})).unwrap();
        harness.run();
        assert_eq!(harness.state().session.graph().unwrap().nodes[0].base.size, [-1, 0]);
        assert!(harness.get_by_role_and_label(Role::Slider, "Height").accesskit_node().is_disabled());
    }

    #[test]
    fn a_filter_can_inherit_before_connection_while_a_source_cannot() {
        let mut harness = blur_harness();
        let app = harness.state_mut();
        let source = NodeId(app.run("graph.node.add", json!({"def":"uniform"})).unwrap()["id"].as_u64().unwrap());
        let graph = app.session.graph().unwrap();

        assert_eq!(image_input(app, &graph.nodes[0]), Some(false));
        assert_eq!(image_input(app, graph.node(source).unwrap()), None);
    }

    #[test]
    fn width_link_is_local_to_the_package_with_the_selected_node() {
        use egui::accesskit::Toggled;

        let mut harness = blur_harness();

        harness.run();
        let original = harness.state().session.document_id;
        let link = By::new().role(egui::accesskit::Role::Button).label("Link width and height");
        let lock = harness.get(link.clone()).rect();
        let tracks: Vec<_> = harness
            .query_all(By::new().role(egui::accesskit::Role::Slider))
            .filter(|n| matches!(n.accesskit_node().label().as_deref(), Some("Width" | "Height")))
            .map(|n| n.rect())
            .collect();

        assert_eq!(tracks.len(), 2);
        assert!(tracks.iter().all(|r| r.right() <= lock.left()));
        assert!(lock.center().y >= tracks[0].top() && lock.center().y <= tracks[1].bottom());
        harness.get(link.clone()).click();
        harness.run();

        assert_eq!(harness.get(link.clone()).accesskit_node().data().toggled(), Some(Toggled::False));

        let app = harness.state_mut();
        app.run("file.new", json!({"name": "Other", "template": "empty", "newPackage": true})).unwrap();
        app.run("graph.node.add", json!({"def": "blur"})).unwrap();

        harness.run();

        assert_eq!(harness.get(link.clone()).accesskit_node().data().toggled(), Some(Toggled::True));

        harness.state_mut().run("package.activate", json!({"document": original})).unwrap();
        harness.run();

        assert_eq!(harness.get(link).accesskit_node().data().toggled(), Some(Toggled::False));
    }

    /// Guards the review's parameter layout (#347): a parameter's caption sits above its control, and a slider's track
    /// lies left of its number on the same line.
    #[test]
    fn a_parameter_caption_sits_above_its_slider_and_the_track_left_of_its_number() {
        let mut harness = blur_harness();

        harness.run();

        let caption =
            harness.get_all(By::new().label("Intensity")).find(|node| node.accesskit_node().role() == egui::accesskit::Role::Label).expect("caption").rect();
        let track = harness.get_all(By::new().role(egui::accesskit::Role::Slider).label("Intensity")).next().expect("slider").rect();
        let number = harness.get_all(By::new().role(egui::accesskit::Role::SpinButton).label("Intensity")).next().expect("number").rect();
        assert!(caption.bottom() <= track.top() + 0.5, "the caption {caption:?} sits above the slider {track:?}");
        assert!(track.right() <= number.left() + 0.5, "the track {track:?} lies left of the number {number:?}");
        assert!((track.center().y - number.center().y).abs() < 4.0, "the track and the number share a line: {track:?} {number:?}");
    }

    /// A stored `f32` is a number of hundredths when it is the nearest `f32` to one, so 0.1 and 0.3 show two decimals as
    /// 0.5 does, and a value with a third decimal does not.
    #[test]
    fn single_precision_values_count_in_hundredths() {
        use crate::value_editor::in_hundredths;
        for hundredths in [0.0_f32, 0.1, 0.3, 0.5, 0.75, 1.0, 12.34] {
            assert!(in_hundredths(f64::from(hundredths)), "{hundredths}");
        }
        for other in [0.125_f32, 0.001, 0.333, 1.005] {
            assert!(!in_hundredths(f64::from(other)), "{other}");
        }
    }

    /// Ordinary material scalars show the shortest text that round-trips to the stored float.
    #[test]
    fn a_parameter_slider_shows_whole_numbers_and_preserves_fractional_precision() {
        let mut harness = blur_harness();
        harness.run();
        let id = harness.state().session.graph().unwrap().nodes.last().map(|node| node.id).unwrap();
        for value in [3.0_f32, 3.12567] {
            harness.state_mut().run("graph.node.param", json!({"id": id.0, "param": "intensity", "value": value})).unwrap();
            harness.run();
            let field = harness.get_by_role_and_label(egui::accesskit::Role::SpinButton, "Intensity");

            assert_eq!(field.value().as_deref(), Some(value.to_string().as_str()));
            assert_eq!(field.accesskit_node().numeric_value().map(|shown| shown as f32), Some(value));
        }
    }

    /// Guards the review's unsaved marks (#347): an edited parameter's caption and its section title end with " *"
    /// until the package is saved.
    #[test]
    fn an_edited_parameter_shows_the_unsaved_mark_until_a_save() {
        let mut harness = blur_harness();
        harness.run();

        let shows = |harness: &Harness<'_, MaterialCraftApp>, label: &str| harness.query_all(By::new().label(label)).next().is_some();
        assert!(!shows(&harness, "Intensity *"), "a saved value carries no mark");

        let id =
            harness.state().session.selection.first().copied().or_else(|| harness.state().session.graph().unwrap().nodes.last().map(|node| node.id)).unwrap();
        harness.state_mut().run("graph.node.param", json!({"id": id.0, "param": "intensity", "value": 3.0})).unwrap();
        harness.run();

        assert!(shows(&harness, "Intensity *"), "the edited parameter is marked");
        assert!(shows(&harness, "Specific parameters *") || shows(&harness, "SPECIFIC PARAMETERS *"), "and so is its section");

        harness.state_mut().session.modified = false;
        harness.run();

        assert!(!shows(&harness, "Intensity *"), "a save clears the mark");
    }
}

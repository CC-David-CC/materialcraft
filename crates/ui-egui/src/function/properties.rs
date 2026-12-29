use crate::toolbar::dropdown::Picker as _;
use crate::{MaterialCraftApp, graph::node_selection, i18n::tr};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::Text;
use egui::Ui;
use materialcraft_engine::{
    FunctionGraphTarget, GraphTarget,
    core::{BaseParameter, FunctionGraph, Graph, Value, ValueType},
    nodes::function::{FunctionScope, SystemVariable, input_identifiers, node_label, node_types, output_node},
};

/// The body belongs to its caller. A graph output and a function's single return value have separate identities.
pub(crate) fn body(app: &mut MaterialCraftApp, ui: &mut Ui, host: GraphTarget, document: &Graph, target: &FunctionGraphTarget) {
    let Ok(function) = target.in_graph(document) else { return };
    let owner = target.owner().and_then(|id| document.node(id).ok());
    let scope = target.scope_in(document);
    crate::properties::plain_page(ui, |ui| {
        let context = match target {
            FunctionGraphTarget::GraphBase { parameter } => format!("{} · {}", document.display_name(), tr(parameter.label())),
            FunctionGraphTarget::Pattern { owner, node, parameter } => {
                let mode = crate::properties::pattern_graph(document, *owner)
                    .and_then(|graph| graph.nodes.iter().find(|candidate| candidate.id == *node))
                    .is_some_and(|node| materialcraft_engine::nodes::pattern::quadrant_mode(node.kind, parameter));
                let phase = if mode { tr("Before traversal") } else { tr("During traversal") };
                format!("{phase} · #{node} · {parameter}")
            }
            FunctionGraphTarget::Dynamic { parameter, .. } => parameter.clone(),
            FunctionGraphTarget::Base { parameter, .. } => tr(parameter.label()).to_owned(),
            _ => owner.map(crate::graph::node_label).unwrap_or_else(|| document.display_name().to_owned()),
        };
        Text::new(context).show(ui);
        let result = output_node(function);
        let types = node_types(function);
        let kind = result.and_then(|node| types.as_ref().ok()?.get(&node.id)).copied().and_then(ValueType::from_code);
        let actual = result.map(|node| format!("{} #{} · {}", tr(node_label(node)), node.id, kind.map_or(tr("Unknown"), |kind| tr(kind.label()))));
        Text::new(format!("{} · {}", tr("Function result"), actual.as_deref().unwrap_or_else(|| tr("No output selected")))).show(ui);
        if let Some(expected) = materialcraft_engine::function_output::expected_type(document, target) {
            let scalar = matches!(target, FunctionGraphTarget::Pattern { parameter, .. } if parameter == "opacity")
                || matches!(target, FunctionGraphTarget::Dynamic { parameter, .. } if owner.is_some_and(|owner| materialcraft_engine::nodes::accepts_scalar_function(&owner.def, parameter)));
            let mut label = tr(expected.label()).to_owned();
            if scalar && expected == ValueType::Float4 {
                label.push_str(&format!(" / {}", tr(ValueType::Float.label())));
            }
            Text::new(format!("{} · {label}", tr("Expected type"))).show(ui);
        }
        if let FunctionGraphTarget::GraphBase { parameter } = target {
            let fallback = if *parameter == BaseParameter::RandomSeed { Value::Int(document.seed) } else { Value::Int2(document.output_size_setting().1) };
            crate::properties::display_value(ui, "Stored value", &fallback);
            for message in materialcraft_engine::function_inspection::warnings_for(document, target, function) {
                Text::new(tr(&message).to_owned()).tone(craft_theme::variant::Tone::Warn).show(ui);
            }
            if host == GraphTarget::active(&app.session) && crate::cook::preview_ready(app) {
                let prefix = format!("graph {}", parameter.label().to_ascii_lowercase());
                if let Some(message) = app.session.cooked.nodes.values().filter_map(|node| node.error.as_deref()).find(|message| message.starts_with(&prefix)) {
                    Text::new(tr(message).to_owned()).tone(craft_theme::variant::Tone::Bad).show(ui);
                }
            }
            let active =
                host == GraphTarget::active(&app.session) && app.function_editor.as_ref().and_then(|editor| editor.command_target()).as_ref() == Some(target);
            if !active && craft_ui::buttons::Button::new(tr("Edit function graph...")).show(ui).clicked() {
                crate::graph::subgraph_navigation::open_graph_base(app, host, *parameter);
            }
        } else if let Err(error) = types {
            Text::new(error).tone(craft_theme::variant::Tone::Bad).show(ui);
        }
        let variables = SystemVariable::ALL.into_iter().filter(|variable| variable.available_in(scope)).map(SystemVariable::name).collect::<Vec<_>>();
        Text::new(format!("{} · {}", tr("System variables"), variables.join(", "))).show(ui);
        if scope == FunctionScope::ValueProcessor {
            Text::new(tr("$depth, $depthpow2 and $number are zero in a value processor.")).show(ui);
        }
        for input in &document.exposed {
            if let Some(kind) = ValueType::of(&input.default) {
                Text::new(format!("{} · {} ({})", tr("Graph input"), input.id, tr(kind.label()))).show(ui);
            }
        }
    });
    if let Some(owner) = owner {
        crate::value_input_editor::show_at(app, ui, host, owner);
    }
}

fn current(app: &MaterialCraftApp) -> Option<(&FunctionGraph, u32)> {
    let editor = app.function_editor.as_ref()?;
    let graph = editor.current(app)?;
    let id = node_selection::inspected(&editor.selection, editor.inspected_node)?;
    graph.node(id)?;
    Some((graph, id))
}

pub(crate) fn title(app: &MaterialCraftApp) -> Option<String> {
    if let Some((graph, id)) = current(app) {
        return Some(format!("{} - {}", node_label(graph.node(id)?), tr("Properties")));
    }
    let crate::function::FunctionTarget::GraphBase(parameter) = &app.function_editor.as_ref()?.target else { return None };
    Some(format!("{} · {} - {}", app.session.graph().ok()?.display_name(), tr(parameter.label()), tr("Properties")))
}

pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) -> bool {
    let Some((_, id)) = current(app) else { return false };
    let Some(target) = app.function_editor.as_ref().and_then(|editor| editor.command_target()) else { return false };
    show_at(app, ui, materialcraft_engine::GraphTarget::active(&app.session), &target, id)
}

pub(crate) fn show_at(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    document_graph: materialcraft_engine::GraphTarget,
    target: &materialcraft_engine::FunctionGraphTarget,
    id: u32,
) -> bool {
    let Ok(snapshot) = document_graph.get(&app.session).cloned() else { return false };
    let Ok(graph) = target.in_graph(&snapshot) else { return false };
    let Some(node) = graph.node(id) else { return false };
    let op = &node.op;
    let missing = node.missing.is_some();
    let portal = (op == "passthrough").then(|| {
        let peers = graph
            .nodes
            .iter()
            .filter(|n| n.id != id && n.op == "passthrough")
            .filter_map(|n| Some((u64::from(n.id), n.portal.as_deref()?.name.clone())))
            .collect::<Vec<_>>();
        (node.portal.clone(), node.inputs.first().copied().flatten().map(u64::from), peers)
    });

    let salt = (document_graph, target, "function-node", id);
    let fields = |app: &mut MaterialCraftApp, ui: &mut Ui| {
        let types = node_types(graph);
        let result = types.as_ref().ok().and_then(|types| types.get(&id)).copied().and_then(ValueType::from_code);
        let output = output_node(graph).is_some_and(|node| node.id == id);
        let role = if output { tr("Function result") } else { tr("Output type") };
        let _ = craft_ui::display::Text::new(format!("{role} · {}", result.map_or(tr("Unknown"), |kind| tr(kind.label())))).show(ui);
        if let FunctionGraphTarget::GraphBase { parameter } = target {
            Text::new(format!("{} · {} ({})", snapshot.display_name(), tr(parameter.label()), tr(parameter.value_type().label()))).show(ui);
            if matches!(node.op.as_str(), "samplecol" | "samplelum") {
                Text::new(tr("Graph base functions have no image inputs. Sampling returns zero.")).tone(craft_theme::variant::Tone::Warn).show(ui);
            }
        }
        if let Err(error) = &types {
            let _ = craft_ui::display::Text::new(error.clone()).tone(craft_theme::variant::Tone::Bad).show(ui);
        }
        for (index, name) in input_identifiers(node).enumerate() {
            let source = node.inputs.get(index).copied().flatten().and_then(|id| graph.node(id));
            let kind = source
                .and_then(|source| types.as_ref().ok()?.get(&source.id).copied())
                .or_else(|| node.instance.as_ref()?.inputs.get(index).map(|port| port.type_code))
                .and_then(ValueType::from_code);
            let state = source
                .map(|source| format!("{} #{}", tr(node_label(source)), source.id))
                .or_else(|| node.instance.as_ref()?.defaults.get(name).map(crate::graph::value_text::value_text))
                .unwrap_or_else(|| tr("Unconnected").to_owned());
            let kind = kind.map(|kind| format!(" ({})", tr(kind.label()))).unwrap_or_default();
            let _ = craft_ui::display::Text::new(format!("{name}{kind} · {state}")).show(ui);
        }

        if let Some(instance) = &node.instance {
            let package = if instance.package.is_empty() { tr("This package") } else { tr(&instance.package) };
            let _ = craft_ui::display::Text::new(format!("{}: {package}", tr("Source"))).show(ui);
            let _ = craft_ui::display::Text::new(tr(&instance.graph).to_owned()).show(ui);
            if let Some(Err(error)) = &node.source {
                let _ = craft_ui::display::Text::new(error.clone()).tone(craft_theme::variant::Tone::Bad).show(ui);
            }
        }

        if missing {
            let _ = craft_ui::display::Text::new(tr("Missing function operation")).tone(craft_theme::variant::Tone::Bad).show(ui);
            return;
        }

        if let Some((settings, source, peers)) = &portal {
            crate::properties::section(ui, "function-dot", tr("Specific parameters"), |ui| {
                let (name, link) = crate::properties::portal::fields(ui, settings.as_deref(), *source, peers.iter().cloned());

                let _ = crate::edit_commit::send(
                    app,
                    &name,
                    "graph.function.edit",
                    |v| serde_json::json!({"document":document_graph.document,"graph":document_graph.graph,"target":target,"edit":{"action":"portalName","id":id,"name":v},"merge":true}),
                );
                let _ = crate::edit_commit::send(
                    app,
                    &link,
                    "graph.function.edit",
                    |v| serde_json::json!({"document":document_graph.document,"graph":document_graph.graph,"target":target,"edit":{"action":"portalInput","id":id,"source":v}}),
                );
            });
            return;
        }

        // Ignore legacy constants on operations without parameters
        if materialcraft_engine::nodes::function::default_value(op).is_none() {
            return;
        }

        let Some(value) = &node.value else { return };

        let variable = op.starts_with("get_") || matches!(op.as_str(), "set" | "isdefined");

        // A standalone function can run inside a processor, so its samplers keep their addressing choice
        let scope = match (&target, target.scope_in(&snapshot)) {
            (materialcraft_engine::FunctionGraphTarget::Graph, materialcraft_engine::nodes::function::FunctionScope::Node) => {
                materialcraft_engine::nodes::function::FunctionScope::PixelProcessor
            }
            (_, scope) => scope,
        };
        let images = if matches!(op.as_str(), "samplecol" | "samplelum") {
            target.owner().and_then(|id| {
                let graph = document_graph.get(&app.session).ok()?;
                let owner = graph.node(id).ok()?;
                let package = document_graph.package(&app.session).ok()?;
                let current = match value {
                    Value::Int2([index, _]) => Some(*index),
                    _ => None,
                };
                let pattern = matches!(target, materialcraft_engine::FunctionGraphTarget::Pattern { .. });
                if let Some(index) = current
                    && !image_connected(package, graph, owner, pattern, index)
                {
                    let message = format!("{} {index} · {}", tr("Image input"), tr("No source connected. Sampling returns zero."));
                    let _ = craft_ui::display::Text::new(message).tone(craft_theme::variant::Tone::Bad).show(ui);
                }
                Some(image_slots(package, graph, owner, pattern, current))
            })
        } else {
            None
        };
        let events = if let Some(events) = super::node_setting::show(ui, op, value, scope, images.as_deref()) {
            events
        } else if variable && let Value::Text(name) = value {
            crate::properties::caption::variable(ui, tr("Variable name"), false);
            let mut entries = vec![craft_ui::contract::Entry::new(String::new(), String::new())];
            if let Ok(variables) = target.variables_in(&snapshot, id) {
                entries.extend(variables.into_iter().map(|v| craft_ui::contract::Entry::new(v.name.clone(), v.name)));
            }
            let mut shown = name.clone();
            let output = craft_ui::pickers::ComboBox::new(tr("Variable name"), craft_ui::contract::Bind::bound(&mut shown), &entries)
                .placeholder(tr("Variable name"))
                .sizing(craft_ui::contract::Sizing::FillWidth)
                .show_picker(ui);
            output.edit.events.map(Value::Text)
        } else {
            if !matches!(value, Value::Bool(_)) {
                crate::properties::caption::variable(ui, tr("Value"), false);
            }
            if let Value::Color(rgba) = value {
                crate::view3d::property_colors::graph_input(
                    app,
                    ui,
                    (document_graph, target, id),
                    tr("Value"),
                    *rgba,
                    crate::view3d::property_colors::Channels::Rgba,
                )
                .map(Value::Color)
            } else if op.starts_with("const_") {
                let track = if op.starts_with("const_int") { -5.0..=5.0 } else { -1.0..=1.0 };
                crate::value_editor::literal(ui, value, track, false)
            } else {
                crate::value_editor::show(ui, value)
            }
        };

        let _ = crate::edit_commit::send(
            app,
            &events,
            "graph.function.edit",
            |value| serde_json::json!({"document":document_graph.document, "graph":document_graph.graph, "target":target, "edit":{"action":"value", "id":id, "value":value}, "merge":true}),
        );
    };
    // The portal's disclosure spans the dock and supplies its own field insets.
    if portal.is_some() && !missing {
        crate::properties::inspect(app, ui, salt, fields);
    } else {
        crate::properties::inspect_fields(app, ui, salt, fields);
    }
    true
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

/// Connected and explicitly declared indices, plus a stored selection that lost its wire.
pub(crate) fn image_slots(
    package: &materialcraft_engine::core::Package,
    graph: &materialcraft_engine::core::Graph,
    owner: &materialcraft_engine::core::Node,
    pattern: bool,
    stored: Option<i32>,
) -> Vec<i32> {
    // Image indices exclude value ports and the FX-Map background
    let ports = materialcraft_engine::eval::ports(package, graph, owner).0;
    let mut slots: Vec<_> = ports
        .iter()
        .filter(|port| port.value_type.is_none())
        .skip(usize::from(pattern))
        .enumerate()
        .filter_map(|(index, port)| {
            let slot = materialcraft_engine::nodes::image_input_prefix(&owner.def)
                .and_then(|prefix| port.id.strip_prefix(prefix))
                .and_then(|suffix| suffix.parse::<u8>().ok());
            if !slot.is_some_and(|slot| owner.image_inputs.get(&slot) == Some(&true)) && graph.input_of(owner.id, &port.id).is_none() {
                return None;
            }

            slot.map(|slot| i32::from(slot) + i32::from(owner.def == "fx_map" && !pattern)).or_else(|| i32::try_from(index).ok())
        })
        .collect();
    if let Some(stored) = stored
        && !slots.contains(&stored)
    {
        slots.push(stored);
    }
    slots
}

#[cfg(test)]
mod tests {
    use crate::function::{FunctionEditor, FunctionTarget};
    use crate::{MaterialCraftApp, UiState};
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{By, Queryable};
    use materialcraft_engine::core::{FunctionGraph, NodeId, Value};
    use serde_json::json;

    fn inspect_selection(app: MaterialCraftApp) -> Harness<'static, MaterialCraftApp> {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(320.0, 600.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(
                |ui, app: &mut MaterialCraftApp| {
                    super::show(app, ui);
                },
                app,
            );
        harness.run();

        harness
    }

    fn standalone(op: &str, value: Value) -> Harness<'static, MaterialCraftApp> {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.run("file.new", json!({"kind": "function"})).unwrap();
        let mut graph = FunctionGraph::default();
        let id = graph.add(op, &[], Some(value));
        app.run("graph.function.set", json!({"function": graph})).unwrap();
        let mut editor = FunctionEditor::standalone(app.session.graph);
        editor.selection = vec![id];
        app.function_editor = Some(editor);

        inspect_selection(app)
    }

    /// Guards the labelled controls of the encoded-setting nodes: the panel names a swizzle's components, a sampler's
    /// filtering and addressing and a loop's limit instead of showing the raw numbers.
    #[test]
    fn encoded_settings_show_their_names() {
        let cases: [(&str, Value, &[&str]); 3] = [
            ("iswizzle2", Value::Int2([0, 1]), &["X", "Y"]),
            ("samplecol", Value::Int2([0, 0]), &["Image input", "Filtering", "Addressing"]),
            ("while", Value::Int(32), &["Maximum iterations"]),
        ];
        for (op, value, names) in cases {
            let harness = standalone(op, value);
            for name in names {
                assert!(harness.get_all(By::new().label(name)).next().is_some(), "{op} shows {name}");
            }
        }
    }

    #[test]
    fn function_constants_show_one_track_per_component_and_keep_precise_typed_values() {
        use egui::{Event, Key, Modifiers};
        use egui_kittest::kittest::NodeT as _;

        let constants = [
            ("const_float1", Value::Float(0.0)),
            ("const_float2", Value::Float2([0.0; 2])),
            ("const_float3", Value::Float3([0.0; 3])),
            ("const_float4", Value::Float4([0.0; 4])),
            ("const_int1", Value::Int(0)),
            ("const_int2", Value::Int2([0; 2])),
            ("const_int3", Value::Int3([0; 3])),
            ("const_int4", Value::Int4([0; 4])),
        ];
        for (index, (op, initial)) in constants.into_iter().enumerate() {
            let mut harness = standalone(op, initial.clone());
            let id = super::current(harness.state()).unwrap().1;
            harness.state_mut().session.reset_history();
            let count = index % 4 + 1;
            let names: &[&str] = if count == 1 { &["Value"] } else { &["X", "Y", "Z", "W"][..count] };
            let limit = if index < 4 { 1.0 } else { 5.0 };
            let tracks: Vec<_> = names
                .iter()
                .map(|name| {
                    let track = harness.get_by_role_and_label(Role::Slider, name);

                    assert_eq!((track.accesskit_node().min_numeric_value(), track.accesskit_node().max_numeric_value()), (Some(-limit), Some(limit)));
                    track.rect()
                })
                .collect();

            assert!(tracks.windows(2).all(|pair| pair[0].bottom() <= pair[1].top()), "{op} stacks its tracks vertically");
            let field = names.last().unwrap();
            harness.get_by_role_and_label(Role::SpinButton, field).click();
            harness.step();
            harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
            harness.step();
            let number = if index < 4 { -123.45678_f64 } else { 1_234_567_891.0 };
            let separator = craft_i18n::Format::new(&craft_i18n::Region::system(), craft_i18n::Digits::Locale).separators().0;
            harness.event(Event::Text(number.to_string().replace('.', &separator.to_string())));
            harness.step();
            harness.key_press(Key::Enter);
            harness.run();
            let current = |app: &MaterialCraftApp| {
                materialcraft_engine::FunctionGraphTarget::Graph.current(&app.session).unwrap().node(id).unwrap().value.clone().unwrap()
            };
            assert_eq!(current(harness.state()), crate::value_editor::with_component(&initial, count - 1, number), "{op} keeps the typed value");
            harness.state_mut().run("edit.undo", json!({})).unwrap();

            assert_eq!(current(harness.state()), initial);
            assert!(!harness.state().session.can_undo());
        }
    }

    #[test]
    fn unsupported_setting_shapes_keep_the_caption_and_number_field() {
        for (op, value) in [("swizzle2", Value::Float(1.0)), ("samplecol", Value::Int(0))] {
            let harness = standalone(op, value);

            for role in [Role::Label, Role::SpinButton] {
                assert!(harness.query_all(By::new().role(role).label("Value")).next().is_some(), "{op} shows {role:?}");
            }
        }
    }

    #[test]
    fn sampler_choices_use_image_indices_with_value_inputs_and_sparse_connections() {
        use materialcraft_engine::core::{Graph, Package, ValueType};
        let mut graph = Graph::new("Sampler");
        let package = Package::new("Inputs");
        let source = graph.add_node("uniform", [0.0; 2]);
        for (def, prefix, pattern) in [("pixel_processor", "input", false), ("fx_map", "pattern", true)] {
            let owner = graph.add_node(def, [0.0; 2]);
            graph.node_mut(owner).unwrap().input_values.insert("exposure".to_owned(), ValueType::Float);
            let indices = |g: &Graph, stored| super::image_slots(&package, g, g.node(owner).unwrap(), pattern, stored);

            assert!(indices(&graph, None).is_empty());
            assert_eq!(indices(&graph, Some(0)), [0]);
            graph.connect(source, "output", owner, &format!("{prefix}2")).unwrap();

            assert_eq!(indices(&graph, Some(2)), [2]);
            assert_eq!(indices(&graph, Some(1)), [2, 1]);
        }
    }

    #[test]
    fn a_parameter_sampler_inherits_addressing_from_its_node() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let owner = NodeId(app.run("graph.node.add", json!({"def": "blur"})).unwrap()["id"].as_u64().unwrap());
        let mut graph = FunctionGraph::default();
        let id = graph.add("samplelum", &[], Some(Value::Int2([0, 0])));
        app.session.graph_mut().unwrap().node_mut(owner).unwrap().functions.insert("intensity".into(), graph);
        let mut editor = FunctionEditor::new(app.session.graph, owner, FunctionTarget::Dynamic("intensity".into()));
        editor.selection = vec![id];
        app.function_editor = Some(editor);

        let harness = inspect_selection(app);

        assert!(harness.query_all(By::new().label("Filtering")).next().is_some());
        assert!(harness.query_all(By::new().label("Addressing")).next().is_none());
    }
}

#[cfg(test)]
mod inspector_tests {
    use crate::{MaterialCraftApp, UiState};
    use egui::accesskit::Role;
    use egui_kittest::{
        Harness,
        kittest::{By, Queryable as _},
    };
    use materialcraft_engine::{FunctionGraphTarget, GraphTarget, nodes::function};

    #[test]
    fn function_atomics_show_only_their_authored_controls() {
        for def in function::FUNCTIONS {
            let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
            let target = GraphTarget::active(&app.session);
            let graph = app.session.graph_mut().unwrap().function.get_or_insert_with(Default::default);
            let initial = function::default_value(def.id);
            let id = graph.add(def.id, &[], initial.clone());
            if function::can_be_output(def.id) {
                graph.output = Some(id);
            }
            let mut harness = Harness::builder().with_size(egui::vec2(340.0, 600.0)).build_ui_state(
                move |ui, app: &mut MaterialCraftApp| {
                    super::show_at(app, ui, target, &FunctionGraphTarget::Graph, id);
                },
                app,
            );
            harness.run();
            let has_field = [Role::ComboBox, Role::Slider, Role::SpinButton, Role::CheckBox, Role::TextInput, Role::MultilineTextInput]
                .into_iter()
                .any(|role| harness.query_all(By::new().role(role)).next().is_some());

            assert_eq!(has_field, initial.is_some() || def.id == "passthrough", "{}", def.id);
            for absent in ["Base parameters", "Value inputs", "Node label", "Output node"] {
                assert!(harness.query_all_by_label(absent).next().is_none(), "{}: {absent}", def.id);
            }
        }
    }
}

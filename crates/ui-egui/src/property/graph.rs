use super::{input::input_editor, section, section_closed};
use crate::edit_commit;
use crate::{
    MaterialCraftApp,
    i18n::{tr, trf},
};
use craft_behavior::{EditEvent, IconId, Selection};
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{ActivateOn, Bind, CollectionEvent, Entry, ItemCx, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::Row;
use craft_ui::list::{List, ListRow};
use craft_ui::pickers::Select;
use craft_ui::primitives::IconSpec;
use craft_ui::style::TypeRole;
use craft_ui::text::{NumberField, TextField};
use egui::Ui;
use materialcraft_engine::GraphTarget;
use materialcraft_engine::core::{
    BaseParameter, ExposedParameter, Graph, MAX_SIZE_LOG2, MIN_SIZE_LOG2, NodeId, OutputFormat, ParameterInheritance, SizeMode, Value,
};
use materialcraft_engine::graph_visibility::GraphVisibility;
use serde_json::{Value as JsonValue, json};

/// The command parameters for `target`: every graph command carries the document and graph it edits.
pub(super) fn params(target: GraphTarget, mut parameters: JsonValue) -> JsonValue {
    parameters["document"] = json!(target.document);
    parameters["graph"] = json!(target.graph);
    parameters
}

/// Inspector data borrowed from the immutable graph snapshot taken before edits.
struct Snapshot<'a> {
    graph: &'a Graph,
    output_size: Option<(SizeMode, [i32; 2])>,
    seed: f64,
    seed_driven: bool,
    seed_mode: ParameterInheritance,
    format: OutputFormat,
    /// The exposed inputs in first-appearance group order, each with its current value.
    exposed: Vec<(&'a ExposedParameter, &'a Value)>,
    presets: Vec<String>,
    inputs: Vec<(NodeId, String)>,
    outputs: Vec<(NodeId, String)>,
}

impl<'a> Snapshot<'a> {
    fn of(graph: &'a Graph) -> Self {
        // Preserve first-appearance group order and Graph::input_value's
        // first default for duplicate identifiers without rescanning the list.
        let mut groups = std::collections::HashMap::new();
        let mut values = std::collections::HashMap::new();
        let mut rows = Vec::<Vec<_>>::new();
        for entry in &graph.exposed {
            let group = *groups.entry(&entry.group).or_insert_with(|| {
                rows.push(Vec::new());
                rows.len() - 1
            });
            let value = *values.entry(&entry.id).or_insert_with(|| graph.inputs.get(&entry.id).unwrap_or(&entry.default));
            rows[group].push((entry, value));
        }
        let exposed = rows.into_iter().flatten().collect();
        let outputs = graph
            .nodes
            .iter()
            .filter(|node| node.def == "output")
            .map(|node| {
                let usage = node.params.get("usage").and_then(Value::as_i32).unwrap_or(0) as u32;
                let label =
                    format!("{} | {}", materialcraft_engine::core::ComponentUsage::from_index(usage).label, materialcraft_engine::eval::identifier(node));
                (node.id, label)
            })
            .collect();
        Snapshot {
            graph,
            output_size: graph.output_size_function.is_none().then(|| graph.output_size_setting()),
            seed: graph.seed as f64,
            seed_driven: graph.seed_function.is_some(),
            seed_mode: graph.seed_mode,
            format: graph.format,
            exposed,
            presets: graph.presets.iter().map(|preset| preset.name.clone()).collect(),
            inputs: graph.nodes.iter().filter(|n| n.is_graph_port() && n.def != "output").map(|n| (n.id, materialcraft_engine::eval::identifier(n))).collect(),
            outputs,
        }
    }
}

/// Graph attributes and base parameters can be inspected independently of the canvas.
pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget) {
    let Ok(graph) = target.get(&app.session).cloned() else {
        let _ = Text::new(tr("No graph is open")).show(ui);
        return;
    };

    let snapshot = Snapshot::of(&graph);
    if let Some(function) = &graph.function {
        section(ui, "graph-result", tr("Result"), |ui| {
            let declared = materialcraft_engine::core::ValueType::from_code(graph.function_type);
            if let Some(kind) = declared {
                Text::new(format!("{}  {}", tr("Declared type"), tr(kind.label()))).show(ui);
            }
            if let Some(node) = function.output.and_then(|id| function.node(id)) {
                Text::new(format!("{}  {}", tr("Output node"), materialcraft_engine::nodes::function::node_label(node))).show(ui);
                match materialcraft_engine::nodes::function::node_types(function) {
                    Ok(types) => {
                        let kind = types.get(&node.id).and_then(|code| materialcraft_engine::core::ValueType::from_code(*code));
                        Text::new(format!("{}  {}", tr("Result type"), kind.map_or(tr("Unresolved"), |kind| tr(kind.label())))).show(ui);
                    }
                    Err(error) => {
                        Text::new(error).show(ui);
                    }
                }
            } else {
                Text::new(tr("No result node selected")).show(ui);
            }
        });
    } else {
        base_parameters(app, ui, target, &snapshot);
    }

    super::graph_attributes::show(app, ui, target);
    let active = target == GraphTarget::active(&app.session);
    input_parameters(app, ui, target, &snapshot, &graph.name, active);
    if graph.function.is_none() {
        ports(app, ui, target, "graph-ports-in", tr("Inputs"), &snapshot.inputs);
        ports(app, ui, target, "graph-outputs", tr("Outputs"), &snapshot.outputs);
        parent_size(app, ui, target);
        section_closed(ui, "graph-base-functions", tr("Graph base functions"), |ui| base_functions(app, ui, target, &graph));
    }
    section_closed(ui, "graph-origin", tr("Document"), |ui| {
        let path = app.session.open_packages().into_iter().find(|(id, ..)| *id == target.document).and_then(|(_, _, path, _)| path);
        super::package::read_only_field(ui, "document-location", "Location", path.unwrap_or_else(|| tr("Not saved yet")));
        super::package::read_only_field(ui, "graph-path", "Graph path", &graph.sbs_path());
    });
    section_closed(ui, "graph-environment", tr("Evaluation environment"), |ui| environment(app, ui));
}

/// The first edit starts from the stored seed or size offset. Opening a driven setting never replaces the graph.
fn open_base_function(app: &mut MaterialCraftApp, host: GraphTarget, parameter: BaseParameter) {
    let Ok(graph) = host.get(&app.session) else { return };
    let initial = match parameter {
        BaseParameter::RandomSeed if graph.seed_function.is_none() => Some(Value::Int(graph.seed)),
        BaseParameter::OutputSize if graph.output_size_function.is_none() => Some(Value::Int2(graph.output_size_setting().1)),
        _ => None,
    };
    if let Some(value) = initial {
        let function = materialcraft_engine::core::FunctionGraph::constant(value);
        if app.run("graph.baseFunction", params(host, json!({"param":parameter,"function":function}))).is_none() {
            return;
        }
    }
    crate::graph::subgraph_navigation::open_graph_base(app, host, parameter);
}

fn driver_controls(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, parameter: BaseParameter, driven: bool) {
    let label = match (parameter, driven) {
        (BaseParameter::RandomSeed, false) => tr("Create random seed function"),
        (BaseParameter::RandomSeed, true) => tr("Edit random seed function"),
        (_, false) => tr("Create output size function"),
        (_, true) => tr("Edit output size function"),
    };
    if crate::toolbar::option_button(IconId::new("fx")).label(label).tooltip(label).show(ui).clicked() {
        open_base_function(app, target, parameter);
    }
    if driven {
        let remove = if parameter == BaseParameter::RandomSeed { tr("Remove random seed function") } else { tr("Remove output size function") };
        if crate::toolbar::option_button(IconId::new("undo")).label(remove).tooltip(tr("Remove function and restore the stored value")).show(ui).clicked() {
            app.run("graph.baseFunction", params(target, json!({"param":parameter,"function":null})));
        }
    }
}

fn base_functions(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, graph: &Graph) {
    use materialcraft_engine::core::FunctionGraph;
    for (param, driver) in [(BaseParameter::RandomSeed, graph.seed_function.as_ref()), (BaseParameter::OutputSize, graph.output_size_function.as_ref())] {
        let label = param.label();
        ui.push_id((target, param), |ui| {
            super::caption::variable(ui, tr(label), false);
            let key = ui.make_persistent_id(("graph-function", target, param));
            let Some(function) = driver else {
                if super::action_button(ui, tr("Create function from stored value")).show(ui).clicked() {
                    open_base_function(app, target, param);
                    ui.data_mut(|data| data.remove::<String>(key));
                }
                return;
            };

            if super::action_button(ui, tr("Edit function graph...")).icon(IconId::new("mc-edit-graph")).show(ui).clicked() {
                open_base_function(app, target, param);
            }
            let mut draft = ui.data(|data| data.get_temp::<String>(key)).unwrap_or_else(|| serde_json::to_string_pretty(function).unwrap_or_default());
            let name = format!("{} · {}", tr(label), tr("Function JSON"));
            let field = TextField::new(name, Bind::bound(&mut draft)).lines(8).mono().show(ui);
            if !field.events.is_empty() {
                ui.data_mut(|data| data.insert_temp(key, draft.clone()));
            }
            Row::new().show(ui, |ui, _| {
                if super::action_button(ui, tr("Apply")).show(ui).clicked() {
                    match serde_json::from_str::<FunctionGraph>(&draft) {
                        Ok(function) => {
                            if app.run("graph.baseFunction", params(target, json!({"param":param,"function":function}))).is_some() {
                                ui.data_mut(|data| data.remove::<String>(key));
                            }
                        }
                        Err(error) => app.toast(format!("{} · {error}", tr("Bad function")), true),
                    }
                }
                if Button::new(tr("Revert")).show(ui).clicked() {
                    ui.data_mut(|data| data.remove::<String>(key));
                }
                if Button::new(tr("Remove function")).show(ui).clicked() {
                    app.run("graph.baseFunction", params(target, json!({"param":param,"function":null})));
                    ui.data_mut(|data| data.remove::<String>(key));
                }
            });
        });
    }
}

/// These values are supplied by the session, including when a caller evaluates an instance.
fn environment(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let _ = Text::new(tr("These session values affect all open graphs and are excluded from saved projects.")).role(TypeRole::Caption).show(ui);
    let env = app.session.environment;
    for (field, label, current) in [
        ("timeSeconds", "Time (seconds)", f64::from(env.time_seconds)),
        ("u", "UV tile U", f64::from(env.uv_tile[0])),
        ("v", "UV tile V", f64::from(env.uv_tile[1])),
        ("normalFormat", "Normal format code", f64::from(env.normal_format)),
    ] {
        let _ = super::caption::field(ui, tr(label)).show(ui, |ui, _| {
            let time = field == "timeSeconds";
            let range = if time { 0.0..=f64::from(f32::MAX) } else { f64::from(i32::MIN)..=f64::from(i32::MAX) };
            let control = NumberField::named(tr(label), Bind::given(current)).range(range).scrub_step(if time { 0.01 } else { 1.0 }).commit_decimals(if time {
                3
            } else {
                0
            });
            let events = super::number_events(control.show(ui), ui);
            let [u, v] = app.session.environment.uv_tile;
            let _ = edit_commit::send(app, &events, "session.environment", |value| match field {
                "u" => json!({"uvTile":[value.round() as i32,v]}),
                "v" => json!({"uvTile":[u,value.round() as i32]}),
                "normalFormat" => json!({"normalFormat":value.round() as i32}),
                _ => json!({"timeSeconds":value}),
            });
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum InputTab {
    Parameters,
    Preview,
    Presets,
}

fn input_tab(ui: &mut Ui, target: GraphTarget, graph: &Snapshot<'_>, active: bool) -> InputTab {
    let id = egui::Id::unique(("materialcraft.properties.input-tab", target, active));
    let previous = ui.data(|data| data.get_temp::<InputTab>(id)).unwrap_or(InputTab::Parameters);
    let preview = !graph.exposed.is_empty() || !graph.outputs.is_empty() || !graph.inputs.is_empty();
    let mut tab = match previous {
        InputTab::Presets if graph.exposed.is_empty() => InputTab::Parameters,
        InputTab::Preview if !preview => InputTab::Parameters,
        _ => previous,
    };
    let tabs = [
        Entry::new(InputTab::Parameters, tr("Parameters")),
        Entry::new(InputTab::Preview, tr("Preview")).enabled(preview),
        Entry::new(InputTab::Presets, tr("Presets")).enabled(!graph.exposed.is_empty()),
    ];
    let _ = super::input::button_choices(ui, tr("Input parameters"), Bind::bound(&mut tab), &tabs);
    if tab != previous {
        ui.data_mut(|data| data.insert_temp(id, tab));
    }
    tab
}

fn input_parameters(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, snapshot: &Snapshot<'_>, name: &str, active: bool) {
    // Compare only exposed values before the controls borrow the app mutably
    let unsaved: Vec<bool> = {
        let saved = app
            .session
            .saved_package()
            .filter(|_| target.document == app.session.document_id)
            .and_then(|saved| saved.graphs.get(target.graph))
            .filter(|saved| saved.name == name);

        // As in Graph::input_value, the first declaration supplies the default
        let values: std::collections::HashMap<_, _> = saved
            .into_iter()
            .flat_map(|graph| graph.exposed.iter().rev().map(|entry| (&entry.id, graph.inputs.get(&entry.id).unwrap_or(&entry.default))))
            .collect();

        snapshot.exposed.iter().map(|&(entry, current)| values.get(&entry.id).is_some_and(|value| *value != current)).collect()
    };
    let any = unsaved.contains(&true);

    section(ui, "graph-inputs", &super::caption::marked(tr("Input parameters"), any), |ui| {
        let tab = input_tab(ui, target, snapshot, active);
        let visibility = GraphVisibility::new(snapshot.graph);
        if tab == InputTab::Parameters {
            super::graph_declaration::add(app, ui, target, snapshot.graph);
        }
        match tab {
            InputTab::Parameters if snapshot.exposed.is_empty() => {
                let _ = Text::new(tr("Right-click a node parameter > Expose as graph input")).shade(Shade::Muted).show(ui);
            }
            InputTab::Preview => {
                input_previews(app, ui, target, snapshot.graph, &visibility);
                output_previews(app, ui, target, snapshot, &visibility);
                for node in snapshot.graph.nodes.iter().filter(|node| node.def == "input_value" && visibility.port_visible(node)) {
                    let name = materialcraft_engine::eval::identifier(node);
                    super::section::port(ui, &name, (target, node.id, "preview"), |ui| crate::value_input_editor::default_value(app, ui, target, node));
                }
            }
            InputTab::Presets => presets_bar(app, ui, target, snapshot),
            _ => {}
        }
        let mut last_group: Option<&str> = None;
        for (row, (&(exposed, current), changed)) in snapshot.exposed.iter().zip(unsaved.iter().copied()).enumerate() {
            if tab == InputTab::Preview && visibility.evaluate(&exposed.visible_if) == Some(false) {
                continue;
            }
            if last_group != Some(exposed.group.as_str()) && !exposed.group.is_empty() {
                super::caption::break_group(ui);
                let _ = Text::new(exposed.group.clone()).role(TypeRole::SectionCaption).shade(Shade::Muted).show(ui);
            }
            last_group = Some(exposed.group.as_str());

            // Delete ends the caption line, so the control takes the panel's width as every other row's does
            let mut delete = false;
            let mut actions = |ui: &mut Ui| {
                if active && tab == InputTab::Parameters {
                    delete |= IconButton::new(IconId::new("mc-close")).label(tr("Delete input")).show(ui).clicked();
                }
            };
            ui.push_id((target, row, &exposed.id), |ui| {
                super::caption::function_parameter(ui);
                input_editor(app, ui, exposed, current, changed, &mut actions, |app, events| {
                    let _ = edit_commit::send(app, events, "graph.exposed.set", |value| {
                        params(target, json!({"id": exposed.id, "value": serde_json::to_value(value).unwrap_or(JsonValue::Null)}))
                    });
                })
            });
            if tab == InputTab::Parameters {
                let title = format!("{}  ·  {}", tr("Definition"), exposed.id);
                super::section::port(ui, &title, (target, row, "declaration"), |ui| {
                    super::graph_declaration::edit(app, ui, target, snapshot.graph, exposed, active);
                });
            }
            if delete {
                app.run("graph.exposed.delete", params(target, json!({"id": exposed.id})));
            }
        }
    });
}

fn ports(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, key: &str, title: &str, entries: &[(NodeId, String)]) {
    section(ui, key, title, |ui| {
        let output = key == "graph-outputs";
        let choices: &[(&str, &str)] = if output {
            &[("output", "Add output")]
        } else {
            &[("input_color", "Add color input"), ("input_grayscale", "Add grayscale input"), ("input_value", "Add value input")]
        };
        for (def, label) in choices {
            if super::add_action(ui, tr(label)) {
                app.run("graph.port.add", params(target, json!({"def":def})));
            }
        }
        if !output {
            primary_input(app, ui, target);
        }
        for (node, label) in entries {
            super::section::port(ui, label, (target, *node), |ui| {
                let Some(port) = target.get(&app.session).ok().and_then(|graph| graph.node(*node).ok()).cloned() else { return };
                super::graph_port::show_at(app, ui, target, &port, None);
                let remove = trf("Remove {port}", &[("port", label)]);
                if super::remove_action(ui, remove) {
                    app.run("graph.port.remove", params(target, json!({"id":node})));
                }
            });
        }
    });
}

fn primary_input(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget) {
    let Ok(graph) = target.get(&app.session) else { return };
    let mut entries = vec![Entry::new(None, tr("None").to_owned())];
    for node in graph.nodes.iter().filter(|node| matches!(node.def.as_str(), "input_grayscale" | "input_color")) {
        let name = format!("{}  ·  #{}", materialcraft_engine::eval::identifier(node), node.id.0);
        entries.push(Entry::new(Some(node.id), name));
    }
    if entries.len() == 1 && graph.primary_input.is_none() {
        return;
    }
    let label = tr("Primary image input");
    let events = super::picker_field(ui, |ui| super::caption::field(ui, label), || Select::new(label, Bind::given(graph.primary_input), &entries));
    let _ = edit_commit::send(app, &events, "graph.primaryInput", |id| params(target, json!({"id":id})));
}

fn output_previews(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, snapshot: &Snapshot<'_>, visibility: &GraphVisibility<'_>) {
    // Keep the original keys so activating a row after a hidden output still selects the correct node
    let order: Vec<_> = snapshot
        .graph
        .nodes
        .iter()
        .filter(|node| node.def == "output")
        .enumerate()
        .filter_map(|(index, node)| visibility.port_visible(node).then_some(index))
        .collect();
    if order.is_empty() {
        return;
    }

    let shown = app.session.view2d.node.filter(|_| target == GraphTarget::active(&app.session));
    section(ui, "graph-output-previews", tr("Output previews"), |ui| {
        let selection = order.iter().copied().find(|&index| Some(snapshot.outputs[index].0) == shown).map_or_else(Selection::default, Selection::single);
        let mut item = |index: &usize, _cx: &mut ItemCx<'_, '_, usize>| {
            ListRow::new(snapshot.outputs[*index].1.clone()).icon(IconSpec::svg(IconId::new("mc-node-output")))
        };

        // The outer panel handles scrolling
        let response = List::new(tr("Outputs"))
            .natural_height(true)
            .select(SelectMode::Single)
            .selection(Bind::given(selection))
            .activate(ActivateOn::Click)
            .show_items(ui, &craft_behavior::keyed(order.as_slice(), |index| *index), &mut item);
        for event in response.events {
            if let CollectionEvent::Activate(index) = event
                && let Some((node, _)) = snapshot.outputs.get(index)
            {
                if target != GraphTarget::active(&app.session) && app.run("graph.open", params(target, json!({}))).is_none() {
                    continue;
                }
                app.run("view.2d", json!({"node": node.0}));
            }
        }
    });
}

/// The document's preview dimensions are independent of its local output offsets. Keep them reachable
/// even for an inspected graph whose toolbar belongs to a different document.
fn parent_size(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget) {
    section_closed(ui, "graph-parent-size", tr("Parent size"), |ui| {
        for (axis, label) in [(0usize, "Parent width"), (1, "Parent height")] {
            let Ok(size) = target.get(&app.session).map(|graph| graph.size) else { return };
            let exponent = size[axis].min(MAX_SIZE_LOG2);
            let caption = format!("{}  {} px", tr(label), 1u32 << exponent);
            let range = f64::from(MIN_SIZE_LOG2)..=f64::from(MAX_SIZE_LOG2);
            let events = super::parameter::slider_row(ui, &caption, f64::from(exponent), range, 0);
            let _ = edit_commit::send(app, &events, "graph.size", |value| {
                let mut edited = size;
                edited[axis] = value.round() as u32;
                params(target, json!({"log2": edited}))
            });
        }
    });
}

/// The open material graph's physical size in centimetres: three sliders, x, y and z. Zero means none.
pub(super) fn physical_size(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget) {
    const TRACK_LENGTH_CM: f64 = 100.0;

    section(ui, "graph-physical-size", tr("Physical size (cm)"), |ui| {
        for (axis, label) in ["X", "Y", "Z"].into_iter().enumerate() {
            // Read for each axis, so an edit committed by an earlier axis in this frame is kept
            let Ok(size) = target.get(&app.session).map(|graph| graph.physical_size) else { return };
            let value = f64::from(size[axis]);

            // Typed physical sizes may exceed the one-metre track
            super::caption::caption(ui, label, false);
            let name = format!("{label} {}", tr("physical size"));

            // Preserve typed precision even for values below the track step
            let field = super::parameter::slider(&name, value, 0.0..=value.max(TRACK_LENGTH_CM), 2)
                .typed_range(0.0..=f64::from(f32::MAX))
                .typed_decimals(6)
                // The number shows what typing kept, up to those six decimals, not the track step's two
                .field_decimals(craft_ui::form::FieldDecimals::Look);
            let events = super::slider_events(ui, |ui| field.show(ui));
            let _ = edit_commit::send(app, &events, "graph.context", |shown| {
                let mut edited = size;
                edited[axis] = *shown as f32;
                params(target, json!({"physicalSize": edited}))
            });
        }
    });
}

/// Graph-local exponents are independent of the toolbar's parent resolution and axis lock.
fn output_size(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, graph: &Snapshot<'_>) {
    let label = tr("Output size");
    let Some((mode, size)) = graph.output_size else {
        super::caption::variable_line(ui, label, |ui| driver_controls(app, ui, target, BaseParameter::OutputSize, true));
        Text::new(tr("Controlled by a function")).shade(Shade::Muted).show(ui);
        return;
    };

    let current = match mode {
        SizeMode::Absolute => ParameterInheritance::Absolute,
        SizeMode::RelativeToParent => ParameterInheritance::RelativeToParent,
        SizeMode::RelativeToInput => ParameterInheritance::RelativeToInput,
    };
    let effective = mode;
    let accepts_input =
        current == ParameterInheritance::RelativeToInput || graph.graph.nodes.iter().any(|node| matches!(node.def.as_str(), "input_color" | "input_grayscale"));
    let mut picked = None;
    super::caption::variable_line(ui, label, |ui| {
        driver_controls(app, ui, target, BaseParameter::OutputSize, false);
        picked = super::parameter_control::inheritance_menu(ui, label, current, accepts_input, None).picked;
    });
    if let Some(mode) = picked {
        let value = super::output_size::initial(effective, size, mode);
        edit_commit::run_alone(app, "graph.outputSize", params(target, json!({"inheritance": mode, "value": value})));
    }

    let id = egui::Id::unique(("materialcraft.properties.output-size-link", target));
    let linked = ui.data(|data| data.get_temp::<bool>(id)).unwrap_or(size[0] == size[1]);
    let next = super::output_size::show(app, ui, size, effective, linked, "graph.outputSize", |value| params(target, json!({"value": value})));
    if next != linked {
        ui.data_mut(|data| data.insert_temp(id, next));
    }
}

fn inheritance(ui: &mut Ui, label: &str, current: ParameterInheritance, accepts_input: bool) -> Option<ParameterInheritance> {
    let mut picked = None;
    super::caption::variable_line(ui, label, |ui| {
        if let Some(mode) = super::parameter_control::inheritance_menu(ui, label, current, accepts_input, None).picked {
            picked = Some(mode);
        }
    });
    picked
}

fn output_format(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, format: OutputFormat) {
    let label = tr("Output format");
    let inherited = format == OutputFormat::Inherit;
    let mode = if inherited { ParameterInheritance::RelativeToParent } else { ParameterInheritance::Absolute };
    if let Some(picked) = inheritance(ui, label, mode, false) {
        // Establish the same precision the evaluator uses for a top-level graph without a parent
        let format = if picked == ParameterInheritance::Absolute { "u16" } else { "inherit" };
        edit_commit::run_alone(app, "graph.format", params(target, json!({"format": format})));
    }

    let entries: Vec<_> =
        OutputFormat::ALL.into_iter().filter(|format| *format != OutputFormat::Inherit).map(|format| Entry::new(format, tr(format.label()))).collect();
    let events = super::picker(ui, || Select::new(label, Bind::given(format), &entries).placeholder(tr("Relative to parent")).enabled(!inherited));
    let _ = edit_commit::send(app, &events, "graph.format", |format| params(target, json!({"format": format})));
}

fn pixel_size(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget) {
    let Ok(graph) = target.get(&app.session) else { return };
    let current = graph.pixel_size_mode;
    if let Some(mode) = inheritance(ui, tr("Pixel size"), current, graph.primary_input.is_some() || current == ParameterInheritance::RelativeToInput) {
        edit_commit::run_alone(app, "graph.context", params(target, json!({"pixelSizeMode": mode})));
    }

    // A relative setting is an editable multiplier. Keep its mode when the user edits either axis
    let Ok(graph) = target.get(&app.session) else { return };
    let mode = graph.pixel_size_mode;
    let events = super::node::pixel_size(ui, graph.pixel_size).map(|value| match value {
        Value::Float2(size) => size,
        _ => graph.pixel_size,
    });
    let _ = edit_commit::send(app, &events, "graph.context", |size| params(target, json!({"pixelSize": size, "pixelSizeMode": mode})));
}

/// Edits only the supplied field, so a ratio edit cannot reset inherited tiling or physical dimensions.
fn image_context(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget) {
    use materialcraft_engine::core::BaseParameter;
    let Ok(graph) = target.get(&app.session) else { return };
    let tiling = i32::from(graph.tiling[0]) | (i32::from(graph.tiling[1]) << 1);
    let has_primary = graph.primary_input.is_some();
    let fields = [
        (BaseParameter::PixelRatio, graph.pixel_ratio, graph.pixel_ratio_mode, "pixelRatioMode"),
        (BaseParameter::Tiling, tiling, graph.tiling_mode, "tilingMode"),
    ];
    for (parameter, literal, mode, key) in fields {
        let label = tr(parameter.label());
        if let Some(next) = inheritance(ui, label, mode, has_primary || mode == ParameterInheritance::RelativeToInput) {
            edit_commit::run_alone(app, "graph.context", params(target, json!({(key): next})));
        }

        let descriptor = materialcraft_engine::nodes::ParameterDescriptor::base(parameter);
        let entries: Vec<_> = descriptor.options.iter().enumerate().map(|(i, name)| Entry::new(i as i32, tr(name).to_owned())).collect();
        let absolute = mode == ParameterInheritance::Absolute;
        // The root graph inherits square pixels when no parent supplies the ratio.
        let shown = if !absolute && parameter == BaseParameter::PixelRatio { 1 } else { literal };
        let events = super::picker(ui, || Select::new(label, Bind::given(shown), &entries).enabled(absolute));
        let _ = edit_commit::send(app, &events, "graph.context", |value| {
            let patch = if parameter == BaseParameter::Tiling { json!({"tiling": [value & 1 != 0, value & 2 != 0]}) } else { json!({"pixelRatio": value}) };
            params(target, patch)
        });
    }
}

/// The local settings inherited by the graph's nodes.
fn base_parameters(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, graph: &Snapshot<'_>) {
    section(ui, "graph-base", tr("Base parameters"), |ui| {
        output_size(app, ui, target, graph);
        output_format(app, ui, target, graph.format);
        pixel_size(app, ui, target);
        image_context(app, ui, target);
        let mut randomize = false;
        let mut picked = None;
        super::caption::variable_line(ui, tr("Random seed"), |ui| {
            driver_controls(app, ui, target, BaseParameter::RandomSeed, graph.seed_driven);
            if !graph.seed_driven {
                randomize |= super::parameter_control::randomize_button(ui);
            }
            if let Some(mode) = super::parameter_control::inheritance_menu(
                ui,
                tr("Random seed"),
                graph.seed_mode,
                graph.graph.primary_input.is_some() || graph.seed_mode == ParameterInheritance::RelativeToInput,
                None,
            )
            .picked
            {
                picked = Some(mode);
            }
        });
        if let Some(mode) = picked {
            edit_commit::run_alone(app, "graph.seed", params(target, json!({"inheritance": mode})));
        }
        if graph.seed_driven {
            Text::new(tr("Controlled by a function")).shade(Shade::Muted).show(ui);
            return;
        }

        if randomize {
            let seed = super::parameter_control::random_seed(target.document);
            edit_commit::run_alone(app, "graph.seed", params(target, json!({"seed": seed})));
        }
        let events = super::node::seed_slider(ui, graph.seed, 0);
        let _ = edit_commit::send(app, &events, "graph.seed", |value| params(target, json!({"seed": value.round() as i64})));
    });
}

/// Preview images of the graph's input nodes: a bitmap resource, or (desktop) an image file such as a mesh map baked in TextureCraft
fn input_previews(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, graph: &Graph, visibility: &GraphVisibility<'_>) {
    let mut seen = std::collections::HashSet::new();
    let images: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| matches!(node.def.as_str(), "input_grayscale" | "input_color") && visibility.port_visible(node))
        .map(materialcraft_engine::eval::identifier)
        .filter(|id| seen.insert(id.clone()))
        .collect();
    if images.is_empty() {
        return;
    }

    section(ui, "graph-input-images", tr("Input previews"), |ui| {
        for id in &images {
            input_preview(app, ui, target, id, graph.input_images.get(id), id);
        }
    });
}

pub(super) fn input_preview(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, id: &str, bound: Option<&String>, label: &str) {
    let Ok(package) = target.package(&app.session) else { return };
    let resources: Vec<String> = package
        .resources
        .iter()
        .filter(|resource| {
            !resource.is_mesh()
                && !resource.bytes.is_empty()
                && materialcraft_engine::formats::IMAGE_EXTENSIONS
                    .iter()
                    .any(|ext| resource.file.rsplit_once('.').is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case(ext)))
        })
        .map(|resource| resource.name.clone())
        .collect();
    let mut entries: Vec<Entry<Option<String>>> = vec![Entry::new(None, tr("None").to_owned())];
    entries.extend(resources.iter().map(|name| Entry::new(Some(name.clone()), name.clone())));
    if let Some(missing) = bound.filter(|name| !resources.contains(name)) {
        entries.push(Entry::new(Some(missing.clone()), trf("Unavailable image {name}", &[("name", missing)])).enabled(false));
    }
    let _ = crate::properties::caption::field(ui, label.to_owned()).id_salt(id).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            let events = super::picker(ui, || Select::new(label.to_owned(), Bind::given(bound.cloned()), &entries));
            for event in events.iter() {
                if let EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } = event {
                    match after {
                        Some(resource) => app.run("graph.input.bind", params(target, json!({"identifier": id, "resource": resource}))),
                        None => app.run("graph.input.unbind", params(target, json!({"identifier": id}))),
                    };
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            if IconButton::new(IconId::new("mc-folder")).label(tr("Pick an image file (a mesh map baked in TextureCraft)")).show(ui).clicked() {
                let request = craft_host::PickRequest::open("import").filter("Images", materialcraft_engine::formats::IMAGE_EXTENSIONS);
                let Some(owner) = crate::native_dialogs::GraphRef::inspected(app, target) else { return };
                let then = crate::native_dialogs::Then::BindInput(params(target, json!({"identifier":id})), owner);
                crate::native_dialogs::ask(app, request, then);
            }
        });
    });

    // Read the current binding after the picker. A change of color space must keep the selected resource.
    let Ok(graph) = target.get(&app.session) else { return };
    let Some(resource) = graph.input_images.get(id).filter(|name| resources.contains(name)).cloned() else { return };
    let current = (!graph.input_images_from_file.contains(id)).then(|| graph.input_images_linear.contains(id));
    let entries = [Entry::new(None, tr("From file")), Entry::new(Some(false), "sRGB"), Entry::new(Some(true), tr("Linear"))];
    let label = trf("Color space for {input}", &[("input", &id)]);
    let events = super::picker_field(
        ui,
        |ui| super::caption::field(ui, tr("Color space")).id_salt(("input-color-space", id)),
        || Select::new(label.clone(), Bind::given(current), &entries),
    );
    let _ = edit_commit::send(app, &events, "graph.input.bind", |linear| {
        let mut payload = params(target, json!({"identifier": id, "resource": resource}));
        if let Some(linear) = linear {
            payload["linear"] = json!(linear);
        }
        payload
    });
}

/// Presets: apply one, save the current inputs under a name, delete one
fn presets_bar(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, graph: &Snapshot<'_>) {
    let draft_key = egui::Id::unique(("preset-draft", target));
    let (mut name, mut selected, mut excluded) =
        ui.data(|data| data.get_temp::<(String, Option<String>, std::collections::HashSet<String>)>(draft_key)).unwrap_or_default();
    let entries: Vec<Entry<Option<usize>>> = graph.presets.iter().enumerate().map(|(index, name)| Entry::new(Some(index), name.clone())).collect();
    Row::new().show(ui, |ui, _| {
        let placeholder = if entries.is_empty() { tr("No presets yet") } else { tr("Presets") };
        let current = graph.presets.iter().position(|preset| Some(preset) == selected.as_ref());
        let select = Select::new(tr("Presets"), Bind::given(current), &entries).placeholder(placeholder).enabled(!entries.is_empty());
        let events = super::section::picker_events(ui, select);
        for event in events.iter() {
            if let EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } = event
                && let Some(chosen) = after.and_then(|index| graph.graph.presets.get(index))
            {
                name.clone_from(&chosen.name);
                selected = Some(name.clone());
                excluded = graph.graph.exposed.iter().filter(|entry| !chosen.values.contains_key(&entry.id)).map(|entry| entry.id.clone()).collect();
                app.run("graph.preset.apply", params(target, json!({"name": name})));
            }
        }
        let _ = TextField::new(tr("Preset name"), Bind::bound(&mut name)).placeholder(tr("Preset name")).show(ui);
        let named = !name.trim().is_empty();
        if IconButton::new(IconId::new("mc-save")).label(tr("Save preset")).enabled(named).show(ui).clicked() {
            let ids: Vec<_> = graph.graph.exposed.iter().map(|entry| &entry.id).filter(|id| !excluded.contains(*id)).collect();
            if app.run("graph.preset.save", params(target, json!({"name": name,"ids":ids}))).is_some() {
                name = name.trim().to_owned();
                selected = Some(name.clone());
            }
        }
        if IconButton::new(IconId::new("mc-close")).label(tr("Delete preset")).enabled(graph.presets.contains(&name)).show(ui).clicked() {
            app.run("graph.preset.delete", params(target, json!({"name": name})));
            name.clear();
            selected = None;
            excluded.clear();
        }
    });
    if let Some((index, preset)) = graph.graph.presets.iter().enumerate().find(|(_, preset)| Some(&preset.name) == selected.as_ref()) {
        if super::action_button(ui, tr("Apply preset")).show(ui).clicked() {
            app.run("graph.preset.apply", params(target, json!({"name":preset.name})));
        }
        if !name.trim().is_empty() && name.trim() != preset.name {
            for (label, key) in [("Rename preset", "rename"), ("Duplicate preset", "duplicate")] {
                if Button::new(tr(label)).show(ui).clicked() && app.run("graph.preset.edit", params(target, json!({"name":preset.name,(key):name}))).is_some() {
                    name = name.trim().to_owned();
                    selected = Some(name.clone());
                }
            }
        }
        for (label, to) in [("Move preset earlier", index.checked_sub(1)), ("Move preset later", (index + 1 < graph.presets.len()).then_some(index + 1))] {
            if let Some(to) = to
                && Button::new(tr(label)).show(ui).clicked()
            {
                app.run("graph.preset.edit", params(target, json!({"name":preset.name,"index":to})));
            }
        }
    }
    section_closed(ui, "preset-members", tr("Included parameters"), |ui| {
        let saved = graph.graph.presets.iter().find(|preset| Some(&preset.name) == selected.as_ref());
        for (entry, current) in &graph.exposed {
            let mut include = !excluded.contains(&entry.id);
            let label = if let Some(value) = saved.and_then(|preset| preset.values.get(&entry.id)) {
                let changed = if value != *current { tr("Changed") } else { "" };
                format!("{}   {}   {}", entry.id, crate::graph::value_text::value_text(value), changed)
            } else {
                entry.id.clone()
            };
            for event in super::caption::checkbox(ui, label, include, true).iter() {
                if let EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } = event {
                    include = *after;
                }
            }
            if include {
                excluded.remove(&entry.id);
            } else {
                excluded.insert(entry.id.clone());
            }
        }
    });
    app.preset_name.clone_from(&name);
    ui.data_mut(|data| data.insert_temp(draft_key, (name, selected, excluded)));
}

#[cfg(test)]
mod tests {
    use crate::{MaterialCraftApp, UiState};
    use egui::{Event, Modifiers, PointerButton, accesskit::Role};
    use egui_kittest::{
        Harness,
        kittest::{By, NodeT as _, Queryable},
    };
    use serde_json::json;

    #[test]
    fn preview_hides_conditional_ports_and_keeps_the_next_output_selectable() {
        use materialcraft_engine::{GraphTarget, core::NodeId};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.run("graph.exposed.add", json!({"id":"Detail","label":"Detail","default":materialcraft_engine::core::Value::Bool(false)})).unwrap();
        for (def, name) in [("input_color", "Tint"), ("input_grayscale", "Relief"), ("input_value", "Scale"), ("output", "Pattern")] {
            let id = app.run("graph.node.add", json!({"def":def,"params":{"identifier":name}})).unwrap()["id"].clone();
            app.run("graph.node.port_settings", json!({"id":id,"visibleIf":"input.Detail"})).unwrap();
        }
        let next = app.run("graph.node.add", json!({"def":"output","params":{"identifier":"Surface"}})).unwrap();
        let mut h = Harness::builder()
            .with_size(egui::vec2(460.0, 1000.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            })
            .build_ui_state(
                |ui, app: &mut MaterialCraftApp| {
                    let graph = app.session.graph().unwrap().clone();
                    let target = GraphTarget::active(&app.session);
                    super::input_parameters(app, ui, target, &super::Snapshot::of(&graph), &graph.name, true);
                },
                app,
            );

        h.run();
        h.get_by_label("Preview").click();
        h.run();
        for name in ["Tint", "Relief", "Scale", "Pattern"] {
            assert!(h.query_all_by_label_contains(name).next().is_none(), "{name}");
        }

        h.get(By::new().label_contains("Surface")).click();
        h.run();
        assert_eq!(h.state().session.view2d.node, Some(NodeId(next["id"].as_u64().unwrap())));
        h.get_by_role_and_label(Role::CheckBox, "Detail").click();
        h.run();
        for name in ["Tint", "Relief", "Scale", "Pattern"] {
            assert!(h.query_all_by_label_contains(name).next().is_some(), "{name}");
        }
    }

    #[test]
    fn preview_conditions_and_new_ports_follow_the_pinned_owner() {
        use materialcraft_engine::{
            GraphTarget,
            core::{ExposedParameter, Value},
        };
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let target = GraphTarget::active(&app.session);
        let mut hidden = ExposedParameter::new("Fine", Value::Bool(true));
        hidden.visible_if = "input.Gate".into();
        app.session.graph_mut().unwrap().exposed = vec![ExposedParameter::new("Gate", Value::Bool(false)), hidden];
        app.inspected_graph = Some(target);
        assert!(crate::properties::toggle_pin(&mut app));
        app.run("file.newPackage", json!({"name":"Other"})).unwrap();
        let canvas = app.session.pkg.clone();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(460.0, 2300.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            })
            .build_ui_state(move |ui, app: &mut MaterialCraftApp| super::show(app, ui, target), app);
        harness.run();
        harness.get_by_label("Preview").click();
        harness.run();
        assert!(harness.query_by_role_and_label(Role::CheckBox, "Fine").is_none());
        harness.get_by_role_and_label(Role::CheckBox, "Gate").click();
        harness.run();
        assert!(harness.query_by_role_and_label(Role::CheckBox, "Fine").is_some());
        harness.get_by_role_and_label(Role::Button, "Add grayscale input").click();
        harness.run();
        let session = &harness.state().session;
        assert_eq!(session.pkg, canvas);
        let graph = target.get(session).unwrap();
        assert!(graph.nodes.iter().any(|node| node.def == "input_grayscale"));
        assert_eq!(graph.input_value("Fine"), Some(&Value::Bool(true)));
    }

    #[test]
    fn pinned_inputs_keep_their_values_editable_but_limit_presets_to_their_canvas() {
        use materialcraft_engine::{
            GraphTarget,
            core::{ExposedParameter, Value},
        };

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let target = GraphTarget::active(&app.session);
        let parameter = ExposedParameter::new("Polished", Value::Bool(false));
        app.session.graph_mut().unwrap().exposed.push(parameter.clone());
        app.session.reset_history();
        app.inspected_graph = Some(target);
        assert!(crate::properties::toggle_pin(&mut app));
        let mut harness = Harness::builder()
            .with_size(egui::vec2(420.0, 1800.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(move |ui, app: &mut MaterialCraftApp| super::show(app, ui, target), app);

        harness.run();
        harness.get_by_label("Presets").click();
        harness.run();
        assert!(harness.query_by_role_and_label(Role::TextInput, "Preset name").is_some());

        harness.state_mut().run("file.newPackage", json!({"name": "Canvas"})).unwrap();
        harness.state_mut().session.graph_mut().unwrap().exposed.push(parameter);
        harness.run();
        assert!(harness.query_by_role_and_label(Role::TextInput, "Preset name").is_none());
        assert!(harness.query_by_role_and_label(Role::Button, "Delete input").is_none());
        harness.get_by_role_and_label(Role::CheckBox, "Polished").click();
        harness.run();

        let session = &harness.state().session;
        assert_eq!(target.get(session).unwrap().input_value("Polished"), Some(&Value::Bool(true)));
        assert_eq!(session.graph().unwrap().input_value("Polished"), Some(&Value::Bool(false)));
        harness.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(target.get(&harness.state().session).unwrap().input_value("Polished"), Some(&Value::Bool(false)));
        harness.state_mut().run("package.activate", json!({"document": target.document})).unwrap();
        harness.run();
        assert!(harness.query_by_role_and_label(Role::TextInput, "Preset name").is_some());
    }

    #[test]
    fn a_graph_base_function_opens_the_inspected_document_and_edits_its_constant() {
        use materialcraft_engine::{
            FunctionGraphTarget, GraphTarget,
            core::{BaseParameter, Value},
        };

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let host = GraphTarget::active(&app.session);
        app.run("graph.seed", json!({"seed":37})).unwrap();
        app.inspected_graph = Some(host);
        assert!(crate::properties::toggle_pin(&mut app));
        app.run("file.newPackage", json!({"name":"Other"})).unwrap();
        let other = GraphTarget::active(&app.session);
        let mut harness = Harness::builder()
            .with_size(egui::vec2(440.0, 1000.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            })
            .build_ui_state(|ui, app| crate::properties::show(app, ui), app);
        harness.run_steps(3);
        harness.get_by_role_and_label(Role::Button, "Create random seed function").click();
        harness.run_steps(3);
        let target = FunctionGraphTarget::GraphBase { parameter: BaseParameter::RandomSeed };
        let editor = harness.state().function_editor.as_ref().unwrap();
        assert_eq!(GraphTarget::active(&harness.state().session), host);
        assert_eq!(editor.command_target(), Some(target.clone()));
        assert!(other.get(&harness.state().session).unwrap().seed_function.is_none());
        let operation = editor.current(harness.state()).unwrap().output.unwrap();
        let value = |app: &MaterialCraftApp| target.current(&app.session).unwrap().node(operation).unwrap().value.clone();
        assert_eq!(value(harness.state()), Some(Value::Int(37)));
        assert!(!crate::properties::toggle_pin(harness.state_mut()));
        harness.state_mut().function_editor.as_mut().unwrap().selection = vec![operation];
        harness.run_steps(3);
        harness.get_by_role_and_label(Role::SpinButton, "Value").click();
        harness.step();
        harness.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
        harness.step();
        harness.event(Event::Text("54".into()));
        harness.step();
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert_eq!(value(harness.state()), Some(Value::Int(54)));
        harness.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(value(harness.state()), Some(Value::Int(37)));
        harness.state_mut().run("edit.redo", json!({})).unwrap();
        assert_eq!(value(harness.state()), Some(Value::Int(54)));
        crate::graph::subgraph_navigation::parent(harness.state_mut());
        crate::properties::inspect_graph(harness.state_mut(), host);
        harness.run_steps(3);
        harness.get_by_role_and_label(Role::Button, "Remove random seed function").click();
        harness.run_steps(3);
        let graph = host.get(&harness.state().session).unwrap();
        assert!(graph.seed_function.is_none());
        assert_eq!(graph.seed, 37);
    }

    #[test]
    fn pinned_pixel_width_edits_the_graph_multiplier_and_undo_keeps_the_active_document() {
        use materialcraft_engine::{GraphTarget, core::ParameterInheritance};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let target = GraphTarget::active(&app.session);
        app.inspected_graph = Some(target);
        assert!(crate::properties::toggle_pin(&mut app));
        app.run("file.newPackage", json!({"name": "Canvas"})).unwrap();
        let canvas = GraphTarget::active(&app.session);
        let original = target.get(&app.session).unwrap().pixel_size;
        let mut harness = Harness::builder()
            .with_size(egui::vec2(420.0, 900.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(move |ui, app: &mut MaterialCraftApp| super::show(app, ui, target), app);

        harness.run();
        harness.get_by_role_and_label(Role::SpinButton, "Pixel width").click();
        harness.run();
        harness.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
        harness.event(Event::Text("2".into()));
        harness.key_press(egui::Key::Enter);
        harness.run();

        let session = &harness.state().session;
        let graph = target.get(session).unwrap();
        assert_eq!(graph.pixel_size, [2.0, original[1]]);
        assert_eq!(graph.pixel_size_mode, ParameterInheritance::RelativeToParent);
        assert_eq!(canvas.get(session).unwrap().pixel_size, original);
        harness.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(target.get(&harness.state().session).unwrap().pixel_size, original);
        assert_eq!(GraphTarget::active(&harness.state().session), canvas);
    }

    #[test]
    fn local_link_on_an_inactive_graph_couples_offsets_and_preserves_parent_dimensions() {
        use materialcraft_engine::{GraphTarget, core::GraphSizeOffset};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let target = GraphTarget::active(&app.session);
        let graph = app.session.graph_mut().unwrap();
        graph.size = [6, 5];
        graph.relative_output_size = Some(GraphSizeOffset::Parent([-1, 0]));
        app.session.reset_history();
        app.inspected_graph = Some(target);
        assert!(crate::properties::toggle_pin(&mut app));
        app.run("file.newPackage", json!({"name": "Canvas"})).unwrap();
        let active = app.session.document_id;
        let mut harness = Harness::builder()
            .with_size(egui::vec2(420.0, 900.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(move |ui, app: &mut MaterialCraftApp| super::show(app, ui, target), app);

        harness.run();
        harness.get_by_role_and_label(Role::Button, "Link width and height").click();
        harness.run();
        assert_eq!(target.get(&harness.state().session).unwrap().size_px(), [32, 16]);
        assert!(harness.get_by_role_and_label(Role::Slider, "Height").accesskit_node().is_disabled());
        harness.get_by_role_and_label(Role::SpinButton, "Width").click();
        harness.run();
        harness.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
        harness.event(Event::Text("1".into()));
        harness.key_press(egui::Key::Enter);
        harness.run();

        let graph = target.get(&harness.state().session).unwrap();
        assert_eq!(graph.parent_size_px(), [64, 32]);
        assert_eq!(graph.size_px(), [128, 64]);
        assert_eq!(harness.state().session.document_id, active);
        harness.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(target.get(&harness.state().session).unwrap().size_px(), [32, 16]);
        harness.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(target.get(&harness.state().session).unwrap().size_px(), [32, 32]);
    }

    #[test]
    fn graph_seed_accepts_typed_values_beyond_the_track_and_undo_restores_the_previous_value() {
        let app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let original = app.session.graph().unwrap().seed;
        let mut harness = Harness::builder()
            .with_size(egui::vec2(420.0, 700.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(|ui, app: &mut MaterialCraftApp| super::show(app, ui, materialcraft_engine::GraphTarget::active(&app.session)), app);

        harness.run();
        harness.get_by_role_and_label(Role::SpinButton, "Random seed").click();
        harness.run();
        harness.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
        harness.event(Event::Text("123456".into()));
        harness.key_press(egui::Key::Enter);
        harness.run();

        assert_eq!(harness.state().session.graph().unwrap().seed, 123456);
        harness.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(harness.state().session.graph().unwrap().seed, original);
    }

    #[test]
    fn one_physical_width_drag_undoes_in_one_step_without_changing_height_or_depth() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let initial = [10.0, 25.0, 50.0];
        app.session.graph_mut().unwrap().physical_size = initial;
        app.session.reset_history();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(420.0, 600.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(|ui, app: &mut MaterialCraftApp| super::physical_size(app, ui, materialcraft_engine::GraphTarget::active(&app.session)), app);

        harness.run();
        let track = harness.get(By::new().role(Role::Slider).label("X physical size")).rect();
        let at = |fraction: f32| egui::pos2(track.left() + track.width() * fraction, track.center().y);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };

        harness.event(Event::PointerMoved(at(0.1)));
        harness.step();
        harness.event(button(at(0.1), true));
        harness.step();
        harness.event(Event::PointerMoved(at(0.4)));
        harness.step();
        let during = harness.state().session.graph().unwrap().physical_size;
        harness.event(Event::PointerMoved(at(0.8)));
        harness.step();
        harness.event(button(at(0.8), false));
        harness.run();

        let after = harness.state().session.graph().unwrap().physical_size;

        assert!(initial[0] < during[0] && during[0] < after[0], "the drag sends multiple width edits");
        assert_eq!(during[1..], initial[1..]);
        assert_eq!(after[1..], initial[1..]);

        harness.state_mut().run("edit.undo", json!({})).unwrap();

        assert_eq!(harness.state().session.graph().unwrap().physical_size, initial);
        assert!(!harness.state().session.can_undo());
    }
}

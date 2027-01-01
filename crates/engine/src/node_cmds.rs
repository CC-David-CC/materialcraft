//! Node commands: add, move, rename, disable, parameters, base parameters, bindings, wires

use serde_json::{Value as J, json};

use materialcraft_core::{NodeId, OutputFormat, SizeMode, Value, ValueType};

use crate::connection_commands::connection_input;
use crate::graph_grid::snap_position;

use crate::commands::{CommandSpec, always, bad, boolp, has_graph, has_selection, i64p, ids_param, node_param, point, strp};
use crate::{Result, Session, cmd};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "graph.node.add",
            "Add node",
            [],
            None,
            "{def (see library.list), at? [x, y], snapToGrid? bool, params? {id: value}, connectFrom? {node, port?} wires that output into the new node's first input, label?}",
            has_graph,
            add
        ),
        cmd!("graph.node.move", "Move nodes", [], None, "{ids?, by? [dx, dy], to? [x, y], snapToGrid? bool}", has_graph, move_nodes),
        cmd!("graph.node.rename", "Rename node", [], None, "{id?, label, document?, graph?}", always, rename),
        cmd!("graph.node.disable", "Disable selection", [], Some("Shift+D"), "{ids?, disabled? (default: toggle)}", has_selection, disable),
        cmd!(
            "graph.node.levels.invert",
            "Invert output levels",
            [],
            None,
            "{id?} swaps a Levels node's output low and high in one step",
            has_graph,
            invert_levels
        ),
        cmd!(
            "graph.node.levels.auto",
            "Auto level",
            [],
            None,
            "{id?} sets a Levels node's input low and high to the darkest and brightest luminance of its input image",
            has_graph,
            auto_levels
        ),
        cmd!(
            "graph.node.fx_map.auto_level",
            "Auto level FX-Map",
            [],
            None,
            "{id?} fits the global opacity to the brightest cooked luminance",
            has_graph,
            auto_pattern_opacity
        ),
        cmd!(
            "graph.node.param",
            "Set parameter",
            [],
            None,
            "{id?, param, value, document?, graph?} (numbers, [x, y], \"#rrggbb\", enum index, typed {t, v})",
            always,
            set_param
        ),
        cmd!(
            "graph.node.input_setting",
            "Set value input setting",
            [],
            None,
            "{id?, setting: editor|choices|min|max|step|clamp|visibleIf, value, document?, graph?}",
            always,
            input_setting
        ),
        cmd!("graph.node.portal", "Set Dot portal", [], None, "{id?, name?, source?: node id or null, document?, graph?}", has_graph, portal),
        cmd!(
            "graph.node.port_settings",
            "Set graph port settings",
            [],
            None,
            "{id?, usages?: [{name, components?, colorSpace?}], visibleIf?, metadata?: [{type: string|url, key, value, package?}], document?, graph?}",
            always,
            port_settings
        ),
        cmd!(
            "graph.node.output_settings",
            "Set output settings",
            [],
            None,
            "{id?, usages?: [{name, components?, colorSpace?}], visibleIf?, metadata?: [{type: string|url, key, value, package?}], document?, graph?}",
            always,
            output_settings
        ),
        cmd!(
            "graph.node.base",
            "Set base parameters",
            [],
            None,
            "{id?, document?, graph?, param?: outputsize|format|pixelsize|pixelratio|tiling|randomseed, value?, inheritance?: relativeToInput|relativeToParent|absolute}; legacy fields: {sizeMode?, size?: [w, h] (log2), format?: inherit|u8|u16|f16|f32, seed?, tiling?: bool|[bool,bool], pixelRatio?: 0|1, tilingMode?, pixelRatioMode?}",
            always,
            base
        ),
    ]
}

/// Reuse free port labels across input types without changing wire or export identifiers.
pub(crate) fn default_port_label(graph: &materialcraft_core::Graph, definition: &str) -> String {
    let base = match definition {
        "input_color" | "input_grayscale" | "input_value" => "Input",
        "output" => "Output",
        _ => return String::new(),
    };
    let used = graph.nodes.iter().filter(|node| node.is_graph_port()).map(|node| node.label.as_str()).collect();
    free_port_labels(&used, base).next().unwrap_or_default()
}

/// Each candidate occurs once, so a batch can reserve labels by advancing its iterator.
pub(crate) fn free_port_labels<'a>(used: &'a std::collections::HashSet<&str>, base: &'static str) -> impl Iterator<Item = String> + 'a {
    std::iter::once(base.to_owned()).chain((1_usize..).map(move |index| format!("{base} {index}"))).filter(|label| !used.contains(label.as_str()))
}

fn add(session: &mut Session, parameters: &J) -> Result<J> {
    if session.graph()?.function.is_some() {
        return Err(bad("graph.node.add", "use function operations in a Function Graph"));
    }

    let definition = strp(parameters, "def").ok_or_else(|| bad("graph.node.add", "`def` is required (see library.list)"))?.to_string();
    let catalog = materialcraft_nodes::find(&definition).ok_or_else(|| bad("graph.node.add", format!("unknown node `{definition}`")))?;

    // Typed parameter values, checked against the catalog
    let mut parameter_values = Vec::new();
    if let Some(values) = parameters.get("params").and_then(J::as_object) {
        for (identifier, value) in values {
            let value = if definition == "graph_instance" && identifier == "graph" {
                Value::Text(value.as_str().ok_or_else(|| bad("graph.node.add", "`graph` is a graph name"))?.into())
            } else if definition == "input_value" && identifier == "default" {
                serde_json::from_value::<Value>(value.clone())
                    .ok()
                    .or_else(|| Value::Float(0.0).coerce_json(value))
                    .filter(|value| ValueType::of(value).is_some())
                    .ok_or_else(|| bad("graph.node.add", "default must be a scalar or vector value"))?
            } else {
                let parameter = catalog.param(identifier).ok_or_else(|| bad("graph.node.add", format!("`{definition}` has no parameter `{identifier}`")))?;
                catalog_value("graph.node.add", &definition, parameter, value)?
            };

            crate::graph_validation::value(&value).map_err(|error| bad("graph.node.add", error))?;
            parameter_values.push((identifier.clone(), value));
        }
    }

    let source = match parameters.get("connectFrom") {
        None | Some(J::Null) => None,
        Some(connection) => {
            let node = connection
                .get("node")
                .and_then(J::as_u64)
                .ok_or_else(|| bad("graph.node.add", "`connectFrom` needs an object with a non-negative integer `node` id"))?;
            let port = match connection.get("port") {
                None => "output",
                Some(value) => value.as_str().ok_or_else(|| bad("graph.node.add", "`connectFrom.port` must be a string"))?,
            };

            Some((NodeId(node), port))
        }
    };
    let position = point(parameters, "at").unwrap_or_else(|| {
        let graph = session.graph().ok();
        let source = source.as_ref().and_then(|(node, _)| graph.and_then(|graph| graph.node(*node).ok()));
        source.map_or([0.0, 0.0], |node| [node.pos[0] + 150.0, node.pos[1]])
    });
    let position = snap_position(position, session.snap_grid(boolp(parameters, "snapToGrid").unwrap_or(false)));
    let label = strp(parameters, "label");

    session.edit("Add node", |session| {
        let graph = session.graph_mut()?;
        let automatic_output_label = definition == "output" && label.is_none();
        let label = label.map_or_else(|| default_port_label(graph, &definition), str::to_owned);
        let id = graph.add_node(&definition, position);
        let node = graph.node_mut(id)?;
        node.label = label;
        node.automatic_output_label = automatic_output_label;
        if let Some(parameter) = catalog.param("pattern") {
            node.params.insert("pattern".into(), parameter.default.clone());
        }

        if definition == "value_processor" {
            node.input_values.insert("value1".into(), ValueType::Float);
        } else if definition == "input_value" {
            // Seed only new inputs so implicit legacy zeroes stay unchanged
            node.params.insert("default".into(), Value::Float(1.0));
        }
        for (identifier, value) in parameter_values {
            set_node_parameter(node, identifier, value);
        }

        if let Some((source, port)) = source {
            let input = connection_input(session, source, port, id)?;
            session.graph_mut()?.connect(source, port, id, &input)?;
        }
        session.selection = vec![id];
        Ok(json!({"id": id.0}))
    })
}

fn catalog_value(command: &str, definition: &str, parameter: &materialcraft_nodes::ParameterDefinition, supplied: &J) -> Result<Value> {
    let name = parameter.id;
    let value = parameter.default.coerce_json(supplied).ok_or_else(|| bad(command, format!("`{name}` takes a {}", parameter.default.type_name())))?;
    if definition == "output"
        && matches!(name, "export_format" | "mipmaps")
        && let Value::Enum(index) = &value
        && parameter.options.get(*index as usize).is_none()
    {
        let last = parameter.options.len().saturating_sub(1);
        return Err(bad(command, format!("`{name}` must be a menu index from 0 to {last}, got {index}")));
    }

    Ok(value)
}

fn set_node_parameter(node: &mut materialcraft_core::Node, key: String, value: Value) {
    if key == "resource" && matches!(node.def.as_str(), "bitmap" | "svg") {
        node.params.remove("unresolved_resource");
    }
    if key == "usage"
        && let Value::Enum(index) = &value
    {
        node.set_primary_usage(*index);
        return;
    }

    node.params.insert(key, value);
}

fn move_nodes(s: &mut Session, p: &J) -> Result<J> {
    let ids = ids_param(s, "graph.node.move", p)?;
    if ids.is_empty() {
        return Err(bad("graph.node.move", "select a node or supply its id"));
    }
    let by = point(p, "by");
    let to = point(p, "to");
    if by.is_none() && to.is_none() {
        return Err(bad("graph.node.move", "`by` or `to` is required"));
    }
    let snap = s.snap_grid(boolp(p, "snapToGrid").unwrap_or(false));

    s.edit("Move nodes", |s| {
        let g = s.graph_mut()?;
        for n in g.nodes.iter_mut().filter(|n| ids.contains(&n.id)) {
            if let Some(t) = to {
                n.pos = snap_position(t, snap);
            } else if let Some(d) = by {
                n.pos = crate::graph_grid::translate(n.pos, d, snap);
            }
        }
        Ok(J::Null)
    })
}

pub(crate) fn targeted_node(session: &Session, command: &str, parameters: &J) -> Result<(crate::GraphTarget, NodeId)> {
    let target = crate::GraphTarget::resolve(session, parameters)?;
    let id = match parameters.get("id") {
        Some(value) if !value.is_null() => NodeId(value.as_u64().ok_or_else(|| bad(command, "invalid node id"))?),
        _ if target == crate::GraphTarget::active(session) => node_param(session, command, parameters, "id")?,
        _ => return Err(bad(command, "an explicit node id is required outside the active graph")),
    };

    target.get(session)?.node(id)?;
    Ok((target, id))
}

fn rename(s: &mut Session, p: &J) -> Result<J> {
    let (target, id) = targeted_node(s, "graph.node.rename", p)?;
    let label = strp(p, "label").unwrap_or("").trim().to_string();
    target.edit_merged(s, &format!("rename:{}:{}", target.graph, id.0), "Rename node", |pkg| {
        let node = pkg.graph_mut(target.graph)?.node_mut(id)?;
        node.label = label;
        node.automatic_output_label = false;

        Ok(J::Null)
    })
}

/// The node a parameter action acts on: the given `id`, which must be a node id, or the last selected node.
fn action_node(s: &Session, command: &str, p: &J) -> Result<NodeId> {
    if p.get("id").is_some_and(|id| !id.is_null() && id.as_u64().is_none()) {
        return Err(bad(command, "`id` must be a node id"));
    }

    node_param(s, command, p, "id")
}

fn invert_levels(s: &mut Session, p: &J) -> Result<J> {
    let id = action_node(s, "graph.node.levels.invert", p)?;
    let node = s.graph()?.node(id)?;
    if node.def != "levels" {
        return Err(bad("graph.node.levels.invert", "the node is not a Levels node"));
    }

    if ["out_low", "out_high"].iter().any(|name| node.bindings.contains_key(*name) || node.functions.contains_key(*name)) {
        return Err(bad("graph.node.levels.invert", "an output level is driven by an input or a function"));
    }

    let definition = materialcraft_nodes::find("levels").ok_or_else(|| bad("graph.node.levels.invert", "no Levels definition"))?;
    let value = |name: &str| node.params.get(name).cloned().or_else(|| definition.param(name).map(|parameter| parameter.default.clone()));
    let (low, high) = (value("out_low"), value("out_high"));
    s.edit("Invert output levels", |s| {
        let node = s.graph_mut()?.node_mut(id)?;
        if let (Some(low), Some(high)) = (low, high) {
            node.params.insert("out_low".into(), high);
            node.params.insert("out_high".into(), low);
        }
        Ok(J::Null)
    })
}

/// The darkest and brightest Rec. 709 luminance in `image`, or `None` when it has no finite pixel.
fn luminance_range(image: &craft_texture::Image) -> Option<(f32, f32)> {
    use craft_texture::{StoredSamples, luminance};

    fn scan<T: Copy>(samples: &[T], gray: bool, decode: impl Fn(T) -> f32) -> Option<(f32, f32)> {
        let mut range: Option<(f32, f32)> = None;
        for pixel in samples.chunks_exact(if gray { 1 } else { 4 }) {
            let value = if gray { decode(pixel[0]) } else { luminance([decode(pixel[0]), decode(pixel[1]), decode(pixel[2]), 1.0]) };
            if value.is_finite() {
                range = Some(range.map_or((value, value), |(low, high)| (low.min(value), high.max(value))));
            }
        }
        range
    }

    let gray = image.is_gray();
    match image.stored_samples() {
        StoredSamples::Float(samples) => scan(samples, gray, |value| value),
        StoredSamples::U8(samples) => scan(samples, gray, |value| f32::from(value) / f32::from(u8::MAX)),
        StoredSamples::U16(samples) => scan(samples, gray, |value| f32::from(value) / f32::from(u16::MAX)),
        _ => scan(image.data(), gray, |value| value),
    }
}

fn auto_levels(s: &mut Session, p: &J) -> Result<J> {
    const NAME: &str = "graph.node.levels.auto";
    let id = action_node(s, NAME, p)?;
    let node = s.graph()?.node(id)?;
    if node.def != "levels" {
        return Err(bad(NAME, "the node is not a Levels node"));
    }

    if ["in_low", "in_high"].iter().any(|name| node.bindings.contains_key(*name) || node.functions.contains_key(*name)) {
        return Err(bad(NAME, "an input level is driven by an input or a function"));
    }

    let definition = materialcraft_nodes::find("levels").ok_or_else(|| bad(NAME, "no Levels definition"))?;
    let current =
        |name: &str| node.params.get(name).or_else(|| definition.param(name).map(|parameter| &parameter.default)).and_then(Value::as_vec4).unwrap_or([0.0; 4]);
    let (low, high) = (current("in_low"), current("in_high"));
    let connection = s.graph()?.input_of(id, "input").cloned().ok_or_else(|| bad(NAME, "connect an input image first"))?;
    let port =
        s.output_ports(connection.from).iter().position(|port| *port == connection.from_port).ok_or_else(|| bad(NAME, "the input port was not found"))?;

    // Cook here: a background cook may have cleared `dirty` before it published the current image
    let dependencies = materialcraft_core::GraphIndex::new(s.graph()?).required_nodes(&[connection.from]);
    let cooked = s.cook();
    if let Some(error) = dependencies.iter().find_map(|id| cooked.nodes.get(id).and_then(|result| result.error.as_deref())) {
        return Err(bad(NAME, format!("the input failed to cook: {error}")));
    }

    let image = cooked.image(connection.from, port).ok_or_else(|| bad(NAME, "the input has no cooked image"))?;
    let (darkest, brightest) = luminance_range(image).ok_or_else(|| bad(NAME, "the input image has no finite pixel"))?;

    // Red, green and blue take the luminance range while alpha keeps its own ends
    let bin = |level: f32| (level.clamp(0.0, 1.0) * 255.0).floor() / 255.0;
    let (darkest, brightest) = (bin(darkest), bin(brightest));
    let low = Value::Float4([darkest, darkest, darkest, low[3]]);
    let high = Value::Float4([brightest, brightest, brightest, high[3]]);
    s.edit("Auto level", |s| {
        let node = s.graph_mut()?.node_mut(id)?;
        node.params.insert("in_low".into(), low);
        node.params.insert("in_high".into(), high);
        Ok(json!({"low": darkest, "high": brightest}))
    })
}

fn auto_pattern_opacity(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "graph.node.fx_map.auto_level";
    let id = action_node(s, CMD, p)?;
    let node = s.graph()?.node(id)?;
    if node.def != "fx_map" || node.functions.contains_key("opacity") || node.bindings.contains_key("opacity") {
        return Err(bad(CMD, "select an FX-Map with a literal opacity"));
    }

    let opacity = node.params.get("opacity").and_then(Value::as_f32).unwrap_or(1.0);
    let required = materialcraft_core::GraphIndex::new(s.graph()?).required_nodes(&[id]);
    let cooked = s.cook();
    if let Some(error) = required.iter().find_map(|id| cooked.nodes.get(id).and_then(|n| n.error.as_ref())) {
        return Err(bad(CMD, error.clone()));
    }

    let image = cooked.image(id, 0).ok_or_else(|| bad(CMD, "the FX-Map has no cooked image"))?;
    let (_, peak) = luminance_range(image).ok_or_else(|| bad(CMD, "the FX-Map has no finite pixels"))?;
    let bin = (peak.clamp(0.0, 1.0) * 255.0).floor();
    let next = if bin == 0.0 { f32::MAX } else { (f64::from(opacity) * 256.0 / f64::from(bin)).clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32 };
    s.edit("Auto level FX-Map", |s| {
        s.graph_mut()?.node_mut(id)?.params.insert("opacity".into(), Value::Float(next));
        Ok(json!({"opacity":next}))
    })
}

fn disable(s: &mut Session, p: &J) -> Result<J> {
    let ids = ids_param(s, "graph.node.disable", p)?;
    let set = boolp(p, "disabled");
    s.edit("Disable nodes", |s| {
        let g = s.graph_mut()?;
        for n in g.nodes.iter_mut().filter(|n| ids.contains(&n.id)) {
            n.disabled = set.unwrap_or(!n.disabled);
        }
        Ok(J::Null)
    })
}

fn output_settings(session: &mut Session, parameters: &J) -> Result<J> {
    edit_port_settings(session, parameters, "graph.node.output_settings", true)
}

fn portal(session: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "graph.node.portal";
    let (target, id) = targeted_node(session, CMD, p)?;
    let graph = target.get(session)?;
    if graph.node(id)?.def != "dot" {
        return Err(bad(CMD, "select a Dot"));
    }

    let name = p.get("name").map(|v| v.as_str().ok_or_else(|| bad(CMD, "expected a portal name"))).transpose()?;
    let source = p
        .get("source")
        .map(|v| if v.is_null() { Ok(None) } else { v.as_u64().map(NodeId).map(Some).ok_or_else(|| bad(CMD, "expected a source Dot")) })
        .transpose()?;
    if name.is_none() && source.is_none() {
        return Err(bad(CMD, "supply a name or a portal source"));
    }

    if let Some(Some(from)) = source {
        let src = graph.node(from)?;
        if src.def != "dot" || !src.portal.as_deref().is_some_and(|p| !p.name.is_empty()) {
            return Err(bad(CMD, "select a named source Dot"));
        }
    }
    target.edit_merged(session, &format!("portal:{}:{}", target.graph, id.0), "Edit Dot portal", |pkg| {
        let graph = pkg.graph_mut(target.graph)?;
        if let Some(source) = source {
            if let Some(from) = source {
                graph.connect(from, "output", id, "input")?;
            } else if graph.node(id)?.portal.as_deref().is_some_and(|p| p.linked) {
                graph.disconnect(id, "input");
            }
            graph.node_mut(id)?.portal.get_or_insert_with(Default::default).linked = source.is_some();
        }
        if let Some(name) = name {
            graph.node_mut(id)?.portal.get_or_insert_with(Default::default).name = name.into();
        }
        Ok(J::Null)
    })
}

fn port_settings(session: &mut Session, parameters: &J) -> Result<J> {
    edit_port_settings(session, parameters, "graph.node.port_settings", false)
}

fn edit_port_settings(session: &mut Session, parameters: &J, command: &'static str, output_only: bool) -> Result<J> {
    let (target, id) = targeted_node(session, command, parameters)?;
    let node = target.get(session)?.node(id)?;
    if !node.is_graph_port() || (output_only && node.def != "output") {
        return Err(bad(command, "select a graph interface node"));
    }

    let usages = parameters
        .get("usages")
        .map(|rows| {
            serde_json::from_value::<Vec<materialcraft_core::UsageBinding>>(rows.clone())
                .map_err(|_| bad(command, "expected ordered usage records with a name and optional components and colorSpace"))
        })
        .transpose()?;
    let visible = parameters.get("visibleIf").map(|v| v.as_str().ok_or_else(|| bad(command, "expected a visibility expression"))).transpose()?;
    let entries = parameters
        .get("metadata")
        .map(|v| {
            serde_json::from_value::<Vec<materialcraft_core::MetadataEntry>>(v.clone())
                .map_err(|_| bad(command, "expected metadata entries with type, key and value"))
        })
        .transpose()?;
    if usages.is_none() && visible.is_none() && entries.is_none() {
        return Err(bad(command, "supply usages, metadata or visibleIf"));
    }

    target.edit_merged(session, &format!("port-settings:{}:{}", target.graph, id.0), "Set graph port settings", |pkg| {
        let node = pkg.graph_mut(target.graph)?.node_mut(id)?;
        if let Some(rows) = usages {
            node.set_usage_bindings(rows);
        }
        if visible.is_some() || entries.is_some() {
            if node.port_metadata.is_none() {
                // Materialize the legacy output default before attaching metadata
                node.set_usage_bindings(node.usage_bindings());
            }
            let metadata = std::sync::Arc::make_mut(node.port_metadata.get_or_insert_with(Default::default));
            if let Some(condition) = visible {
                metadata.visible_if = condition.into();
            }
            if let Some(entries) = entries {
                crate::linked_files::edit_metadata(&mut node.dependency_aliases, &metadata.entries, &entries);
                metadata.entries = entries;
            }
        }
        Ok(J::Null)
    })
}

/// Older packages can keep a value port's editor on the matching graph input.
fn inherited_value_input<'a>(
    graph: &'a materialcraft_core::Graph,
    node: &materialcraft_core::Node,
    value: &Value,
) -> Option<&'a materialcraft_core::ExposedParameter> {
    if node.port_metadata.as_ref().is_some_and(|data| data.widget.is_some()) {
        return None;
    }

    let identifier = materialcraft_eval::identifier(node);
    graph.exposed.iter().find(|input| input.id == identifier && ValueType::of(&input.default) == ValueType::of(value))
}

fn input_setting(session: &mut Session, parameters: &J) -> Result<J> {
    const COMMAND: &str = "graph.node.input_setting";
    let (target, id) = targeted_node(session, COMMAND, parameters)?;
    let node = target.get(session)?.node(id)?;
    if node.def != "input_value" {
        return Err(bad(COMMAND, "select a value input"));
    }

    let setting = strp(parameters, "setting").ok_or_else(|| bad(COMMAND, "missing setting"))?;
    let supplied = &parameters["value"];
    let default = node.params.get("default").cloned().unwrap_or(Value::Float(0.0));
    let inherited = inherited_value_input(target.get(session)?, node, &default);
    let inherited_widget = inherited.and_then(|input| {
        let mut widget = input.widget.as_deref().cloned().unwrap_or(materialcraft_core::GraphInputWidget::for_type(ValueType::of(&default)?));
        if matches!(setting, "min" | "max" | "clamp" | "step") {
            widget.set_option("min", input.min.to_string());
            widget.set_option("max", input.max.to_string());
            widget.set_option("clamp", u8::from(input.clamp).to_string());
            widget.set_option("step", input.step().to_string());
        }
        Some(widget)
    });
    let authored = node.port_metadata.as_ref().and_then(|m| m.widget.as_ref()).or(inherited_widget.as_ref());
    let mut new_choice = None;
    let text = match setting {
        "min" | "max" | "step" => {
            let n = supplied
                .as_f64()
                .map(|n| n as f32)
                .filter(|n| n.is_finite() && (setting != "step" || *n > 0.0))
                .ok_or_else(|| bad(COMMAND, "expected a finite number and a positive step"))?;
            let (min, max) = authored.map_or((0.0, 1.0), |w| w.range());
            if (setting == "min" && n > max) || (setting == "max" && n < min) {
                return Err(bad(COMMAND, "minimum must not exceed maximum"));
            }

            n.to_string()
        }
        "clamp" => u8::from(supplied.as_bool().ok_or_else(|| bad(COMMAND, "expected a Boolean"))?).to_string(),
        "choices" => {
            let choices = serde_json::from_value::<Vec<(i32, String)>>(supplied.clone()).map_err(|_| bad(COMMAND, "expected integer value and label pairs"))?;
            if !authored.is_some_and(|w| w.value_type == ValueType::Integer && matches!(w.name.as_str(), "enumbuttons" | "dropdownlist")) {
                return Err(bad(COMMAND, "select an integer choice editor"));
            }

            let n = node.params.get("default").and_then(Value::as_i32);
            let selected = choices.iter().position(|(number, _)| Some(*number) == n).unwrap_or(0);
            let chosen = choices.get(selected).ok_or_else(|| bad(COMMAND, "keep at least one choice"))?;
            new_choice = Some(chosen.0);
            let mut rows = selected.to_string();
            for (n, label) in choices {
                if label.contains(';') {
                    return Err(bad(COMMAND, "an option label cannot contain a semicolon"));
                }

                use std::fmt::Write as _;
                let _ = write!(rows, ";{n};{label}");
            }
            rows
        }
        "editor" => supplied.as_str().ok_or_else(|| bad(COMMAND, "expected an editor name"))?.to_owned(),
        "visibleIf" => supplied.as_str().ok_or_else(|| bad(COMMAND, "expected a visibility expression"))?.to_owned(),
        _ => return Err(bad(COMMAND, "unknown value input setting")),
    };

    target.edit_merged(session, &format!("input-setting:{}:{}:{setting}", target.graph, id.0), "Set value input setting", |pkg| {
        let node = pkg.graph_mut(target.graph)?.node_mut(id)?;
        let metadata = std::sync::Arc::make_mut(node.port_metadata.get_or_insert_with(Default::default));
        if setting == "visibleIf" {
            metadata.visible_if = text;
        } else {
            let value = node.params.entry("default".into()).or_insert(Value::Float(0.0));
            let kind = ValueType::of(value).ok_or_else(|| bad(COMMAND, "unsupported input type"))?;
            let widget = metadata.widget.get_or_insert_with(|| inherited_widget.unwrap_or_else(|| materialcraft_core::GraphInputWidget::for_type(kind)));
            if widget.value_type != kind {
                *widget = materialcraft_core::GraphInputWidget::for_type(kind);
            }
            if setting == "editor" {
                if !materialcraft_core::GraphInputWidget::editors(kind).iter().any(|(name, _)| *name == text) {
                    return Err(bad(COMMAND, "editor is unavailable for this input type"));
                }

                if widget.name != text {
                    *value = widget.select(text);
                }
            } else {
                widget.set_option(if setting == "choices" { "parameters" } else { setting }, text);
            }
            if let Some(chosen) = new_choice {
                *value = Value::Int(chosen);
            } else {
                widget.clamp_default(value);
            }
        }
        Ok(J::Null)
    })
}

fn instance_input(source: &materialcraft_core::Graph, name: &str, supplied: &J) -> Result<Value> {
    const COMMAND: &str = "graph.node.param";
    let bridge_input;
    let input = if let Some(input) = source.exposed.iter().find(|input| input.id == name) {
        input
    } else {
        let bridge = source
            .nodes
            .iter()
            .find(|node| node.def == "input_value" && materialcraft_eval::identifier(node) == name)
            .ok_or_else(|| bad(COMMAND, format!("the graph has no value input `{name}`")))?;
        let default = bridge.params.get("default").unwrap_or(&Value::Float(0.0));
        bridge_input = bridge
            .port_metadata
            .as_ref()
            .and_then(|metadata| metadata.widget.as_ref())
            .and_then(|widget| widget.parameter(name, default))
            .unwrap_or_else(|| materialcraft_core::ExposedParameter::new(name, default.clone()));
        &bridge_input
    };

    let mut value = input.default.coerce_json(supplied).ok_or_else(|| bad(COMMAND, format!("`{name}` takes a {}", input.default.type_name())))?;
    if input.has_integer_list() && !value.as_i32().is_some_and(|number| input.option_values.contains(&number)) {
        return Err(bad(COMMAND, "select a stored value from the choice list"));
    }

    input.clamp_value(&mut value);
    Ok(value)
}

fn set_param(session: &mut Session, parameters: &J) -> Result<J> {
    let (target, id) = targeted_node(session, "graph.node.param", parameters)?;
    let parameter = strp(parameters, "param").ok_or_else(|| bad("graph.node.param", "`param` is required"))?.to_string();
    let supplied = parameters.get("value").ok_or_else(|| bad("graph.node.param", "`value` is required"))?;
    let node = target.get(session)?.node(id)?;
    let mut value = if node.def == "input_value" && parameter == "default" {
        let current = node.params.get("default").cloned().unwrap_or(Value::Float(0.0));
        serde_json::from_value::<Value>(supplied.clone())
            .ok()
            .or_else(|| current.coerce_json(supplied))
            .filter(|value| materialcraft_core::ValueType::of(value).is_some())
            .ok_or_else(|| bad("graph.node.param", "default must be a scalar or vector value"))?
    } else if node.def == "graph_instance" {
        if parameter == "graph" {
            Value::Text(supplied.as_str().ok_or_else(|| bad("graph.node.param", "`graph` is a graph name"))?.into())
        } else {
            let source = materialcraft_eval::instance_graph(target.package(session)?, node)
                .map(|(_, g)| g)
                .ok_or_else(|| bad("graph.node.param", "the instanced graph is missing"))?;
            instance_input(source, &parameter, supplied)?
        }
    } else {
        let definition = materialcraft_nodes::find(&node.def).ok_or_else(|| bad("graph.node.param", format!("unknown node `{}`", node.def)))?;
        let descriptor = definition.param(&parameter).ok_or_else(|| bad("graph.node.param", format!("`{}` has no parameter `{parameter}`", node.def)))?;
        let mut value = catalog_value("graph.node.param", &node.def, descriptor, supplied)?;
        if let Value::Enum(i) = &mut value
            && !descriptor.options.is_empty()
        {
            *i = (*i).min(descriptor.options.len() as u32 - 1);
        }

        value
    };

    if node.def == "input_value"
        && parameter == "default"
        && let Some(widget) = node.port_metadata.as_ref().and_then(|m| m.widget.as_ref())
    {
        if matches!(widget.name.as_str(), "dropdownlist" | "enumbuttons")
            && widget.value_type == ValueType::Integer
            && let Some(input) = widget.parameter("", &value)
            && !input.option_values.is_empty()
            && !value.as_i32().is_some_and(|n| input.option_values.contains(&n))
            && node.params.get("default") != Some(&value)
        {
            return Err(bad("graph.node.param", "select a stored value from the choice list"));
        }

        widget.clamp_default(&mut value);
    } else if node.def == "input_value"
        && parameter == "default"
        && let Some(input) = inherited_value_input(target.get(session)?, node, &value)
    {
        input.clamp_value(&mut value);
    }
    if node.def == "curve" && parameter == "expose" && value == Value::Bool(true) && target.get(session)?.input_of(id, "input").is_some() {
        return Err(bad("graph.node.param", "disconnect the input to expose a curve"));
    }

    crate::graph_validation::value(&value).map_err(|error| bad("graph.node.param", error))?;
    if node.def == "input_value"
        && parameter == "default"
        && let Some(kind) = ValueType::of(&value)
    {
        crate::graph_property_commands::check_value_type(session, target, node, kind, "graph.node.param")?;
    }
    if parameter == "identifier"
        && node.is_graph_port()
        && let Value::Text(name) = &value
    {
        return crate::graph_property_commands::rename_port(session, target, id, name);
    }

    target.edit_merged(session, &format!("param:{}:{}:{parameter}", target.graph, id.0), "Set parameter", |pkg| {
        let node = pkg.graph_mut(target.graph)?.node_mut(id)?;
        node.functions.remove(&parameter);
        node.bindings.remove(&parameter);
        if node.def == "input_value"
            && parameter == "default"
            && let Some(metadata) = &mut node.port_metadata
            && metadata.widget.as_ref().is_some_and(|w| Some(w.value_type) != ValueType::of(&value))
        {
            std::sync::Arc::make_mut(metadata).widget = None;
        }
        set_node_parameter(node, parameter.clone(), value);
        Ok(J::Null)
    })
}

fn base(session: &mut Session, parameters: &J) -> Result<J> {
    let (target, id) = targeted_node(session, "graph.node.base", parameters)?;
    if let Some(identifier) = strp(parameters, "param") {
        let parameter = materialcraft_core::BaseParameter::named(identifier).ok_or_else(|| bad("graph.node.base", "unknown base parameter"))?;
        let mut base = target.get(session)?.node(id)?.base.clone();
        let inheritance = parameter.inheritance(&base);
        if let Some(value) = parameters.get("value") {
            let value = parameter.value(&base).coerce_json(value).ok_or_else(|| bad("graph.node.base", "incorrect base parameter type"))?;
            parameter.set_value(&mut base, &value).map_err(|error| bad("graph.node.base", error))?;
            parameter.set_inheritance(&mut base, inheritance);
            base.functions.remove(&parameter);
        }
        if let Some(inheritance) = parameters.get("inheritance") {
            let inheritance = serde_json::from_value(inheritance.clone()).map_err(|error| bad("graph.node.base", format!("invalid inheritance: {error}")))?;
            parameter.set_inheritance(&mut base, inheritance);
        }

        return target.edit_merged(session, &format!("base:{}:{}:{identifier}", target.graph, id.0), "Set base parameter", |package| {
            package.graph_mut(target.graph)?.node_mut(id)?.base = base;
            Ok(J::Null)
        });
    }

    let mode = match strp(parameters, "sizeMode") {
        None => None,
        Some("relativeToInput") => Some(SizeMode::RelativeToInput),
        Some("relativeToParent") => Some(SizeMode::RelativeToParent),
        Some("absolute") => Some(SizeMode::Absolute),
        Some(unknown) => return Err(bad("graph.node.base", format!("unknown sizeMode `{unknown}`"))),
    };

    let format = match strp(parameters, "format") {
        None => None,
        Some("inherit") => Some(OutputFormat::Inherit),
        Some("u8") => Some(OutputFormat::U8),
        Some("u16") => Some(OutputFormat::U16),
        Some("f16") => Some(OutputFormat::F16),
        Some("f32") => Some(OutputFormat::F32),
        Some(unknown) => return Err(bad("graph.node.base", format!("unknown format `{unknown}`"))),
    };

    let size = parameters.get("size").and_then(J::as_array).map(|components| {
        [components.first().and_then(J::as_i64).unwrap_or(0).clamp(-12, 13) as i32, components.get(1).and_then(J::as_i64).unwrap_or(0).clamp(-12, 13) as i32]
    });
    let seed = i64p(parameters, "seed").map(|value| value.clamp(0, i32::MAX as i64) as i32);
    let tiling = parameters
        .get("tiling")
        .map(|value| match value.as_bool() {
            Some(value) => Ok([value, value]),
            None => serde_json::from_value::<[bool; 2]>(value.clone()).map_err(|error| bad("graph.node.base", error.to_string())),
        })
        .transpose()?;
    let tiling_mode = parameters
        .get("tilingMode")
        .map(|value| serde_json::from_value(value.clone()).map_err(|error| bad("graph.node.base", error.to_string())))
        .transpose()?;
    let pixel_ratio_mode = parameters
        .get("pixelRatioMode")
        .map(|value| serde_json::from_value(value.clone()).map_err(|error| bad("graph.node.base", error.to_string())))
        .transpose()?;
    let pixel_ratio = parameters
        .get("pixelRatio")
        .map(|value| serde_json::from_value::<i32>(value.clone()).map_err(|error| bad("graph.node.base", error.to_string())))
        .transpose()?;
    if pixel_ratio.is_some_and(|value| !(0..=1).contains(&value)) {
        return Err(bad("graph.node.base", "pixelRatio must be 0 or 1"));
    }

    target.edit_merged(session, &format!("base:{}:{}", target.graph, id.0), "Set base parameters", |package| {
        let base = &mut package.graph_mut(target.graph)?.node_mut(id)?.base;
        if let Some(size_mode) = mode {
            base.size_mode = size_mode;
        }
        if let Some(size) = size {
            base.size = size;
            base.functions.remove(&materialcraft_core::BaseParameter::OutputSize);
        }
        if let Some(format) = format {
            base.format = format;
            base.format_mode = materialcraft_core::ParameterInheritance::Absolute;
            base.functions.remove(&materialcraft_core::BaseParameter::Format);
        }
        if let Some(seed) = seed {
            base.seed = seed;
            base.functions.remove(&materialcraft_core::BaseParameter::RandomSeed);
        }
        if let Some(tiling) = tiling {
            base.tiling = tiling;
            base.functions.remove(&materialcraft_core::BaseParameter::Tiling);
            base.tiling_mode = materialcraft_core::ParameterInheritance::Absolute;
        }
        if let Some(mode) = tiling_mode {
            base.tiling_mode = mode;
        }
        if let Some(value) = pixel_ratio {
            base.pixel_ratio = value;
            base.functions.remove(&materialcraft_core::BaseParameter::PixelRatio);
            base.pixel_ratio_mode = materialcraft_core::ParameterInheritance::Absolute;
        }
        if let Some(mode) = pixel_ratio_mode {
            base.pixel_ratio_mode = mode;
        }

        Ok(J::Null)
    })
}

#[cfg(test)]
mod levels_invert_tests {
    use serde_json::json;

    #[test]
    fn inverting_swaps_the_output_ends_in_one_undo_step() {
        let mut session = crate::new_session();
        let id = crate::commands::execute(&mut session, "graph.node.add", &json!({"def": "levels"})).unwrap()["id"].as_u64().unwrap();
        let out = |session: &crate::Session, name: &str| session.graph().unwrap().node(materialcraft_core::NodeId(id)).unwrap().params.get(name).cloned();

        // The Properties panel keeps a node after it is deselected; its id alone is enough
        crate::commands::execute(&mut session, "edit.selectNone", &json!({})).unwrap();
        crate::commands::execute(&mut session, "graph.node.levels.invert", &json!({"id": id})).unwrap();
        let (low, high) = (out(&session, "out_low"), out(&session, "out_high"));

        assert!(low.is_some() && high.is_some() && low != high, "both ends are set and differ");
        assert_eq!(low.and_then(|value| value.as_vec4()).map(|v| v[0]), Some(1.0), "the low end takes the old high");

        crate::commands::execute(&mut session, "graph.select", &json!({"ids": [id]})).unwrap();

        assert!(crate::commands::execute(&mut session, "graph.node.levels.invert", &json!({"id": "invalid"})).is_err(), "a bad id is refused");
        crate::commands::execute(&mut session, "edit.undo", &json!({})).unwrap();

        assert_eq!(out(&session, "out_low"), None, "one undo restores the untouched node");
    }

    #[test]
    fn auto_level_narrows_the_input_range_to_the_image() {
        let mut session = crate::new_session();
        let run = |session: &mut crate::Session, name: &str, parameters: serde_json::Value| crate::commands::execute(session, name, &parameters).unwrap();
        let source = run(&mut session, "graph.node.add", json!({"def": "uniform"}));
        let colour = json!({"t": "float4", "v": [0.8, 0.4, 0.2, 1.0]});
        run(&mut session, "graph.node.param", json!({"id": source["id"], "param": "color", "value": colour}));
        let levels = run(&mut session, "graph.node.add", json!({"def": "levels"}))["id"].as_u64().unwrap();
        run(&mut session, "graph.connect", json!({"from": source["id"], "to": levels, "toPort": "input"}));

        run(&mut session, "edit.selectNone", json!({}));
        run(&mut session, "graph.node.levels.auto", json!({"id": levels}));
        let get = |session: &crate::Session, name: &str| {
            session.graph().unwrap().node(materialcraft_core::NodeId(levels)).unwrap().params.get(name).and_then(|value| value.as_vec4())
        };
        let (low, high) = (get(&session, "in_low").unwrap(), get(&session, "in_high").unwrap());

        // A flat colour has one luminance, strictly inside the default 0..1 range
        assert!(low[0] > 0.0 && high[0] < 1.0, "both ends move onto the image");
        assert!(low[0] <= high[0], "the low end stays below the high end");
        assert!(low[0] == low[1] && low[1] == low[2], "red, green and blue share the luminance range");
        assert!(low[3] == 0.0 && high[3] == 1.0, "alpha keeps its range");
    }

    #[test]
    fn auto_level_rejects_a_failed_input_without_editing_levels() {
        let mut session = crate::new_session();
        let source = crate::commands::execute(&mut session, "graph.node.add", &json!({"def": "bitmap"})).unwrap()["id"].clone();
        crate::commands::execute(&mut session, "graph.node.param", &json!({"id": source, "param": "resource", "value": {"t": "text", "v": "missing-bitmap"}}))
            .unwrap();
        let levels = crate::commands::execute(&mut session, "graph.node.add", &json!({"def": "levels"})).unwrap()["id"].as_u64().unwrap();
        crate::commands::execute(&mut session, "graph.connect", &json!({"from": source, "to": levels, "toPort": "input"})).unwrap();
        let id = materialcraft_core::NodeId(levels);
        let previous = session.graph().unwrap().node(id).unwrap().params.clone();
        session.reset_history();

        let result = crate::commands::execute(&mut session, "graph.node.levels.auto", &json!({"id": levels}));

        assert!(session.cooked.nodes[&materialcraft_core::NodeId(source.as_u64().unwrap())].error.is_some());
        assert!(result.is_err(), "a diagnostic image is not a valid input for auto level");
        assert_eq!(session.graph().unwrap().node(id).unwrap().params, previous);
        assert!(!session.can_undo());
    }

    #[test]
    fn auto_level_rejects_a_failed_dependency_but_not_an_unrelated_branch() {
        let mut session = crate::new_session();
        let run = |session: &mut crate::Session, name: &str, parameters: serde_json::Value| crate::commands::execute(session, name, &parameters).unwrap();
        let bitmap = run(&mut session, "graph.node.add", json!({"def": "bitmap", "params": {"resource": "missing-bitmap"}}))["id"].clone();
        let dot = run(&mut session, "graph.node.add", json!({"def": "dot"}))["id"].clone();
        let levels = run(&mut session, "graph.node.add", json!({"def": "levels"}))["id"].as_u64().unwrap();
        let uniform = run(&mut session, "graph.node.add", json!({"def": "uniform"}))["id"].clone();
        run(&mut session, "graph.connect", json!({"from": bitmap, "to": dot, "toPort": "input"}));
        run(&mut session, "graph.connect", json!({"from": dot, "to": levels, "toPort": "input"}));
        let id = materialcraft_core::NodeId(levels);
        let previous = session.graph().unwrap().node(id).unwrap().params.clone();
        session.reset_history();

        let result = crate::commands::execute(&mut session, "graph.node.levels.auto", &json!({"id": levels}));

        assert!(session.cooked.nodes[&materialcraft_core::NodeId(bitmap.as_u64().unwrap())].error.is_some());
        assert!(session.cooked.nodes[&materialcraft_core::NodeId(dot.as_u64().unwrap())].error.is_none());
        assert!(result.is_err());
        assert_eq!(session.graph().unwrap().node(id).unwrap().params, previous);
        assert!(!session.can_undo());

        run(&mut session, "graph.connect", json!({"from": uniform, "to": levels, "toPort": "input"}));
        run(&mut session, "graph.node.levels.auto", json!({"id": levels}));
    }

    #[test]
    fn luminance_range_reads_packed_samples_without_expanding_them() {
        use craft_texture::{Image, Kind, Limits};

        let image = Image::from_unorm8(2, 1, Kind::Color, vec![255, 0, 0, 255, 0, 255, 0, 0], &Limits::default()).unwrap();
        let size = image.storage_bytes();

        let (low, high) = super::luminance_range(&image).unwrap();

        assert!(low > 0.0 && high > low && high < 1.0);
        assert_eq!(image.storage_bytes(), size);
    }
}

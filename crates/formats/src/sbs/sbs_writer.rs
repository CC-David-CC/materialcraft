use super::base_parameters::base_params_xml;
use super::canvas::write_canvas_items;
use super::constant::NODE_HALF_SIZE;
use super::filter_map::{BASE_PARAMS, filter_by_def};
use super::function_graph;
use super::node_identifiers::NodeIdentifiers;
use super::node_parameter::{dynamic_parameter_xml, param_xml, resource_parameter_xml, special_filter_params_xml, text_param};
use super::output::output_type;
use super::port_metadata;
use super::sbs_value::{constant_xml, exposed_type_code, input_default_xml};
use super::type_code;
use super::xml::{format_float, is_parameters_element, xml_escape};
use crate::{FormatError, Result};
use materialcraft_core::{BaseParameter, Connection, Graph, MAX_SIZE_LOG2, MIN_SIZE_LOG2, MISSING_NODE, Node, NodeId, Package, Value, missing_ports};
use materialcraft_nodes::find;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

pub(super) struct SbsWriter {
    pub(super) last_uid: u64,
    pub(super) external_packages: BTreeMap<String, u64>,
}

impl SbsWriter {
    pub(super) fn next_uid(&mut self) -> u64 {
        self.last_uid = self.last_uid.saturating_add(1);
        self.last_uid
    }

    pub(super) fn external_package_uid(&mut self, file: &str) -> u64 {
        if let Some(uid) = self.external_packages.get(file) {
            return *uid;
        }

        let uid = self.next_uid();
        self.external_packages.insert(file.to_string(), uid);
        uid
    }

    pub(super) fn output_ports(pkg: &Package, graph: &Graph, node: &Node) -> Vec<(String, u32)> {
        match node.def.as_str() {
            "output" => Vec::new(),
            "graph_instance" => {
                if let Some(instance) = &node.instance {
                    return instance.outputs.iter().map(|port| (port.identifier.clone(), port.type_code)).collect();
                }

                let sub_graph = match node.params.get("graph") {
                    Some(Value::Text(name)) => pkg.graph_by_name(name).map(|(_, g)| g),
                    _ => None,
                };

                let outputs = sub_graph.into_iter().flat_map(|g| g.nodes.iter().filter(|o| o.def == "output"));
                outputs.map(|o| (text_param(o, "identifier", "output"), 1)).collect()
            }
            def if def == MISSING_NODE => missing_ports(node).1.into_iter().map(|(id, gray)| (id, if gray { 2 } else { 1 })).collect(),
            "value_processor" | "input_value" | "dot" => {
                let code = output_type(graph, node.id, "output");
                vec![("output".into(), code)]
            }
            def => match find(def) {
                Some(def) => def.outputs.iter().map(|o| (o.id.to_string(), output_type(graph, node.id, o.id))).collect(),
                None => vec![("output".into(), 1)],
            },
        }
    }

    pub(super) fn write_graph(&mut self, out: &mut String, pkg: &Package, graph: &Graph, self_uid: u64) -> Result<()> {
        let _ = write!(out, "<graph><identifier v=\"{}\"/><uid v=\"{}\"/>", xml_escape(&graph.name), self.next_uid());

        // A graph without a declared type writes no type line
        if !graph.attributes.graph_type.is_empty() {
            let _ = write!(out, "<graphtype v=\"{}\"/>", xml_escape(&graph.attributes.graph_type));
        }
        super::graph_attributes::write(out, graph);
        super::port_metadata::write_entries(out, &graph.metadata, self);

        let mut node_uids: HashMap<NodeId, u64> = HashMap::new();
        let mut node_outputs: HashMap<NodeId, WrittenOutputs> = HashMap::new();
        for node in &graph.nodes {
            node_uids.insert(node.id, self.next_uid());
            let outputs = Self::output_ports(pkg, graph, node).into_iter().map(|(port, kind)| (port, kind, self.next_uid())).collect();
            node_outputs.insert(node.id, outputs);
        }

        let input_entries = self.write_graph_inputs(out, graph);
        if let Some(uid) = graph.primary_input.and_then(|id| input_entries.get(&id)) {
            let _ = write!(out, "<primaryInput v=\"{uid}\"/>");
        }
        let output_uids = self.write_graph_outputs(out, graph);

        let mut wires_into: HashMap<NodeId, Vec<&Connection>> = HashMap::new();
        for wire in &graph.connections {
            wires_into.entry(wire.to).or_default().push(wire);
        }

        out.push_str("<compNodes>");
        for node in &graph.nodes {
            let uid = node_uids.get(&node.id).copied().unwrap_or(0);
            let (x, y) = (node.pos[0] + NODE_HALF_SIZE[0], node.pos[1] + NODE_HALF_SIZE[1]);
            let _ = write!(out, "<compNode><uid v=\"{uid}\"/><GUILayout><gpos v=\"{} {} 0\"/></GUILayout>", format_float(x), format_float(y));

            if let Some(portal) = node.portal.as_deref().filter(|p| !p.name.is_empty()) {
                let _ = write!(out, "<userId v=\"{}\"/>", xml_escape(&portal.name));
            }
            if node.disabled {
                out.push_str("<materialcraftDisabled v=\"1\"/>");
            }
            if !node.is_graph_port() && !node.label.is_empty() {
                let _ = write!(out, "<materialcraftLabel v=\"{}\"/>", xml_escape(&node.label));
            }
            if node.automatic_output_label {
                let _ = write!(out, "<materialcraftAutomaticOutputLabel v=\"{}\"/>", xml_escape(&node.label));
            }

            self.write_extra_drivers(out, node)?;
            if !node.image_inputs.is_empty() {
                out.push_str("<materialcraftImageInputs>");
                for (index, visible) in &node.image_inputs {
                    let _ = write!(out, "<slot><index v=\"{index}\"/><visible v=\"{}\"/></slot>", u8::from(*visible));
                }
                out.push_str("</materialcraftImageInputs>");
            }

            if !node.input_values.is_empty() {
                out.push_str("<inputValues>");
                for (identifier, value) in &node.input_values {
                    let code = *value as u32;
                    let _ = write!(out, "<compInputValue><identifier v=\"{}\"/><type v=\"{code}\"/></compInputValue>", xml_escape(identifier));
                }
                out.push_str("</inputValues>");
            }

            let outputs = node_outputs.get(&node.id).map_or(&[][..], Vec::as_slice);
            if !outputs.is_empty() {
                out.push_str("<compOutputs>");
                for (_, kind, output_uid) in outputs {
                    let _ = write!(out, "<compOutput><uid v=\"{output_uid}\"/><comptype v=\"{kind}\"/></compOutput>");
                }
                out.push_str("</compOutputs>");
            }

            let filter = filter_by_def(&node.def);
            let wires = wires_into.get(&node.id).map_or(&[][..], Vec::as_slice);
            if !wires.is_empty() {
                out.push_str("<connections>");
                for wire in wires {
                    let Some(from_uid) = node_uids.get(&wire.from) else { continue };

                    let Some((_, _, output_uid)) = node_outputs.get(&wire.from).and_then(|o| o.iter().find(|(port, _, _)| *port == wire.from_port)) else {
                        continue;
                    };

                    let identifier = if node.input_values.contains_key(&wire.to_port) {
                        wire.to_port.clone()
                    } else if node.def == "output" {
                        "inputNodeOutput".to_string()
                    } else {
                        let mapped = filter.and_then(|f| f.inputs.iter().find(|(_, port)| *port == wire.to_port));
                        mapped
                            .map(|(sbs, _)| sbs.to_string())
                            .or_else(|| super::image_input::write(&node.def, &wire.to_port))
                            .unwrap_or_else(|| wire.to_port.clone())
                    };

                    // A named value socket can match the native spelling of a different image socket
                    let native =
                        if identifier != wire.to_port && node.input_values.contains_key(&identifier) { "<materialcraftNativeInput v=\"1\"/>" } else { "" };
                    let _ = write!(
                        out,
                        "<connection><identifier v=\"{}\"/><connRef v=\"{from_uid}\"/><connRefOutput v=\"{output_uid}\"/>{native}{}</connection>",
                        xml_escape(&identifier),
                        if node.portal.as_deref().is_some_and(|p| p.linked) && wire.to_port == "input" { "<displayType v=\"1\"/>" } else { "" }
                    );
                }
                out.push_str("</connections>");
            }

            out.push_str("<compImplementation>");
            let ids = NodeIdentifiers { input_entry: input_entries.get(&node.id).copied(), graph_output: output_uids.get(&node.id).copied(), self_uid };
            self.write_implementation(out, node, outputs, ids, graph, pkg)?;
            out.push_str("</compImplementation></compNode>");
        }

        out.push_str("</compNodes><baseParameters>");
        let (size_mode, size) = graph.output_size_setting();
        let base = materialcraft_core::BaseParameters {
            size_mode,
            size,
            seed: graph.seed,
            seed_mode: graph.seed_mode,
            functions: [(BaseParameter::OutputSize, &graph.output_size_function), (BaseParameter::RandomSeed, &graph.seed_function)]
                .into_iter()
                .filter_map(|(parameter, function)| function.clone().map(|function| (parameter, function)))
                .collect(),
            format: graph.format,
            format_mode: materialcraft_core::ParameterInheritance::Absolute,
            pixel_size: graph.pixel_size,
            pixel_size_mode: graph.pixel_size_mode,
            pixel_ratio: graph.pixel_ratio,
            pixel_ratio_mode: graph.pixel_ratio_mode,
            tiling: graph.tiling,
            tiling_mode: graph.tiling_mode,
        };
        out.push_str(&super::base_parameters::base_params_xml(&base, self, false).map_err(FormatError::Io)?);
        out.push_str("</baseParameters>");

        write_canvas_items(out, graph, self);
        let [width, height] = graph.size.map(|s| s.clamp(MIN_SIZE_LOG2, MAX_SIZE_LOG2));
        let _ = write!(out, "<options><option><name v=\"defaultParentSize\"/><value v=\"{width}x{height}\"/></option>");
        super::preview_binding::write(out, graph);
        out.push_str("</options><root><rootOutputs>");
        for (node, uid) in graph.nodes.iter().filter_map(|n| Some((n, output_uids.get(&n.id)?))) {
            let tag = xml_escape(&text_param(node, "user_data", ""));
            let position = |name| node.params.get(name).and_then(Value::as_i32).and_then(|value| usize::try_from(value).ok()).unwrap_or(0);
            let format = materialcraft_nodes::atomic::EXPORT_FORMAT_CODES.get(position("export_format")).copied().unwrap_or(0);

            // The full mip chain is the default and writes no element
            let mipmaps = match position("mipmaps") {
                0 => String::new(),
                levels => format!("<mipmaps v=\"{}\"/>", levels.min(15)),
            };
            let _ = write!(out, "<rootOutput><output v=\"{uid}\"/><format v=\"{format}\"/>{mipmaps}<usertag v=\"{tag}\"/></rootOutput>");
        }
        out.push_str("</rootOutputs></root></graph>");

        Ok(())
    }

    pub(super) fn write_graph_inputs(&mut self, out: &mut String, graph: &Graph) -> HashMap<NodeId, u64> {
        let mut entries = HashMap::new();
        out.push_str("<paraminputs>");

        for node in graph.nodes.iter().filter(|n| matches!(n.def.as_str(), "input_color" | "input_grayscale" | "input_value")) {
            let uid = self.next_uid();
            entries.insert(node.id, uid);
            let fallback = if node.def == "input_value" { Value::Float(0.0) } else { Value::Color([0.0; 4]) };

            let value = node.params.get("default").unwrap_or(&fallback);

            // A color constant on a grayscale image input is rejected by native readers
            // Retain legacy color authoring values by writing their first channel as a scalar
            let gray_default;
            let value = if node.def == "input_grayscale" {
                gray_default = Value::Float(value.as_vec4().map_or(0.0, |color| color[0]));
                &gray_default
            } else {
                value
            };
            let default = input_default_xml(value).unwrap_or_default();
            let code = match node.def.as_str() {
                "input_value" => exposed_type_code(value),
                "input_grayscale" => type_code::GRAY_IMAGE,
                _ => type_code::COLOR_IMAGE,
            };

            let mut attributes = String::new();
            for (tag, value) in
                [("label", node.label.clone()), ("description", text_param(node, "description", "")), ("usertags", text_param(node, "user_data", ""))]
            {
                if !value.is_empty() {
                    let _ = write!(attributes, "<{tag} v=\"{}\"/>", xml_escape(&value));
                }
            }
            let attributes = if attributes.is_empty() { attributes } else { format!("<attributes>{attributes}</attributes>") };
            let _ = write!(
                out,
                "<paraminput><identifier v=\"{}\"/><uid v=\"{uid}\"/>{attributes}<isConnectable v=\"1\"/><type v=\"{code}\"/><defaultValue>{default}</defaultValue>",
                xml_escape(&text_param(node, "identifier", "input"))
            );
            super::parameter_widget::write_connectable(
                out,
                node.port_metadata.as_ref().and_then(|data| data.widget.as_ref()),
                value,
                node.def == "input_value",
            );
            port_metadata::write(out, node, self);
            let group = text_param(node, "group", "");
            if !group.is_empty() {
                let _ = write!(out, "<group v=\"{}\"/>", xml_escape(&group));
            }
            out.push_str("</paraminput>");
        }

        let mut exposed_uids = HashMap::new();
        for exposed in &graph.exposed {
            let uid = self.next_uid();
            exposed_uids.insert(exposed.id.clone(), uid);
            let default =
                input_default_xml(graph.inputs.get(&exposed.id).unwrap_or(&exposed.default)).unwrap_or_else(|| "<constantValueFloat1 v=\"0\"/>".into());
            let group = if exposed.group.is_empty() { String::new() } else { format!("<group v=\"{}\"/>", xml_escape(&exposed.group)) };
            let user_data = if exposed.user_data.is_empty() { String::new() } else { format!("<usertags v=\"{}\"/>", xml_escape(&exposed.user_data)) };
            let connection = if graph.function.is_some() && exposed.connectable { "<isConnectable v=\"1\"/>" } else { "" };

            let _ = write!(
                out,
                "<paraminput><identifier v=\"{}\"/><uid v=\"{}\"/>{connection}<attributes><label v=\"{}\"/><description v=\"{}\"/>{user_data}</attributes><type v=\"{}\"/><defaultValue>{default}</defaultValue>",
                xml_escape(&exposed.id),
                uid,
                xml_escape(&exposed.label),
                xml_escape(&exposed.description),
                exposed_type_code(&exposed.default)
            );
            if let Some(current) = graph.inputs.get(&exposed.id).and_then(constant_xml) {
                let _ = write!(out, "<materialcraftValue>{current}</materialcraftValue>");

                // SBS exposes the current value as its default
                // Keep the authored reset value for project and portable material round trips
                if let Some(authored) = input_default_xml(&exposed.default) {
                    let _ = write!(out, "<materialcraftDefault>{authored}</materialcraftDefault>");
                }
            }
            super::parameter_widget::write(out, exposed, graph.inputs.get(&exposed.id).unwrap_or(&exposed.default));
            if !exposed.visible_if.is_empty() {
                let _ = write!(out, "<visibleIf v=\"{}\"/>", xml_escape(&exposed.visible_if));
            }
            let _ = write!(out, "{group}</paraminput>");
        }

        out.push_str("</paraminputs>");
        super::presets::write(out, graph, &exposed_uids);
        entries
    }

    pub(super) fn write_graph_outputs(&mut self, out: &mut String, graph: &Graph) -> HashMap<NodeId, u64> {
        let mut output_uids = HashMap::new();
        out.push_str("<graphOutputs>");

        for node in graph.nodes.iter().filter(|n| n.def == "output") {
            let uid = self.next_uid();
            output_uids.insert(node.id, uid);
            let code = output_type(graph, node.id, "output");
            let channels = format!("<channels v=\"{code}\"/>");
            let identifier = text_param(node, "identifier", "output");

            let description = text_param(node, "description", "");
            let description = if description.is_empty() { String::new() } else { format!("<description v=\"{}\"/>", xml_escape(&description)) };
            let _ = write!(
                out,
                "<graphoutput><identifier v=\"{}\"/><uid v=\"{uid}\"/><attributes><label v=\"{}\"/>{description}</attributes>",
                xml_escape(&identifier),
                xml_escape(&node.label)
            );
            port_metadata::write(out, node, self);
            let group = text_param(node, "group", "");
            let group = if group.is_empty() { String::new() } else { format!("<group v=\"{}\"/>", xml_escape(&group)) };
            let _ = write!(out, "{group}{channels}</graphoutput>");
        }

        out.push_str("</graphOutputs>");
        output_uids
    }

    // Bridge declarations are static and native grayscale weights share one vector
    fn write_extra_drivers(&mut self, out: &mut String, node: &Node) -> Result<()> {
        let port = node.is_graph_port();
        let instance = node.def == "graph_instance";
        if !port && !instance && node.def != "grayscale_conversion" {
            return Ok(());
        }

        let extra = |name: &str| port || matches!(name, "red" | "green" | "blue" | "alpha");
        let mut drivers = String::new();
        if !instance {
            for (name, function) in node.functions.iter().filter(|(name, _)| extra(name)) {
                drivers.push_str(&dynamic_parameter_xml(name, 0, function, None, self).map_err(FormatError::Io)?);
            }
        }
        for (name, input) in node.bindings.iter().filter(|(name, _)| instance || extra(name)) {
            let _ = write!(drivers, "<binding><name v=\"{}\"/><input v=\"{}\"/></binding>", xml_escape(name), xml_escape(input));
        }
        if !drivers.is_empty() {
            let _ = write!(out, "<materialcraftDrivers>{drivers}</materialcraftDrivers>");
        }

        Ok(())
    }

    pub(super) fn write_implementation(
        &mut self,
        out: &mut String,
        node: &Node,
        outputs: &[(String, u32, u64)],
        ids: NodeIdentifiers,
        graph: &Graph,
        package: &Package,
    ) -> Result<()> {
        // The reader assigns a native default when a processor omits format
        let base = base_params_xml(&node.base, self, node.def == "pixel_processor").map_err(FormatError::Io)?;

        match node.def.as_str() {
            "output" => {
                let _ = write!(out, "<compOutputBridge><output v=\"{}\"/>", ids.graph_output.unwrap_or(0));
                if !base.is_empty() {
                    let _ = write!(out, "<parameters>{base}</parameters>");
                }
                out.push_str("</compOutputBridge>");
            }
            "input_color" | "input_grayscale" | "input_value" => {
                let _ = write!(out, "<compInputBridge><entry v=\"{}\"/><parameters>{base}", ids.input_entry.unwrap_or(0));
                if node.def != "input_value"
                    && let Some(name) = graph.input_images.get(&text_param(node, "identifier", "input"))
                    && !name.is_empty()
                {
                    out.push_str(&resource_parameter_xml("bitmapresourcepath", name, ids.self_uid, package));
                }
                out.push_str("</parameters></compInputBridge>");
            }
            "graph_instance" => {
                let sub_graph = node.instance.as_ref().map(|instance| instance.graph.clone()).unwrap_or_else(|| text_param(node, "graph", ""));
                let dependency = node
                    .instance
                    .as_ref()
                    .filter(|instance| !instance.package.is_empty())
                    .map_or(ids.self_uid, |instance| self.external_package_uid(&instance.package));
                let _ = write!(out, "<compInstance><path v=\"pkg:///{}?dependency={dependency}\"/><parameters>{base}", xml_escape(&sub_graph));

                // A graph input may have the same identifier as a native base parameter
                let mut overrides = String::new();
                for name in node.params.keys().filter(|name| *name != "graph" && !node.functions.contains_key(*name)).chain(node.functions.keys()) {
                    let target = if BASE_PARAMS.contains(&name.as_str()) { &mut overrides } else { &mut *out };
                    let literal = node.params.get(name).filter(|_| name != "graph");
                    if let Some(function) = node.functions.get(name) {
                        target.push_str(&dynamic_parameter_xml(name, 0, function, literal, self).map_err(FormatError::Io)?);
                    } else if let Some(value) = literal.and_then(|value| param_xml(name, value)) {
                        target.push_str(&value);
                    }
                }
                out.push_str("</parameters>");
                if !overrides.is_empty() {
                    let _ = write!(out, "<materialcraftOverrides>{overrides}</materialcraftOverrides>");
                }
                if let Some(instance) = &node.instance {
                    super::instance_interface::write(out, &instance.inputs).map_err(FormatError::Io)?;
                }
                write_bridgings(out, outputs);
                out.push_str("</compInstance>");
            }
            def if def == MISSING_NODE => {
                let name = text_param(node, "sbs_name", &node.label);
                let raw_params = match node.params.get("sbs_parameters") {
                    Some(Value::Text(s)) if is_parameters_element(s) => s.clone(),
                    _ => "<parameters/>".into(),
                };

                if text_param(node, "sbs_kind", "instance") == "filter" {
                    let _ = write!(out, "<compFilter><filter v=\"{}\"/>{raw_params}</compFilter>", xml_escape(&name));
                    return Ok(());
                }

                let package = text_param(node, "sbs_package", "");
                if package.is_empty() {
                    return Err(FormatError::Io(format!("missing package reference for `{name}`")));
                }

                let dependency = self.external_package_uid(&package);
                let path = text_param(node, "sbs_path", &name);
                let _ = write!(out, "<compInstance><path v=\"pkg:///{}?dependency={dependency}\"/>{raw_params}", xml_escape(&path));
                write_bridgings(out, outputs);
                out.push_str("</compInstance>");
            }
            def => match (filter_by_def(def), find(def)) {
                (Some(filter), Some(catalog_def)) => {
                    let _ = write!(out, "<compFilter><filter v=\"{}\"/><parameters>{base}", filter.sbs);
                    let stored = |id: &str| node.params.get(id).or_else(|| catalog_def.param(id).map(|p| &p.default));
                    let weights = (filter.sbs == "grayscaleconversion")
                        .then(|| Value::Float4(["red", "green", "blue", "alpha"].map(|id| stored(id).and_then(Value::as_f32).unwrap_or(0.0))));
                    let value_of = |id: &str| stored(id).or_else(|| if id == "weights" { weights.as_ref() } else { None });
                    for (sbs_name, mc_name) in filter.params {
                        let Some(value) = value_of(mc_name) else { continue };

                        let binding =
                            node.bindings.get(*mc_name).map(|identifier| function_graph::binding(identifier, value)).transpose().map_err(FormatError::Io)?;
                        let function = node.functions.get(*mc_name).or(binding.as_ref()).or_else(|| match value {
                            Value::Function(graph) => Some(graph.as_ref()),
                            _ => None,
                        });
                        if let Some(graph) = function {
                            let fallback = (!matches!(value, Value::Function(_))).then_some(value);
                            out.push_str(&dynamic_parameter_xml(sbs_name, 0, graph, fallback, self).map_err(FormatError::Io)?);
                            continue;
                        }

                        if matches!(*mc_name, "smoothness" | "crop_shape") && !node.params.contains_key(*mc_name) {
                            continue;
                        }
                        if filter.sbs == "shuffle"
                            && let Value::Enum(selector) = value
                        {
                            // SBS integers are signed; keep every selector bit through a save/load
                            out.push_str(&param_xml(sbs_name, &Value::Int(*selector as i32)).unwrap_or_default());
                        } else if *sbs_name == "fontdata" && materialcraft_nodes::atomic::uses_builtin_font(node) {
                            continue;
                        } else if filter.sbs == "text"
                            && *sbs_name == "fontdata"
                            && let Value::Text(name) = value
                            && let Some(resource) = package.resource(name)
                        {
                            let reference = Value::Text(format!("pkg:///{}?dependency={}", resource.sbs_path(), ids.self_uid));
                            out.push_str(&param_xml(sbs_name, &reference).unwrap_or_default());
                        } else {
                            out.push_str(&param_xml(sbs_name, value).unwrap_or_default());
                        }
                    }
                    out.push_str(&special_filter_params_xml(filter.sbs, &value_of, ids.self_uid, package));
                    out.push_str("</parameters>");
                    out.push_str(&super::parameter_array::write(node, value_of, self)?);
                    if let Some(Value::PatternGraph(graph)) = value_of("pattern") {
                        out.push_str(&super::pattern_graph::write(graph, self).map_err(FormatError::Io)?);
                    }
                    if matches!(filter.def, "bitmap" | "svg")
                        && let Some(Value::Text(reference)) = node.params.get("unresolved_resource")
                    {
                        let _ = write!(out, r#"<materialcraftUnresolvedResource v="{}"/>"#, xml_escape(reference));
                    }
                    if materialcraft_nodes::atomic::uses_builtin_font(node) {
                        out.push_str("<materialcraftBuiltinFont v=\"1\"/>");
                    }
                    out.push_str("</compFilter>");
                }
                _ => return Err(FormatError::Io(format!("`{def}` has no native primitive mapping; its SBS graph is required"))),
            },
        }

        Ok(())
    }
}
pub(super) type WrittenOutputs = Vec<(String, u32, u64)>;

pub(super) fn write_bridgings(out: &mut String, outputs: &[(String, u32, u64)]) {
    out.push_str("<outputBridgings>");
    for (port, _, uid) in outputs {
        let _ = write!(out, "<outputBridging><uid v=\"{uid}\"/><identifier v=\"{}\"/></outputBridging>", xml_escape(port));
    }
    out.push_str("</outputBridgings>");
}

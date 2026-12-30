//! Graph commands: open/rename/delete graphs, size and seed, frames, comments, pins, exposed inputs, selection, alignment and "create graph from selection"

use serde_json::{Value as J, json};

use materialcraft_core::{Graph, MAX_SIZE_LOG2, NodeId, OutputFormat, Value};

use crate::commands::{CommandSpec, always, bad, boolp, has_graph, has_selection, i64p, ids_param, strp, u64p};
use crate::{Result, Session, cmd};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "graph.open",
            "Open graph",
            [],
            None,
            "{graph: index or name, document?} opens the graph in its tab, giving it a tab when it has none; with document, in that open package",
            always,
            open
        ),
        cmd!("graph.delete", "Delete graph", [], None, "{graph?}", has_graph, delete),
        cmd!("graph.duplicate", "Duplicate graph", [], None, "{graph?}", has_graph, duplicate),
        cmd!(
            "graph.size",
            "Graph size",
            [],
            None,
            "{graph?, document?, width, height} in pixels (rounded up to powers of two, 1..8192) or {log2: [w, h]}",
            always,
            size
        ),
        cmd!(
            "graph.outputSize",
            "Output size",
            [],
            None,
            "{graph?, document?, value: [width, height], inheritance?: absolute|relativeToParent|relativeToInput} sets log2 dimensions or signed offsets from the parent",
            always,
            output_size
        ),
        cmd!("graph.seed", "Random seed", [], None, "{seed?, inheritance?: absolute|relativeToParent|relativeToInput, graph?, document?}", always, seed),
        cmd!("graph.format", "Output format", [], None, "{format: inherit|u8|u16|f16|f32, graph?, document?}", always, format),
        cmd!(
            "graph.cook",
            "Compute graph",
            [],
            None,
            "{full?: bool, graph?: index (another graph of the package cooks at full size into the cache)} cooks now; returns per-node timings and errors",
            has_graph,
            cook
        ),
        cmd!("graph.exposed.set", "Set input value", [], None, "{id, value, document?, graph?}", always, exposed_set),
        cmd!("graph.exposed.delete", "Delete input", [], None, "{id, document?, graph?}", always, exposed_delete),
        cmd!(
            "graph.preset.save",
            "Save preset",
            [],
            None,
            "{name, ids?, document?, graph?} stores the current input values as a preset (replacing one of that name)",
            always,
            preset_save
        ),
        cmd!("graph.preset.apply", "Apply preset", [], None, "{name, document?, graph?}", always, preset_apply),
        cmd!("graph.preset.delete", "Delete preset", [], None, "{name, document?, graph?}", always, preset_delete),
        cmd!("graph.select", "Select nodes", [], None, "{ids, add?: bool}", has_graph, select),
        cmd!("graph.selectUpstream", "Select upstream nodes", [], None, "{ids?}", has_selection, |s, p| select_stream(s, p, true)),
        cmd!("graph.selectDownstream", "Select downstream nodes", [], None, "{ids?}", has_selection, |s, p| select_stream(s, p, false)),
        cmd!(
            "graph.createFromSelection",
            "Create graph from selection",
            [],
            None,
            "{name?, ids?} moves the nodes into a new graph and replaces them with an instance",
            has_selection,
            from_selection
        ),
    ]
}

pub(crate) fn graph_index(s: &Session, p: &J) -> Result<usize> {
    match p.get("graph") {
        None | Some(J::Null) => Ok(s.graph),
        Some(J::String(name)) => {
            s.pkg.graph_by_name(name).map(|(i, _)| i).ok_or_else(|| bad("graph", format!("unknown or ambiguous graph `{name}`; use its full SBS path")))
        }
        Some(v) => {
            let i = v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad("graph", "`graph` is an index or an SBS path"))?;
            s.pkg.graph(i)?;
            Ok(i)
        }
    }
}

fn seed(session: &mut Session, parameters: &J) -> Result<J> {
    let command = "graph.seed";
    let seed = parameters
        .get("seed")
        .map(|_| i64p(parameters, "seed").map(|n| n.clamp(0, i64::from(i32::MAX)) as i32).ok_or_else(|| bad(command, "expected an integer seed")))
        .transpose()?;
    let mode = parameters
        .get("inheritance")
        .map(|v| serde_json::from_value(v.clone()).map_err(|error| bad(command, format!("invalid inheritance: {error}"))))
        .transpose()?;
    if seed.is_none() && mode.is_none() {
        return Err(bad(command, "a seed or inheritance mode is required"));
    }
    let target = crate::GraphTarget::resolve(session, parameters)?;
    target.edit_merged(session, &format!("graph.seed:{}:{}", target.document, target.graph), "Random seed", |package| {
        let graph = package.graph_mut(target.graph)?;
        if let Some(seed) = seed {
            graph.seed = seed;
            graph.seed_function = None;
        }
        if let Some(mode) = mode {
            graph.seed_mode = mode;
        }
        Ok(J::Null)
    })
}

fn open(session: &mut Session, parameters: &J) -> Result<J> {
    let index = match parameters.get("document") {
        None | Some(J::Null) => graph_index(session, parameters)?,
        Some(_) => {
            let target = crate::GraphTarget::resolve(session, parameters)?;
            session.switch_document(target.document)?;
            target.graph
        }
    };

    session.open_graph_index(index);
    session.add_graph_tab();

    Ok(json!({"document": session.document_id, "graph": index, "name": session.pkg.graphs.get(index).map(|graph| graph.name.clone())}))
}

fn delete(s: &mut Session, p: &J) -> Result<J> {
    let i = graph_index(s, p)?;
    s.edit("Delete graph", |s| {
        s.pkg.folders = s.pkg.folder_paths().into_iter().collect();
        s.pkg.graphs.remove(i);
        if i < s.graph {
            s.graph -= 1;
        }
        s.material_preview.remove_graph(i);
        s.clear_preview_results();
        s.clipboard = None;
        s.embedded_clipboard = None;
        s.graph = s.graph.min(s.pkg.graphs.len().saturating_sub(1));
        s.selection.clear();
        s.annotation_selection = None;
        s.view2d.node = None;
        Ok(json!({"graphs": s.pkg.graphs.len()}))
    })
}

fn duplicate(s: &mut Session, p: &J) -> Result<J> {
    let i = graph_index(s, p)?;
    s.edit("Duplicate graph", |s| {
        let mut g = s.pkg.graph(i)?.clone();
        g.name = crate::folder_path::unique(&s.pkg, &g.folder, &g.name);
        s.pkg.graphs.push(g);
        s.graph = s.pkg.graphs.len() - 1;
        s.open_material_preview();
        s.selection.clear();
        s.annotation_selection = None;
        Ok(json!({"graph": s.graph}))
    })
}

fn size(s: &mut Session, p: &J) -> Result<J> {
    let target = crate::GraphTarget::resolve(s, p)?;
    let (w, h) = if let Some(a) = p.get("log2").and_then(J::as_array) {
        let exponent = |axis: usize| a.get(axis).and_then(J::as_u64).unwrap_or(10).min(u64::from(MAX_SIZE_LOG2)) as u32;
        (exponent(0), exponent(1))
    } else {
        let w = u64p(p, "width").ok_or_else(|| bad("graph.size", "`width` is required"))?;
        (Graph::parent_size_log2(w), Graph::parent_size_log2(u64p(p, "height").unwrap_or(w)))
    };

    target.edit_merged(s, &format!("graph.size:{}:{}", target.document, target.graph), "Graph size", |package| {
        package.graph_mut(target.graph)?.size = [w, h];
        Ok(json!({"width": 1u32 << w, "height": 1u32 << h}))
    })
}

fn output_size(session: &mut Session, parameters: &J) -> Result<J> {
    use materialcraft_core::{GraphSizeOffset, MIN_SIZE_LOG2, SizeMode};

    const COMMAND: &str = "graph.outputSize";
    const MIN_OFFSET: i32 = -12;
    let target = crate::GraphTarget::resolve(session, parameters)?;
    let graph = target.get(session)?;
    if graph.function.is_some() || graph.output_size_function.is_some() {
        return Err(bad(COMMAND, "a function supplies the output size"));
    }

    // A value-only edit retains the file's inheritance mode, including an implicit input mode
    let current = graph.output_size_setting();
    let mode = match parameters.get("inheritance") {
        None => current.0,
        Some(value) if value == "absolute" => SizeMode::Absolute,
        Some(value) if value == "relativeToParent" => SizeMode::RelativeToParent,
        Some(value) if value == "relativeToInput" => SizeMode::RelativeToInput,
        Some(_) => return Err(bad(COMMAND, "expected absolute, relativeToInput or relativeToParent")),
    };
    let value: [i32; 2] = serde_json::from_value(parameters["value"].clone()).map_err(|_| bad(COMMAND, "expected two integer exponents"))?;
    let minimum = if mode == SizeMode::Absolute { MIN_SIZE_LOG2 as i32 } else { MIN_OFFSET };
    if value.iter().any(|axis| !(minimum..=MAX_SIZE_LOG2 as i32).contains(axis)) {
        return Err(bad(COMMAND, "output size exponent out of range"));
    }

    if current != (mode, value) {
        let key = format!("{COMMAND}:{}:{}", target.document, target.graph);
        target.edit_merged(session, &key, "Output size", |package| {
            let graph = package.graph_mut(target.graph)?;
            graph.absolute_output_size = (mode == SizeMode::Absolute).then_some(value);
            graph.relative_output_size = match mode {
                SizeMode::Absolute => None,
                SizeMode::RelativeToParent => Some(GraphSizeOffset::Parent(value)),
                SizeMode::RelativeToInput if value == [0; 2] => None,
                SizeMode::RelativeToInput => Some(GraphSizeOffset::Input(value)),
            };
            Ok(())
        })?;
    }

    Ok(json!({"inheritance": mode, "value": value}))
}

fn format(s: &mut Session, p: &J) -> Result<J> {
    let target = crate::GraphTarget::resolve(s, p)?;
    let f = match strp(p, "format") {
        Some("inherit") => OutputFormat::Inherit,
        Some("u8" | "8") => OutputFormat::U8,
        Some("u16" | "16") => OutputFormat::U16,
        Some("f16") => OutputFormat::F16,
        Some("f32" | "32") => OutputFormat::F32,
        _ => return Err(bad("graph.format", "`format` is inherit, u8, u16, f16 or f32")),
    };

    target.edit(s, "Output format", |package| {
        package.graph_mut(target.graph)?.format = f;
        Ok(J::Null)
    })
}

fn cook(session: &mut Session, parameters: &J) -> Result<J> {
    let index = match parameters.get("graph").filter(|graph| !graph.is_null()) {
        None => session.graph,
        Some(graph) => {
            let index = graph.as_u64().and_then(|index| usize::try_from(index).ok()).ok_or_else(|| bad("graph.cook", "`graph` is a graph index"))?;
            let graph = session.pkg.graph(index)?;
            if graph.function.is_some() {
                return Err(bad("graph.cook", "a Function Graph has no outputs to compute"));
            }

            index
        }
    };
    let full = if index != session.graph || boolp(parameters, "full") == Some(true) {
        Some(session.cook_full(index))
    } else {
        session.cook();
        None
    };
    let cooked = full.as_ref().unwrap_or(&session.cooked);
    let mut definitions = std::collections::HashMap::with_capacity(cooked.nodes.len());
    for node in &session.pkg.graph(index)?.nodes {
        definitions.entry(node.id).or_insert(node.def.as_str());
    }
    Ok(json!({
        "ms": cooked.ms,
        "gpuOperations": cooked.gpu_work.operations,
        "gpuDispatches": cooked.gpu_work.dispatches,
        "gpuTransfers": {
            "inputUploadBytes": cooked.gpu_work.input_upload_bytes,
            "reusedInputBytes": cooked.gpu_work.reused_input_bytes,
            "deviceCopyBytes": cooked.gpu_work.device_copy_bytes,
            "readbackBytes": cooked.gpu_work.readback_bytes,
        },
        "nodes": cooked.nodes.iter().map(|(id, result)| {
            json!({"id": id.0, "def": definitions.get(id), "ms": result.ms, "cached": result.cached, "backend": result.backend(), "gpu": result.gpu.as_deref(), "error": result.error,
                   "size": result.outputs.first().and_then(materialcraft_eval::NodeOutput::image_info).map(|(size, _)| size)})
        }).collect::<Vec<_>>(),
    }))
}

/// Graph-space bounding rect of nodes `ids` (node cards are about 96×110)
pub fn nodes_rect(session: &Session, ids: &[NodeId]) -> Option<[f32; 4]> {
    let graph = session.graph().ok()?;
    node_bounds(graph.nodes.iter().filter(|node| ids.contains(&node.id)))
}

fn node_bounds<'a>(nodes: impl Iterator<Item = &'a materialcraft_core::Node>) -> Option<[f32; 4]> {
    const CARD_WIDTH: f32 = 96.0;
    const CARD_HEIGHT: f32 = 110.0;
    let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for node in nodes {
        let [x, y] = node.pos;
        bounds = [bounds[0].min(x), bounds[1].min(y), bounds[2].max(x + CARD_WIDTH), bounds[3].max(y + CARD_HEIGHT)];
    }

    let [left, top, right, bottom] = bounds;
    (left < f32::MAX).then_some([left, top, right - left, bottom - top])
}

fn exposed_set(s: &mut Session, p: &J) -> Result<J> {
    let id = strp(p, "id").ok_or_else(|| bad("graph.exposed.set", "`id` is required"))?.to_string();
    let v = p.get("value").ok_or_else(|| bad("graph.exposed.set", "`value` is required"))?;
    let target = crate::GraphTarget::resolve(s, p)?;
    let input = target.get(s)?.exposed.iter().find(|e| e.id == id).ok_or_else(|| bad("graph.exposed.set", format!("no input `{id}`")))?;
    let mut value = input.default.coerce_json(v).ok_or_else(|| bad("graph.exposed.set", format!("`{id}` takes a {}", input.default.type_name())))?;
    input.clamp_value(&mut value);
    target.edit_merged(s, &format!("exposed:{}:{id}", target.graph), "Set input", |pkg| {
        pkg.graph_mut(target.graph)?.inputs.insert(id.clone(), value);
        Ok(J::Null)
    })
}

fn exposed_delete(session: &mut Session, parameters: &J) -> Result<J> {
    let identifier = strp(parameters, "id").ok_or_else(|| bad("graph.exposed.delete", "`id` is required"))?.to_string();
    let target = crate::GraphTarget::resolve(session, parameters)?;
    let graph = target.get(session)?;
    if graph.exposed.iter().filter(|entry| entry.id == identifier).count() != 1 {
        return Err(bad("graph.exposed.delete", "expected one matching declaration"));
    }
    for (driver, label) in [(&graph.output_size_function, "output size"), (&graph.seed_function, "random seed")] {
        if let Some(function) = driver
            && function.nodes.iter().any(|node| node.op.starts_with("get_") && crate::function_variables::variable_name(node) == Some(identifier.as_str()))
        {
            return Err(bad(
                "graph.exposed.delete",
                format!("The graph {label} function still reads `{identifier}`. Edit the function before deleting its input."),
            ));
        }
    }
    target.edit(session, "Delete input", |package| {
        let graph = package.graph_mut(target.graph)?;
        // Only surviving conditions matter. A rejected edit restores the declaration.
        graph.exposed.retain(|input| input.id != identifier);
        if crate::graph_property_commands::visibility_depends_on(graph, &identifier) {
            return Err(bad("graph.exposed.delete", format!("Update the Visible if conditions that use {identifier} before removing it.")));
        }
        for preset in &mut graph.presets {
            preset.values.remove(&identifier);
        }
        graph.inputs.remove(&identifier);
        for node in &mut graph.nodes {
            node.bindings.retain(|_, input| *input != identifier);

            // Detach direct input links without discarding user-authored function logic
            node.functions.retain(|_, function| function.input_identifier() != Some(identifier.as_str()));
            node.base.functions.retain(|_, function| function.input_identifier() != Some(identifier.as_str()));
        }

        Ok(J::Null)
    })
}

fn preset_name(p: &J, cmd: &str) -> Result<String> {
    strp(p, "name").map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).ok_or_else(|| bad(cmd, "`name` is required"))
}

fn preset_save(s: &mut Session, p: &J) -> Result<J> {
    let name = preset_name(p, "graph.preset.save")?;
    let target = crate::GraphTarget::resolve(s, p)?;
    let ids = p
        .get("ids")
        .map(|v| serde_json::from_value::<std::collections::HashSet<String>>(v.clone()).map_err(|_| bad("graph.preset.save", "expected a list of input names")))
        .transpose()?;
    target.edit(s, "Save preset", |package| {
        let g = package.graph_mut(target.graph)?;
        let values = g
            .exposed
            .iter()
            .filter(|input| ids.as_ref().is_none_or(|ids| ids.contains(&input.id)))
            .filter_map(|e| g.input_value(&e.id).map(|v| (e.id.clone(), v.clone())))
            .collect::<std::collections::BTreeMap<_, _>>();
        if ids.as_ref().is_some_and(|ids| ids.is_empty() || ids.len() != values.len()) {
            return Err(bad("graph.preset.save", "select at least one valid input"));
        }
        if let Some(existing) = g.presets.iter_mut().find(|preset| preset.name == name) {
            existing.values = values;
        } else {
            g.presets.push(materialcraft_core::Preset { name: name.clone(), values });
        }
        Ok(json!({"presets": g.presets.len()}))
    })
}

fn preset_apply(s: &mut Session, p: &J) -> Result<J> {
    let name = preset_name(p, "graph.preset.apply")?;
    let target = crate::GraphTarget::resolve(s, p)?;
    target.edit(s, "Apply preset", |package| {
        let g = package.graph_mut(target.graph)?;
        let preset = g.presets.iter().find(|x| x.name == name).cloned().ok_or_else(|| bad("graph.preset.apply", format!("no preset `{name}`")))?;
        for (identifier, value) in preset.values {
            if preset_value_matches(g, &identifier, &value) {
                g.inputs.insert(identifier, value);
            }
        }
        Ok(J::Null)
    })
}

pub(crate) fn preset_value_matches(graph: &Graph, identifier: &str, value: &Value) -> bool {
    graph.exposed.iter().any(|input| input.id == identifier && input.default.type_name() == value.type_name())
}

fn preset_delete(s: &mut Session, p: &J) -> Result<J> {
    let name = preset_name(p, "graph.preset.delete")?;
    let target = crate::GraphTarget::resolve(s, p)?;
    target.edit(s, "Delete preset", |package| {
        let graph = package.graph_mut(target.graph)?;
        let index = graph.presets.iter().position(|preset| preset.name == name).ok_or_else(|| bad("graph.preset.delete", "no matching preset"))?;
        graph.presets.remove(index);
        Ok(J::Null)
    })
}

fn select(s: &mut Session, p: &J) -> Result<J> {
    let ids = ids_param(s, "graph.select", p)?;
    if boolp(p, "add") == Some(true) {
        for id in ids {
            if !s.selection.contains(&id) {
                s.selection.push(id);
            }
        }
    } else {
        s.selection = ids;
    }
    Ok(json!({"selection": s.selection.iter().map(|i| i.0).collect::<Vec<_>>()}))
}

fn select_stream(s: &mut Session, p: &J, up: bool) -> Result<J> {
    let ids = ids_param(s, "graph.select", p)?;
    let g = s.graph()?;
    let mut sel = ids.clone();
    for id in ids {
        for n in if up { g.upstream(id) } else { g.downstream(id) } {
            if !sel.contains(&n) {
                sel.push(n);
            }
        }
    }
    s.selection = sel;
    Ok(json!({"selected": s.selection.len()}))
}

fn from_selection(session: &mut Session, params: &J) -> Result<J> {
    use std::collections::{HashMap, HashSet, hash_map::Entry};

    const INPUT_MARGIN: f32 = 160.0;
    const OUTPUT_MARGIN: f32 = 80.0;
    const PORT_SPACING: f32 = 120.0;
    let ids = ids_param(session, "graph.createFromSelection", params)?;
    let base = crate::folder_path::name(strp(params, "name").unwrap_or("Sub_graph"))?;

    session.edit("Create graph from selection", |session| {
        let name = crate::folder_path::unique(&session.pkg, "", base);
        let source = session.graph()?.clone();
        let mut extracted = Graph::new(&name);
        extracted.size = source.size;
        extracted.seed = source.seed;
        extracted.format = OutputFormat::Inherit;
        extracted.next_id = source.next_id;

        let selected: HashSet<_> = ids.iter().copied().collect();
        let copied = source.nodes.iter().filter(|node| selected.contains(&node.id));
        let labels = copied.clone().filter(|node| node.is_graph_port()).map(|node| node.label.as_str()).collect();
        let mut input_labels = crate::node_cmds::free_port_labels(&labels, "Input");
        let mut output_labels = crate::node_cmds::free_port_labels(&labels, "Output");
        extracted.nodes = copied.cloned().collect();
        let [left, top, width, _] = node_bounds(extracted.nodes.iter()).unwrap_or_default();

        // Keep boundary wires in source order so identifiers stay stable
        let mut inputs = Vec::new();
        let mut outgoing = Vec::new();
        for wire in &source.connections {
            match (selected.contains(&wire.from), selected.contains(&wire.to)) {
                (true, true) => extracted.connections.push(wire.clone()),
                (false, true) => inputs.push((wire, format!("input_{}", inputs.len() + 1))),
                (true, false) => outgoing.push(wire),
                (false, false) => {}
            }
        }

        for (index, (wire, identifier)) in inputs.iter().enumerate() {
            let id = extracted.add_node("input_color", [left - INPUT_MARGIN, top + index as f32 * PORT_SPACING]);
            let input = extracted.node_mut(id)?;
            input.label = input_labels.next().unwrap_or_default();
            input.params.insert("identifier".into(), Value::Text(identifier.clone()));
            extracted.connect(id, "output", wire.to, &wire.to_port)?;
        }

        // Multiple destinations share one output for each source port
        let mut outputs = HashMap::new();
        for wire in &outgoing {
            let index = outputs.len();
            let Entry::Vacant(slot) = outputs.entry((wire.from, wire.from_port.as_str())) else { continue };
            let identifier = slot.insert(format!("output_{}", index + 1));
            let id = extracted.add_node("output", [left + width + OUTPUT_MARGIN, top + index as f32 * PORT_SPACING]);
            let usage = materialcraft_core::ComponentUsage::ANY_INDEX;
            let output = extracted.node_mut(id)?;
            output.label = output_labels.next().unwrap_or_default();
            output.automatic_output_label = true;
            output.params.extend([("identifier".to_string(), Value::Text(identifier.clone())), ("usage".to_string(), Value::Enum(usage))]);
            extracted.connect(wire.from, &wire.from_port, id, "input")?;
        }

        if !extracted.nodes.iter().any(|node| node.def == "output") {
            return Err(bad("graph.createFromSelection", "the selection needs an output node or an outgoing connection before it can become an instance"));
        }

        session.pkg.graphs.push(extracted);
        let parent = session.graph_mut()?;
        parent.remove_nodes(&ids);
        let instance_id = parent.add_node("graph_instance", [left, top]);
        let instance = parent.node_mut(instance_id)?;

        // Cancel the standalone seed offset so parent seed edits still reach the extracted nodes
        instance.base.seed = source.seed.wrapping_neg();
        instance.params.insert("graph".into(), Value::Text(name.clone()));
        for (wire, identifier) in inputs {
            parent.connect(wire.from, &wire.from_port, instance_id, &identifier)?;
        }

        for wire in outgoing {
            if let Some(identifier) = outputs.get(&(wire.from, wire.from_port.as_str())) {
                parent.connect(instance_id, identifier, wire.to, &wire.to_port)?;
            }
        }

        session.selection = vec![instance_id];
        Ok(json!({"graph": name, "instance": instance_id.0}))
    })
}

#[cfg(test)]
#[path = "graph_cmds.test.rs"]
mod tests;

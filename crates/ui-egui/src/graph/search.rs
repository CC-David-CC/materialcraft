use super::{
    NodeBadge, NodePalette, NodeSearch, NodeType,
    editor_target::EditorTarget,
    node_search::{SearchCandidate, SearchPick, SearchWire},
};
use crate::{
    MaterialCraftApp,
    appearance::dialog,
    function::{FunctionEditor, library::FunctionLibraryDrag},
    i18n::tr,
};
use craft_behavior::kurbo::Point;
use craft_ui::{
    contract::{ActivateOn, Bind, CollectionEvent, LeadOnOpen, Props as _, Show as _, ShowCollection as _, ShowContainer as _, Sizing},
    list::{List, ListRow},
    popover::Popover,
    runtime::focus::Initial,
    text::TextField,
};
use egui::{Pos2, Ui};
use materialcraft_engine::{
    FunctionEdit, LibraryItem,
    core::{Graph, NodeId, Package, ValueType},
    eval,
    graph_visibility::GraphVisibility,
    nodes,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    hash::{DefaultHasher, Hash, Hasher},
};

/// The editor whose search candidates are being read.
pub(crate) enum SearchEditor<'a> {
    /// The material graph.
    Material,
    /// The Function editor.
    Function(&'a mut FunctionEditor),
}

/// Opens a search at a graph point, leaving an open search for the same editor unchanged.
pub(crate) fn open(app: &mut MaterialCraftApp, editor: EditorTarget, at: Pos2, wire: Option<SearchWire>) {
    if app.graph.search.as_ref().is_some_and(|search| search.editor == editor) {
        return;
    }

    let graphs = match (editor, &wire) {
        (EditorTarget::Material, Some(wire)) => graph_candidates(app, wire),
        _ => Vec::new(),
    };
    let graph_revision = (app.session.revision(), app.session.library_generation());
    app.graph.search = Some(NodeSearch { at, text: String::new(), wire, editor, function: None, graphs, graph_revision });
}

/// Returns candidates whose label, id, and group contain every query word: the material graph's for `function` `None`,
/// else that Function editor's.
pub(crate) fn candidates(app: &MaterialCraftApp, function: Option<&FunctionEditor>, text: &str) -> Vec<SearchCandidate> {
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    let mut all: Vec<(String, SearchCandidate)> = Vec::new();
    match function {
        None => {
            for definition in materialcraft_engine::nodes::catalog().iter().filter(|d| d.id != "graph_instance") {
                let search_text = format!("{} {} {}", definition.label.to_lowercase(), definition.id.to_lowercase(), definition.category.to_lowercase());
                if words.iter().all(|word| search_text.contains(word)) {
                    let candidate = SearchCandidate {
                        label: tr(definition.label).to_string(),
                        group: tr(definition.group()).to_string(),
                        pick: SearchPick::Definition(definition.id),
                    };
                    all.push((definition.label.to_string(), candidate));
                }
            }
            if matches!(app.graph.search.as_ref().and_then(|search| search.wire.as_ref()), Some(SearchWire::To(_))) {
                all.retain(|(_, candidate)| match &candidate.pick {
                    SearchPick::Definition(id) => materialcraft_engine::nodes::find(id).is_some_and(|definition| !definition.outputs.is_empty()),
                    SearchPick::Graph { .. } | SearchPick::Function(_) => true,
                });
            }
            if let Some(search) = &app.graph.search {
                for (search_text, candidate) in &search.graphs {
                    if words.iter().all(|word| search_text.contains(word)) {
                        all.push((candidate.label.clone(), candidate.clone()));
                    }
                }
            }
        }
        Some(editor) => {
            let Some(target) = editor.command_target() else { return Vec::new() };
            let mut entries: Vec<(String, SearchCandidate)> = target
                .available_operations(&app.session)
                .map(|operation| {
                    let pick = SearchPick::Function(FunctionLibraryDrag::Operation(operation.id.into()));
                    (operation.id.to_string(), SearchCandidate { label: tr(operation.label).to_string(), group: tr(operation.category).to_string(), pick })
                })
                .collect();
            for entry in app.session.library_entries().iter() {
                if let LibraryItem::FunctionInstance { package, graph } = &entry.item
                    && entry.missing.is_none()
                {
                    let group = entry.category.rsplit('/').next().unwrap_or(&entry.category).to_string();
                    let pick = SearchPick::Function(FunctionLibraryDrag::Instance { package: package.clone(), graph: graph.clone() });
                    entries.push((entry.id.clone(), SearchCandidate { label: entry.label.clone(), group, pick }));
                }
            }
            let mut seen = BTreeSet::new();
            for (id, candidate) in entries {
                let search_text = format!("{} {} {}", candidate.label.to_lowercase(), id.to_lowercase(), candidate.group.to_lowercase());
                if !words.iter().all(|word| search_text.contains(word)) {
                    continue;
                }

                let source = match &candidate.pick {
                    SearchPick::Function(FunctionLibraryDrag::Operation(operation)) => (operation.clone(), String::new()),
                    SearchPick::Function(FunctionLibraryDrag::Instance { package, graph }) => (package.clone(), graph.clone()),
                    SearchPick::Definition(_) | SearchPick::Graph { .. } => continue,
                };
                if seen.insert(source) {
                    all.push((candidate.label.clone(), candidate));
                }
            }
        }
    }

    if let Some(first) = words.first() {
        all.sort_by_key(|(label, _)| !label.to_lowercase().starts_with(first));
    }

    all.into_iter().map(|(_, candidate)| candidate).collect()
}

/// Match image and value ports as graph.connect does. Dots and output nodes also accept values.
fn graph_candidates(app: &MaterialCraftApp, wire: &SearchWire) -> Vec<(String, SearchCandidate)> {
    let Ok(current) = app.session.graph() else { return Vec::new() };
    let (value_type, accepts_any) = match wire {
        SearchWire::From((node, port)) => {
            let Ok(kind) = nodes::output_port_value_type(current, *node, port) else { return Vec::new() };
            (kind, false)
        }
        SearchWire::To((node, port)) => {
            let Ok(target) = current.node(*node) else { return Vec::new() };
            let (inputs, _) = eval::ports(&app.session.pkg, current, target);
            let Some(input) = inputs.iter().find(|input| &input.id == port) else { return Vec::new() };

            (input.value_type, input.value_type.is_none() && matches!(target.def.as_str(), "dot" | "output"))
        }
    };

    let mut found = Vec::new();
    let mut add = |package: Option<&str>, source: &Package, graph: &Graph, label: &str, group: &str| {
        let (inputs, outputs) = nodes::graph_interface::graph_ports(graph);
        if outputs.is_empty() {
            return;
        }

        // A newly added instance inherits the source's current input values.
        let output = matches!(wire, SearchWire::To(_));
        let ports = if output { outputs } else { inputs };
        let declarations = graph.nodes.iter().filter(|node| node.is_graph_port() && (node.def == "output") == output);
        let visibility = GraphVisibility::new(graph);
        let Some((port, _)) = ports
            .into_iter()
            .zip(declarations)
            .find(|(port, node)| (accepts_any || ValueType::from_code(port.type_code) == value_type) && visibility.port_visible(node))
        else {
            return;
        };

        let path = package.or(app.session.path.as_deref());
        if !app.session.graph_instance_would_cycle(source, path, graph).is_ok_and(|cycle| !cycle) {
            return;
        }

        let graph = graph.sbs_path();
        let search_text = format!("{} {} {}", label.to_lowercase(), graph.to_lowercase(), group.to_lowercase());
        let group = tr(group.rsplit('/').next().unwrap_or(group)).to_string();
        let pick = SearchPick::Graph { package: package.map(str::to_string), graph, port: port.identifier };
        found.push((search_text, SearchCandidate { label: label.to_string(), group, pick }));
    };

    // The same graph may sit in two library categories
    let mut seen = BTreeSet::new();
    let entries = app.session.library_entries();
    for entry in entries.iter() {
        if let LibraryItem::Instance { package, graph } = &entry.item
            && entry.missing.is_none()
            && seen.insert((package, graph))
            && let Some(source) = app.session.pkg.dependencies.get(package)
            && let Some((_, graph)) = source.graph_by_name(graph)
        {
            add(Some(package), source, graph, &entry.label, &entry.category);
        }
    }

    for (index, graph) in app.session.pkg.graphs.iter().enumerate() {
        if index != app.session.graph && graph.function.is_none() {
            add(None, &app.session.pkg, graph, graph.display_name(), "Current package");
        }
    }

    found
}

/// Reports the current search state to the inspection interface.
pub(crate) fn inspect(app: &MaterialCraftApp, ctx: &egui::Context) -> Option<Value> {
    let search = app.graph.search.as_ref()?;
    let function = search.editor == EditorTarget::Function;
    let rows = if function {
        app.function_editor.as_ref().map(|editor| candidates(app, Some(editor), &search.text)).unwrap_or_default()
    } else {
        candidates(app, None, &search.text)
    };
    let id = egui::Id::unique("materialcraft-node-search-list");
    Some(json!({
        "editor": if function { "function" } else { "material" },
        "at": [search.at.x, search.at.y],
        "text": search.text,
        "selected": craft_ui::contract::lead_position(ctx, id),
        "rows": rows.into_iter().map(|row| row.label).collect::<Vec<_>>()
    }))
}

/// Shows the shared node search for one editor, at its graph point through that editor's view.
pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, mut editor: SearchEditor<'_>) {
    const MAX_VISIBLE_ROWS: u16 = 12;

    let (target, view) = match &editor {
        SearchEditor::Material => (EditorTarget::Material, app.ui.graph_camera.view(app.graph.view)),
        SearchEditor::Function(editor) => (EditorTarget::Function, editor.view),
    };

    if let SearchEditor::Function(editor) = &editor
        && let Some(search) = app.graph.search.as_mut()
        && search.editor == EditorTarget::Function
    {
        let function = (editor.graph, editor.node, editor.target.clone());
        if search.function.as_ref().is_some_and(|bound| *bound != function) {
            app.graph.search = None;
            return;
        }

        search.function = Some(function);
    }

    let Some(search) = app.graph.search.as_ref().filter(|search| search.editor == target) else { return };

    // An edit or library reload can invalidate both the dragged pin and the matching ports
    if target == EditorTarget::Material && search.wire.is_some() && search.graph_revision != (app.session.revision(), app.session.library_generation()) {
        app.graph.search = None;
        return;
    }

    let at = view.to_screen(Point::new(f64::from(search.at.x), f64::from(search.at.y)));
    let mut open = true;
    let mut text = search.text.clone();
    let mut picked = None;
    let mut hasher = DefaultHasher::new();
    text.trim().hash(&mut hasher);
    app.session.library_generation().hash(&mut hasher);
    let stamp = hasher.finish();
    let function = match &editor {
        SearchEditor::Material => None,
        SearchEditor::Function(editor) => Some(&**editor),
    };

    let popup = Popover::new(tr("Node Search"), Bind::bound(&mut open)).at_point(at).initial_focus(Initial::FirstField);
    let result = dialog::popover(ui, popup).show(ui, |ui, _| {
        dialog::fields().show(ui, |ui, _| {
            TextField::search(tr("Search nodes..."), Bind::bound(&mut text))
                .sizing(Sizing::FillWidth)
                .drives(egui::Id::unique("materialcraft-node-search-list"))
                .show(ui);
            let rows = candidates(app, function, &text);
            let list_id = egui::Id::unique("materialcraft-node-search-list");

            // Show which row Enter will add while the field keeps focus
            let lead = craft_ui::contract::lead_position(ui.ctx(), list_id).unwrap_or(0).min(rows.len().saturating_sub(1));
            let shown = if rows.is_empty() { craft_behavior::Selection::default() } else { craft_behavior::Selection::single(lead) };
            let list = List::new(tr("Search results"))
                .id(list_id)
                .select(craft_ui::contract::SelectMode::Single)
                .selection(Bind::given(shown))
                .activate(ActivateOn::Click)
                .lead_on_open(LeadOnOpen::First)
                .empty(tr("No matching node"))
                .max_rows(MAX_VISIBLE_ROWS)
                .rows_stamp(stamp);
            let env = craft_ui::runtime::env::Env::of(ui);
            let cx = craft_ui::style::StyleCx::of_env(ui.ctx(), &env);
            let palette = NodePalette::from_style(&cx);
            let badges: Vec<_> = rows
                .iter()
                .map(|row| {
                    let kind = match &row.pick {
                        SearchPick::Definition(def) => NodeType::Material(def),
                        SearchPick::Graph { .. } => NodeType::Material("graph_instance"),
                        SearchPick::Function(FunctionLibraryDrag::Operation(op)) => NodeType::Function(op),
                        SearchPick::Function(FunctionLibraryDrag::Instance { .. }) => NodeType::Function("instance"),
                    };
                    NodeBadge::new(kind, &palette, &cx)
                })
                .collect();
            let mut item = |index: &usize, _cx: &mut craft_ui::contract::ItemCx<'_, '_, usize>| {
                let row = &rows[*index];
                ListRow::new(row.label.clone()).icon(badges[*index].icon()).trailing(row.group.clone())
            };

            let response = list.show_items(ui, &SearchRows(&rows), &mut item);
            for event in response.events {
                if let CollectionEvent::Activate(index) = event {
                    picked = rows.get(index).map(|candidate| candidate.pick.clone());
                }
            }
        });
    });
    if let Some(search) = app.graph.search.as_mut() {
        search.text = text;
    }

    if let Some(pick) = picked {
        if let Some(search) = app.graph.search.take() {
            pick_candidate(app, &mut editor, &search, pick);
        }
    } else if !open || result.output.closed.is_some() {
        app.graph.search = None;
    }
}

struct SearchRows<'a>(&'a [SearchCandidate]);

impl craft_behavior::DisplayOrder<usize> for SearchRows<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }
}

impl craft_behavior::ItemSource<usize> for SearchRows<'_> {}

fn pick_candidate(app: &mut MaterialCraftApp, editor: &mut SearchEditor<'_>, search: &NodeSearch, pick: SearchPick) {
    const NODE_TOP_OFFSET: f32 = 20.0;

    match (editor, pick) {
        (SearchEditor::Material, SearchPick::Definition(def)) => {
            let mut params = json!({"def": def, "at": [search.at.x, search.at.y - NODE_TOP_OFFSET]});
            if let Some(SearchWire::From((node, port))) = &search.wire {
                params["connectFrom"] = json!({"node": node.0, "port": port});
            }
            if let Some(id) = app.run("graph.node.add", params).and_then(|result| result.get("id").and_then(Value::as_u64))
                && let Some(SearchWire::To((to, port))) = &search.wire
                && let Some(output) = app.session.output_ports(NodeId(id)).first().cloned()
            {
                app.run("graph.connect", json!({"from": id, "fromPort": output, "to": to.0, "toPort": port}));
            }
        }
        (SearchEditor::Material, SearchPick::Graph { package, graph, port }) => {
            let Some(wire) = &search.wire else { return };
            let mut params = json!({"graph": graph, "at": [search.at.x, search.at.y - NODE_TOP_OFFSET]});
            match package {
                Some(package) => params["package"] = json!(package),
                None => params["document"] = json!(app.session.document_id),
            }

            match wire {
                SearchWire::From((from, output)) => params["connectFrom"] = json!({"node": from.0, "port": output, "instancePort": port}),
                SearchWire::To((to, input)) => params["connectTo"] = json!({"node": to.0, "port": input, "instancePort": port}),
            }

            app.run("graph.instance.add", params);
        }
        (SearchEditor::Function(editor), SearchPick::Function(entry)) => {
            let before = editor.selection.clone();
            let at = [search.at.x - crate::graph::NODE_W * 0.5, search.at.y - NODE_TOP_OFFSET];
            crate::function::library::insert(app, editor, &entry, at);
            let Some(&id) = editor.selection.first().filter(|_| editor.selection != before && editor.selection.len() == 1) else { return };
            match &search.wire {
                Some(SearchWire::From((from, _))) => {
                    let inputs = editor.current(app).and_then(|graph| graph.node(id)).map_or(0, |node| node.inputs.len());
                    if inputs > 0
                        && let Ok(from) = u32::try_from(from.0)
                    {
                        editor.edit(app, FunctionEdit::Connect { from, to: id, input: 0 }, false);
                    }
                }
                Some(SearchWire::To((to, input))) => {
                    if let (Ok(to), Ok(input)) = (u32::try_from(to.0), input.parse()) {
                        editor.edit(app, FunctionEdit::Connect { from: id, to, input }, false);
                    }
                }
                None => {}
            }
            editor.selection = vec![id];
            editor.inspected_node = Some(id);
        }
        _ => {}
    }
}

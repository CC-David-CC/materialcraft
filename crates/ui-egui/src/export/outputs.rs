//! The outputs tree: a check per graph and per output, and each output's exported color space

use std::cell::RefCell;
use std::collections::BTreeSet;

use craft_behavior::{ColumnKey, ColumnWidth, keyed};
use craft_ui::contract::{Bind, CollectionEvent, ColumnSpec, Entry, RowHeight, ToggleColumn};
use craft_ui::list::{ListRow, RowInk, ToggleCell, ToggleState};
use craft_ui::pickers::Select;
use craft_ui::table::Table;
use egui::Ui;
use materialcraft_engine::ColorSpace;
use materialcraft_engine::core::Graph;
use serde_json::{Value, json};

use super::{ExportSettings, output_key};
use crate::{
    i18n::tr,
    toolbar::{dropdown::Arrow, table},
};

/// The rows the list shows before it scrolls
const VISIBLE_ROWS: u16 = 8;
const INCLUDE: ColumnKey = ColumnKey::new("include");
const OUTPUT: ColumnKey = ColumnKey::new("output");
const COLOR: ColumnKey = ColumnKey::new("color");

/// Count only as far as the first page of the batch tree, including each graph and its empty row.
pub(super) fn expanded_rows(graphs: &[Graph]) -> f32 {
    let limit = usize::from(VISIBLE_ROWS);
    let mut count = 0;
    for graph in graphs.iter().filter(|graph| graph.function.is_none()) {
        count += 1 + graph.nodes.iter().filter(|node| node.def == "output").take(limit - count).count().max(1);
        if count >= limit {
            return f32::from(VISIBLE_ROWS);
        }
    }
    count.max(1) as f32
}

/// One output node as the window lists it
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedOutput {
    pub identifier: String,
    pub usage: &'static str,
}

/// `graph`'s output nodes in node order
pub fn listed(graph: &Graph) -> impl Iterator<Item = ListedOutput> {
    graph
        .nodes
        .iter()
        .filter(|node| node.def == "output")
        .map(|node| ListedOutput { identifier: materialcraft_engine::eval::identifier(node), usage: materialcraft_engine::eval::output_usage(node) })
}

impl ExportSettings {
    pub fn includes(&self, graph: &str, identifier: &str) -> bool {
        !self.skipped_outputs.contains(&output_key(graph, identifier))
    }

    /// The chosen color space or the graph usage's default before format-specific encoding.
    pub fn color_space(&self, graph: &str, output: &ListedOutput) -> ColorSpace {
        self.color_spaces.get(&output_key(graph, &output.identifier)).copied().unwrap_or_else(|| ColorSpace::for_usage(output.usage))
    }

    /// Check or uncheck every output of `graph`
    pub fn include_all(&mut self, graph: &Graph, include: bool) {
        let graph_path = graph.sbs_path();
        for output in listed(graph) {
            let key = output_key(&graph_path, &output.identifier);
            if include {
                self.skipped_outputs.remove(&key);
            } else {
                self.skipped_outputs.insert(key);
            }
        }
    }

    /// The `file.export` `outputs` and `colorSpaces` for `graph`; `None` when none of its outputs is checked
    pub fn selection(&self, graph: &Graph) -> Option<(Value, Value)> {
        let graph_path = graph.sbs_path();
        let outputs: Vec<_> = listed(graph).collect();
        let included: Vec<&ListedOutput> = outputs.iter().filter(|output| self.includes(&graph_path, &output.identifier)).collect();
        if included.is_empty() {
            return None;
        }

        let identifiers =
            if included.len() == outputs.len() { Value::Null } else { json!(included.iter().map(|output| &output.identifier).collect::<Vec<_>>()) };
        let color_spaces: serde_json::Map<String, Value> = included
            .iter()
            .filter_map(|output| {
                let space = self.color_spaces.get(&output_key(&graph_path, &output.identifier))?;
                Some((output.identifier.clone(), json!(space.id())))
            })
            .collect();
        Some((identifiers, Value::Object(color_spaces)))
    }
}

/// A row of the outputs table: a graph, one of its outputs, or the note of a graph that has none (indices into the
/// listed graphs and that graph's listed outputs)
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum RowKey {
    Graph(usize),
    Output(usize, usize),
    NoOutputs(usize),
}

/// Draw `graphs` with their outputs as a tree: a graph's check toggles all its outputs, and `closed` holds the paths of
/// the graphs whose outputs are hidden
pub fn table(ui: &mut Ui, settings: &mut ExportSettings, closed: &mut BTreeSet<String>, graphs: &[&Graph]) {
    let outputs: Vec<Vec<ListedOutput>> = graphs.iter().map(|graph| listed(graph).collect()).collect();
    let paths: Vec<String> = graphs.iter().map(|graph| graph.sbs_path()).collect();
    let mut keys = Vec::new();
    for (at, listed) in outputs.iter().enumerate() {
        keys.push(RowKey::Graph(at));
        if closed.contains(&paths[at]) {
            continue;
        }
        if listed.is_empty() {
            keys.push(RowKey::NoOutputs(at));
        } else {
            keys.extend((0..listed.len()).map(|output| RowKey::Output(at, output)));
        }
    }

    let spaces: Vec<Entry<Option<ColorSpace>>> =
        std::iter::once(Entry::new(None, tr("Automatic"))).chain(ColorSpace::ALL.into_iter().map(|space| Entry::new(Some(space), space.label()))).collect();
    let graphite = crate::appearance::is_graphite(&craft_ui::runtime::env::Env::of(ui));
    let output_name = if graphite { tr("Output name") } else { tr("Outputs") };
    let columns = vec![
        ColumnSpec::toggle(INCLUDE, "", ToggleColumn::sweepable()),
        ColumnSpec::new(OUTPUT, output_name, ColumnWidth::fill(1.0)),
        ColumnSpec::new(COLOR, tr("Exported color space"), ColumnWidth::fill(1.0)),
    ];
    let picked: RefCell<Vec<(String, Option<ColorSpace>)>> = RefCell::new(Vec::new());
    let source = keyed(&keys[..], |key: &RowKey| key.clone());
    let shown = &*settings;
    let hidden = &*closed;
    let arrow = Arrow::new(ui);
    let outputs_table =
        if graphite { table::captions(ui, tr("Outputs"), columns).row_height(RowHeight::Tree) } else { Table::<RowKey>::new(tr("Outputs"), columns) };
    let outputs_table = outputs_table.tree(true).max_rows(VISIBLE_ROWS).empty(tr("No graph with outputs"));
    let out = table::show(ui, outputs_table, &source, &mut |key, icx| match key {
        RowKey::Graph(at) => {
            let included = outputs[*at].iter().filter(|output| shown.includes(&paths[*at], &output.identifier)).count();
            let state = match included {
                0 => ToggleState::Off,
                all if all == outputs[*at].len() => ToggleState::On,
                _ => ToggleState::Mixed,
            };
            ListRow::new(graphs[*at].name.clone())
                .cells(icx.cells())
                .state(icx.row.clone())
                .group(!hidden.contains(&paths[*at]))
                .strong(graphite)
                .toggle(ToggleCell::check(INCLUDE, state, "{row}"))
        }
        RowKey::Output(at, output) => {
            let output = &outputs[*at][*output];
            let key = output_key(&paths[*at], &output.identifier);
            let space = shown.color_spaces.get(&key).copied();
            let name = format!("{} {}", output.identifier, tr("color space"));
            let picked = &picked;
            let arrow = &arrow;
            ListRow::new(output.identifier.clone())
                .cells(icx.cells())
                .state(icx.row.clone())
                .depth(1)
                .toggle(ToggleCell::check(INCLUDE, ToggleState::of(shown.includes(&paths[*at], &output.identifier)), "{row}"))
                .cell_field(COLOR, Select::new(name, Bind::given(space), &spaces), move |out| {
                    arrow.paint(&out.response, false);
                    if let Some(space) = out.events.value() {
                        picked.borrow_mut().push((key.clone(), *space));
                    }
                })
        }
        RowKey::NoOutputs(_) => ListRow::new(tr("This graph has no outputs")).cells(icx.cells()).state(icx.row.clone()).depth(1).ink(RowInk::Dimmed),
    });

    for event in out.events {
        match event {
            CollectionEvent::Toggle(edit) => {
                let Some(toggle) = edit.value() else { continue };
                match &toggle.key {
                    RowKey::Graph(at) => settings.include_all(graphs[*at], toggle.on),
                    RowKey::Output(at, output) => {
                        let key = output_key(&paths[*at], &outputs[*at][*output].identifier);
                        if toggle.on {
                            settings.skipped_outputs.remove(&key);
                        } else {
                            settings.skipped_outputs.insert(key);
                        }
                    }
                    RowKey::NoOutputs(_) => {}
                }
            }
            CollectionEvent::Open(change) => {
                if let RowKey::Graph(at) = change.key {
                    if change.open {
                        closed.remove(&paths[at]);
                    } else {
                        closed.insert(paths[at].clone());
                    }
                }
            }
            _ => {}
        }
    }
    for (key, space) in picked.into_inner() {
        match space {
            Some(space) => settings.color_spaces.insert(key, space),
            None => settings.color_spaces.remove(&key),
        };
    }
}

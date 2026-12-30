//! Shared graph interface Properties and their ordered usage assignments.
pub(super) mod metadata_table;
use materialcraft_engine::GraphTarget;

use super::{caption, section};
use crate::{
    MaterialCraftApp, edit_commit,
    i18n::tr,
    toolbar::{dropdown::Arrow, table},
};
use craft_behavior::{ColumnKey, ColumnWidth, IconId};
use craft_ui::buttons::IconButton;
use craft_ui::contract::{Bind, CollectionEvent, ColumnSpec, Entry, Props as _, ReorderRule, SelectMode, Show as _, Sizing};
use craft_ui::display::Icon;
use craft_ui::list::ListRow;
use craft_ui::pickers::{ComboBox, Select};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Env;
use craft_ui::table::Table;
use craft_ui::text::TextField;
use egui::Ui;
use materialcraft_engine::core::{ComponentUsage, Node, NodeId, UsageBinding};
use serde_json::json;
use std::cell::RefCell;

const COMMAND: &str = "graph.node.port_settings";

/// Read the latest rows so a button click also sees a number or text edit committed on focus loss.
fn current(app: &MaterialCraftApp, target: GraphTarget, id: NodeId) -> Vec<UsageBinding> {
    target.get(&app.session).ok().and_then(|graph| graph.node(id).ok()).map(Node::usage_bindings).unwrap_or_default()
}

fn replace(app: &mut MaterialCraftApp, target: GraphTarget, id: NodeId, rows: &[UsageBinding]) {
    edit_commit::run_alone(app, COMMAND, json!({"document":target.document,"graph":target.graph,"id":id.0,"usages":rows}));
}

fn label(text: &str, index: usize) -> String {
    if index == 0 { tr(text).into() } else { format!("{} {}", tr(text), index + 1) }
}

fn name(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, node: &Node, label: &str) {
    caption::variable(ui, label, target == GraphTarget::active(&app.session) && caption::saved_node(app, node.id).is_some_and(|s| s.label != node.label));
    let edits = TextField::new(label.to_owned(), Bind::given(node.label.clone())).sizing(Sizing::FillWidth).show(ui).events;
    let _ = edit_commit::send(app, &edits, "graph.node.rename", |label| json!({"document":target.document,"graph":target.graph,"id":node.id.0,"label":label}));
}

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, node: &Node, warning: Option<&str>) {
    show_at(app, ui, GraphTarget::active(&app.session), node, warning);
}

pub(super) fn show_at(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, node: &Node, warning: Option<&str>) {
    let Some(definition) = materialcraft_engine::nodes::find(&node.def) else { return };
    let original = caption::saved_graph(app).filter(|_| target == GraphTarget::active(&app.session)).cloned();
    let saved = original.as_ref().and_then(|graph| graph.node(node.id).ok());
    let changed = |key: &str| saved.is_some_and(|s| s.params.get(key) != node.params.get(key));
    if node.def != "output" {
        section(ui, "port-specific", tr("Specific parameters"), |ui| {
            if node.def == "input_value" {
                caption::variable(ui, tr("Default value"), changed("default"));
                crate::value_input_editor::default_value(app, ui, target, node);
            } else if let Some(parameter) = definition.param("default") {
                let id = materialcraft_engine::eval::identifier(node);
                let image = target.get(&app.session).ok().and_then(|g| g.input_images.get(&id)).cloned();
                super::graph::input_preview(app, ui, target, &id, image.as_ref(), tr("Path"));
                specific_row(app, ui, target, node, parameter, changed("default"));
            }
        });
    }
    super::node::node_section(app, ui, "output-attributes", tr("Attributes"), warning, |app, ui| attributes(app, ui, target, node, &changed));
    section(ui, "output-integration", tr("Integration attributes"), |ui| integration(app, ui, target, node, &changed));
    section(ui, "output-conditions", tr("Conditions"), |ui| crate::value_input_editor::visibility(app, ui, target, node));
    if matches!(node.def.as_str(), "input_color" | "input_grayscale") {
        crate::value_input_editor::show_at(app, ui, target, node);
    }
    metadata_table::section(app, ui, metadata_table::Owner::Port(target, node.id));
}

pub(super) fn specific_row(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    target: GraphTarget,
    node: &Node,
    parameter: &materialcraft_engine::nodes::ParameterDefinition,
    changed: bool,
) {
    if target == GraphTarget::active(&app.session) {
        super::node::specific_row(app, ui, node, parameter, changed);
        return;
    }
    super::caption::function_parameter(ui);
    let current = node.params.get(parameter.id).unwrap_or(&parameter.default);
    if let Ok(package) = target.package(&app.session)
        && let Some(descriptor) = materialcraft_engine::nodes::ParameterDescriptor::for_node(package, node, parameter.id)
        && descriptor.supports_function
        && ui.push_id((node.id, parameter.id), |ui| super::parameter_control::background(app, ui, target, node, &descriptor, None)).inner
    {
        return;
    }
    super::parameter::param_row_at(app, ui, target, node.id, &node.def, parameter, current, changed, &mut |_| {});
}

fn attributes(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, node: &Node, changed: &impl Fn(&str) -> bool) {
    let Some(definition) = materialcraft_engine::nodes::find(&node.def) else { return };
    for key in ["identifier", "description", "label", "user_data", "group"] {
        if key == "label" {
            // An Explorer output can belong to a different graph than the active canvas.
            let label = if node.def == "output" && target != GraphTarget::active(&app.session) { "Node label" } else { "Label" };
            name(app, ui, target, node, tr(label));
        } else if let Some(param) = definition.param(key) {
            specific_row(app, ui, target, node, param, changed(key));
        }
    }
}

fn integration(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, node: &Node, changed: &impl Fn(&str) -> bool) {
    // Preserve authored image settings when a value source temporarily replaces the output image.
    if node.def == "output"
        && !target.get(&app.session).is_ok_and(|graph| matches!(materialcraft_engine::nodes::output_value_type(graph, node.id), Ok(Some(_))))
        && let Some(definition) = materialcraft_engine::nodes::find(&node.def)
    {
        for key in ["export_format", "mipmaps"] {
            if let Some(param) = definition.param(key) {
                specific_row(app, ui, target, node, param, changed(key));
            }
        }
    }
    let rows = node.usage_bindings();
    caption::function_parameter(ui);
    usages(app, ui, target, node, &rows);
    if node.def == "output" {
        let mut supported = std::collections::BTreeSet::new();
        for usage in &rows {
            let reason = match materialcraft_engine::core::MaterialChannel::from_usage(&usage.name) {
                None => tr("No automatic 3D channel"),
                Some(_) if materialcraft_engine::MaterialSource::component_mask(usage).is_none() => tr("Unsupported preview mask"),
                Some(channel) if !supported.insert(channel) => tr("The first matching 3D usage takes precedence"),
                Some(_) => continue,
            };
            let _ = craft_ui::display::Text::new(format!("{} · {reason}", usage.name)).role(craft_ui::style::TypeRole::Caption).show(ui);
        }
    }
}

const GRIP: ColumnKey = ColumnKey::new("grip");
const MASK: ColumnKey = ColumnKey::new("components");
const USAGE: ColumnKey = ColumnKey::new("usage");
const SPACE: ColumnKey = ColumnKey::new("space");
const REMOVE: ColumnKey = ColumnKey::new("remove");

fn row_keys(stored: &mut Vec<usize>, count: usize) -> Vec<usize> {
    let mut keys = std::mem::take(stored);
    let mut next = keys.iter().max().copied().unwrap_or(0);
    keys.resize_with(count, || {
        next += 1;
        next
    });

    keys
}

/// Apply a table gesture only to the current rows, after any field that just lost focus has committed.
fn reorder<T>(keys: &mut Vec<usize>, rows: &mut Vec<T>, remove: Option<usize>, events: &[CollectionEvent<usize, craft_ui::list::RowEvent>]) -> bool {
    if let Some(i) = remove.filter(|i| *i < rows.len() && *i < keys.len()) {
        keys.remove(i);
        rows.remove(i);
        return true;
    }

    for event in events {
        if let CollectionEvent::Reorder(edit) = event
            && let Some(moved) = edit.value()
            && let Some(from) = keys.iter().position(|k| k == &moved.key)
            && from < rows.len()
            && moved.to < keys.len().min(rows.len())
        {
            let key = keys.remove(from);
            keys.insert(moved.to, key);
            let row = rows.remove(from);
            rows.insert(moved.to, row);
            return true;
        }
    }
    false
}

fn property_table(ui: &Ui, name: &str, columns: Vec<ColumnSpec>) -> Table<'static, usize> {
    table::captions(ui, name, columns).select(SelectMode::Single).natural_height(true).reorder(ReorderRule::new())
}

fn usages(app: &mut MaterialCraftApp, ui: &mut Ui, target: GraphTarget, node: &Node, rows: &[UsageBinding]) {
    let id = node.id;
    let value_port = node.def == "input_value"
        || node.def == "output"
            && target.get(&app.session).is_ok_and(|graph| matches!(materialcraft_engine::nodes::output_value_type(graph, node.id), Ok(Some(_))));
    // Give the Components caption and the Usage value equal room in the Properties dock.
    let (mask_width, usage_width, edge) = if !value_port && crate::appearance::is_graphite(&Env::of(ui)) { (1.2, 1.2, 1.1) } else { (1.0, 1.3, 1.2) };
    let mut columns = vec![
        ColumnSpec::new(GRIP, "", ColumnWidth::Controls(edge)),
        ColumnSpec::new(MASK, tr("Components"), ColumnWidth::fill(mask_width)),
        ColumnSpec::new(USAGE, tr("Usage"), ColumnWidth::fill(usage_width)),
        ColumnSpec::new(SPACE, tr("Color space"), ColumnWidth::fill(1.1)),
        ColumnSpec::new(REMOVE, "", ColumnWidth::Controls(edge)),
    ];
    if value_port {
        columns.remove(3);
        columns.remove(1);
    }
    let mut masks: Vec<_> =
        ["", "RGBA", "RGB", "RG", "R", "G", "B", "A"].into_iter().map(|v| Entry::new(v.to_owned(), if v.is_empty() { tr("Unspecified") } else { v })).collect();
    let mut spaces: Vec<_> = ["", "sRGB", "Linear", "Passthru", "SNorm", "DirectX normal", "OpenGL normal", "linear", "raw"]
        .into_iter()
        .map(|v| Entry::new(v.to_owned(), if v.is_empty() { tr("Unspecified") } else { v }))
        .collect();
    let mut semantics: Vec<_> = ComponentUsage::ALL.iter().map(|v| Entry::new(v.id.to_owned(), tr(v.label))).collect();
    semantics.push(Entry::new("custom".into(), tr("Custom")));
    for row in rows {
        for (entries, raw) in [(&mut masks, &row.components), (&mut spaces, &row.color_space)] {
            if let Some(raw) = raw
                && !entries.iter().any(|entry| entry.value() == Some(raw))
            {
                entries.push(Entry::new(raw.clone(), raw.clone()));
            }
        }
    }

    let mut keys = row_keys(&mut app.node_controls.entry((target, id)).or_default().usage_keys, rows.len());
    let source = craft_behavior::keyed(&keys, |key| *key);
    let edits = RefCell::new(Vec::new());
    let delete = std::cell::Cell::new(None);
    let arrow = Arrow::new(ui);
    let table = property_table(ui, tr("Usages"), columns);
    let result = table::show(ui, table, &source, &mut |key, cx| {
        let arrow = &arrow;
        let index = keys.iter().position(|k| k == key).unwrap_or_default();
        let data = &rows[index];
        let edits = &edits;
        let delete = &delete;
        let item = ListRow::new(format!("{} ({})", data.name, data.components.as_deref().unwrap_or_default()))
            .cells(cx.cells())
            .cell_field(GRIP, Icon::new(crate::viewport_toolbar::grip_icon()), |_| {})
            .cell_field(MASK, Select::new(label("Components", index), Bind::given(data.components.clone().unwrap_or_default()), &masks), move |out| {
                arrow.paint(&out.response, false);
                if !out.events.is_empty() {
                    edits.borrow_mut().push((index, MASK, out.events));
                }
            });
        let usage_label = label(if value_port { "Usage" } else { "Component Usage" }, index);
        let item = if let Some(known) = ComponentUsage::ALL.iter().find(|v| v.id.eq_ignore_ascii_case(&data.name)) {
            item.cell_field(USAGE, Select::new(usage_label, Bind::given(known.id.to_owned()), &semantics), move |out| {
                arrow.paint(&out.response, false);
                if !out.events.is_empty() {
                    edits.borrow_mut().push((index, USAGE, out.events));
                }
            })
        } else {
            item.cell_field(USAGE, ComboBox::new(usage_label, Bind::given(data.name.clone()), &semantics), move |out| {
                arrow.paint(&out.edit.response, true);
                if !out.edit.events.is_empty() {
                    edits.borrow_mut().push((index, USAGE, out.edit.events));
                }
            })
        };
        item.cell_field(SPACE, ComboBox::new(label("Color space", index), Bind::given(data.color_space.clone().unwrap_or_default()), &spaces), move |out| {
            arrow.paint(&out.edit.response, true);
            if !out.edit.events.is_empty() {
                edits.borrow_mut().push((index, SPACE, out.edit.events));
            }
        })
        .cell_field(REMOVE, IconButton::new(IconSpec::svg(IconId::new("mc-close"))).label(label("Remove usage", index)), move |out| {
            if out.clicked() {
                delete.set(Some(index));
            }
        })
    });

    drop(source);
    for (index, field, events) in edits.into_inner() {
        let rows = current(app, target, id);
        if index >= rows.len() {
            continue;
        }
        let _ = edit_commit::send(app, &events, COMMAND, |v| {
            let mut rows = rows.clone();
            let row = &mut rows[index];
            if field == USAGE {
                row.name.clone_from(v);
            } else {
                let value = if field == MASK { &mut row.components } else { &mut row.color_space };
                *value = (!v.is_empty()).then(|| v.clone());
            }
            json!({"document":target.document,"graph":target.graph,"id":id,"usages":rows})
        });
    }
    let mut live = current(app, target, id);
    if reorder(&mut keys, &mut live, delete.get(), &result.events) {
        replace(app, target, id, &live);
    }
    app.node_controls.entry((target, id)).or_default().usage_keys = keys;

    if super::add_action(ui, tr("Add item")) {
        let mut live = current(app, target, id);
        live.push(UsageBinding { name: ComponentUsage::ANY.id.into(), components: (!value_port).then(|| "RGBA".into()), color_space: None });
        replace(app, target, id, &live);
    }
}

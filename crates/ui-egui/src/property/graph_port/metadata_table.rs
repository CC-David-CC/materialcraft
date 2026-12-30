//! Ordered text and resource references on packages, graphs and graph ports.
#[path = "metadata_field_edit.rs"]
mod metadata_field_edit;
mod owner;
#[cfg(test)]
mod tests;

use super::label;
use crate::{MaterialCraftApp, edit_commit, i18n::tr, toolbar::dropdown::Picker as _};
use craft_behavior::{ColumnWidth, IconId, value::EditEvents};
use craft_ui::{
    contract::{Bind, Entry, Gap, Outcome as _, Props as _, Show as _, ShowContainer as _, Sizing},
    display::Text,
    layout_components::Grid,
    pickers::Select,
    runtime::env::Env,
    sections::{HeaderStrength, Section, SectionStack},
    text::TextField,
};
use egui::Ui;
use materialcraft_engine::core::{MetadataEntry, MetadataKind};
use metadata_field_edit::MetadataFieldEdit;
pub(in crate::properties) use owner::Owner;

#[derive(Clone, Default)]
struct TableState {
    keys: Vec<usize>,
    next: usize,
    focus: Option<usize>,
}

pub(in crate::properties) fn section(app: &mut MaterialCraftApp, ui: &mut Ui, owner: Owner) {
    let (id, title) = match owner {
        Owner::Port(..) => ("port-metadata", "Metadata"),
        Owner::Graph(_) => ("graph-metadata", "Graph metadata"),
        Owner::Package(_) => ("package-metadata", "Metadata"),
    };
    let scope = ui.make_persistent_id(("metadata", owner));
    let mut state = ui.data_mut(|data| data.remove_temp::<TableState>(scope)).unwrap_or_default();
    if let Owner::Port(target, node) = owner {
        state.keys = std::mem::take(&mut app.node_controls.entry((target, node)).or_default().metadata_keys);
    }
    let clicked = crate::properties::section::with_add(ui, id, tr(title), tr("Add metadata"), |ui| {
        show(app, ui, owner, &mut state);
    });
    if clicked && let Some(index) = add(app, owner) {
        state.focus = Some(index);
        ui.ctx().request_repaint();
    }
    if let Owner::Port(target, node) = owner {
        app.node_controls.entry((target, node)).or_default().metadata_keys = std::mem::take(&mut state.keys);
    }
    ui.data_mut(|data| data.insert_temp(scope, state));
}

fn focus_key(response: &egui::Response) -> bool {
    use craft_ui::runtime::focus::{self, FocusTarget};
    if !focus::request(&response.ctx, FocusTarget::Id(response.id)) {
        return false;
    }
    response.request_focus();
    true
}

fn metadata_resources(
    package: &materialcraft_engine::core::Package,
    library: &materialcraft_engine::NodeLibrary,
    rows: &[MetadataEntry],
) -> Vec<Entry<(String, String)>> {
    if !rows.iter().any(|row| row.kind == MetadataKind::Url) {
        return Vec::new();
    }

    let mut resources = vec![Entry::new((String::new(), String::new()), tr("None"))];
    resources.extend(package.resources.iter().map(|r| Entry::new((r.sbs_path(), String::new()), r.name.clone())));
    // Every session includes the installed library. Keep the project's own
    // dependencies reachable at the top, even in a short, virtualized picker.
    let mut dependencies: Vec<_> = package.dependencies.iter().filter(|(_, pkg)| !pkg.resources.is_empty()).collect();
    dependencies.sort_by_key(|(path, pkg)| library.packages.get(*path).is_some_and(|entry| std::sync::Arc::ptr_eq(entry, pkg)));
    for (path, dependency) in dependencies {
        resources.extend(dependency.resources.iter().map(|r| Entry::new((r.sbs_path(), path.clone()), format!("{} / {}", dependency.name, r.name))));
    }

    // Keep unresolved selections available until the user replaces them
    for r in rows.iter().filter(|r| r.kind == MetadataKind::Url && !r.value.is_empty()) {
        let key = (r.value.clone(), r.package.clone());
        if !resources.iter().any(|e| e.value() == Some(&key)) {
            resources.push(Entry::new(key, r.value.clone()));
        }
    }

    resources
}

fn show(app: &mut MaterialCraftApp, ui: &mut Ui, owner: Owner, state: &mut TableState) {
    let Some(rows) = owner.entries(app) else { return };
    let Ok(package) = app.session.package(owner.document()) else { return };
    let keys = &mut state.keys;
    // Never recycle the active text editor when the last row is removed and re-added.
    state.next = state.next.max(keys.iter().copied().max().unwrap_or(0));
    keys.resize_with(rows.len(), || {
        state.next += 1;
        state.next
    });
    if rows.is_empty() {
        state.focus = None;
        return;
    }
    let mut delete = None;
    let mut reveal_editor = None;
    let mut edits = Vec::new();
    let kinds = [Entry::new(MetadataKind::String, tr("String")), Entry::new(MetadataKind::Url, tr("Resource URL"))];
    let resources = metadata_resources(package, &app.session.library, rows);

    // A single line in a normal dock truncates both keys to the same prefix.
    // Use a paired label and editor per line until three such pairs fit.
    let columns = [ColumnWidth::Content, ColumnWidth::fill(1.0)];
    let columns = columns.repeat(if ui.available_width() >= 24.0 * Env::of(ui).tokens.size.control.sm { 3 } else { 1 });
    let stack = SectionStack::new(keys).id_salt(("metadata", owner));
    let items = stack.rows();
    let shown = stack
        .show(ui, |ui, _| {
            items.each(ui, |ui, key, slot| {
                let i = keys.iter().position(|k| k == key).unwrap_or_default();
                // SectionStack measures on its own UI stack. Use the entry order in both
                // passes so the divider is included even when the cells wrap onto three lines.
                if i > 0 {
                    crate::properties::caption::parameter_gap(ui);
                }
                let row = &rows[i];
                Section::fixed(format!("{} {}", tr("Entry"), i + 1))
                    .strength(HeaderStrength::Subheading)
                    .in_stack(slot)
                    .controls(|ui, _| {
                        let label = label("Remove metadata", i);
                        if crate::toolbar::option_button(IconId::new("mc-close")).label(label.clone()).tooltip(label).show(ui).clicked() {
                            delete = Some(i);
                        }
                    })
                    .show(ui, |ui, _| {
                        let reveal = state.focus == Some(i);
                        let grid = Grid::of_columns(columns.clone()).fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                            Text::new(tr("Type")).show(ui);
                            let kind =
                                Select::new(label("Metadata type", i), Bind::given(row.kind), &kinds).id_salt("type").sizing(Sizing::FillWidth).show_picker(ui);
                            Text::new(tr("Key")).show(ui);
                            let key = TextField::new(label("Metadata key", i), Bind::given(row.key.clone())).id_salt("key").sizing(Sizing::FillWidth).show(ui);
                            if state.focus == Some(i) && !craft_ui::runtime::measure::active(ui.ctx()) && focus_key(&key.response) {
                                state.focus = None;
                            }
                            Text::new(tr("Value")).show(ui);
                            let value = match row.kind {
                                MetadataKind::String => {
                                    let output = TextField::new(label("Metadata value", i), Bind::given(row.value.clone()))
                                        .id_salt("text")
                                        .sizing(Sizing::FillWidth)
                                        .show(ui);
                                    MetadataFieldEdit::Text(output.events)
                                }
                                MetadataKind::Url => {
                                    let output = Select::new(label("Metadata resource", i), Bind::given((row.value.clone(), row.package.clone())), &resources)
                                        .id_salt("resource")
                                        .sizing(Sizing::FillWidth)
                                        .show_picker(ui);
                                    MetadataFieldEdit::Resource(output.events)
                                }
                            };
                            if craft_ui::runtime::measure::effect(ui.ctx(), "Metadata row edits") {
                                if !key.events.is_empty() {
                                    edits.push((i, MetadataFieldEdit::Key(key.events)));
                                }
                                edits.push((i, value));
                                // A committed type switch supersedes a value editor losing focus.
                                if !kind.events.is_empty() {
                                    edits.push((i, MetadataFieldEdit::Type(kind.events)));
                                }
                            }
                        });
                        if reveal && state.focus.is_none() {
                            // Only the enclosing inspector owns the scrollbar. In a
                            // narrow dock it needs the whole grid, not just the key.
                            reveal_editor = Some(grid.output.response().clone());
                        }
                    })
                    .output
            });
        })
        .output;

    if reveal_editor.is_some() {
        app.property_reveal = reveal_editor;
    }
    for (i, field) in edits {
        match field {
            MetadataFieldEdit::Key(events) => edit_metadata(app, owner, i, &events, |row, key| row.key.clone_from(key)),
            MetadataFieldEdit::Text(events) => edit_metadata(app, owner, i, &events, |row, text| row.value.clone_from(text)),
            MetadataFieldEdit::Resource(events) => edit_metadata(app, owner, i, &events, |row, (path, package)| {
                row.value.clone_from(path);
                row.package.clone_from(package);
            }),
            MetadataFieldEdit::Type(events) => edit_metadata(app, owner, i, &events, |row, kind| {
                if row.kind != *kind {
                    row.kind = *kind;
                    row.value.clear();
                    row.package.clear();
                }
            }),
        }
    }
    // A blur may have committed a key edit above. Apply structural changes to that version.
    let mut live = owner.entries(app).unwrap_or_default().to_vec();
    if let Some(i) = delete.filter(|&i| i < live.len() && i < keys.len()) {
        live.remove(i);
        if edit_commit::run_alone(app, owner.command(), owner.params(&live)).is_some() {
            keys.remove(i);
            state.focus = (!live.is_empty()).then(|| i.min(live.len() - 1));
        }
    } else if let Some(moved) = shown.moves.iter().find_map(|edit| edit.value())
        && let Some(from) = keys.iter().position(|key| *key == moved.key)
        && from < live.len()
        && moved.to < live.len().min(keys.len())
    {
        let entry = live.remove(from);
        live.insert(moved.to, entry);
        if edit_commit::run_alone(app, owner.command(), owner.params(&live)).is_some() {
            let key = keys.remove(from);
            keys.insert(moved.to, key);
        }
    }
}

fn add(app: &mut MaterialCraftApp, owner: Owner) -> Option<usize> {
    let rows = owner.entries(app)?;
    let index = rows.len();
    let occupied: std::collections::BTreeSet<_> = rows.iter().map(|entry| entry.key.as_str()).collect();
    let key = (1..=rows.len() + 1).map(|n| format!("metadata_{n}")).find(|k| !occupied.contains(k.as_str())).unwrap_or_default();
    let mut entries = rows.to_vec();
    entries.push(MetadataEntry { key, kind: MetadataKind::String, value: String::new(), package: String::new() });
    edit_commit::run_alone(app, owner.command(), owner.params(&entries))?;
    Some(index)
}

fn edit_metadata<T>(app: &mut MaterialCraftApp, owner: Owner, index: usize, events: &EditEvents<T>, change: impl Fn(&mut MetadataEntry, &T)) {
    if events.is_empty() {
        return;
    }
    let Some(rows) = owner.entries(app).filter(|rows| index < rows.len()).map(<[_]>::to_vec) else { return };
    let _ = edit_commit::send(app, events, owner.command(), |value| {
        let mut updated = rows.clone();
        change(&mut updated[index], value);
        owner.params(&updated)
    });
}

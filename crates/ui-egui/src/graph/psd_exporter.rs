//! Tools > Export layered PSD...: a panel that lists node images of the open graph as the layers of a PSD file, in
//! folders, and writes the file with `file.exportPsd`.

use craft_behavior::{IconId, Selection, keyed};
use craft_ui::buttons::IconButton;
use craft_ui::contract::{Bind, Gap, PopupKind, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::display::{Shade, Spinner, Text};
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::list::{List, ListRow};
use craft_ui::menu::MenuItem;
use craft_ui::patterns::form_dialogs::{BrowseLook, PathRow};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Env;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::style::TypeRole;
use egui::Ui;
use materialcraft_engine::core::Node;
use serde_json::{Value, json};

use super::{psd_entry::PsdEntry, psd_export_action::PsdExportAction, psd_layer::PsdLayer};
use crate::MaterialCraftApp;
use crate::i18n::tr;
use crate::native_dialogs::GraphRef;

/// A layer or folder's identity for the lifetime of the panel
type RowKey = u64;

/// The panel: the file to write, the list's entries, the selected row, and the package, graph and graph path whose
/// nodes the layers are (node ids are per graph, and a removed graph's index passes to the next one).
pub(crate) struct PsdExporter {
    file: String,
    entries: Vec<PsdEntry>,
    selected: Selection<RowKey>,
    next_row_key: RowKey,
    graph: GraphRef,
}

impl PsdExporter {
    fn next_row_key(&mut self) -> RowKey {
        let key = self.next_row_key;
        self.next_row_key = key.wrapping_add(1);
        key
    }
}

/// Opens the panel for the open graph; it keeps its layers while it stays on that graph.
pub(crate) fn open(app: &mut MaterialCraftApp) {
    let graph = GraphRef::active(app);
    if app.graph.psd_export.as_ref().is_none_or(|panel| panel.graph != graph) {
        app.graph.psd_export = Some(PsdExporter { file: String::new(), entries: Vec::new(), selected: Selection::default(), next_row_key: 0, graph });
    }
}

/// History can restore the node allocator, so the old layer IDs no longer establish identity.
pub(crate) fn after_history(app: &mut MaterialCraftApp, command: &str, parameters: &Value) {
    if !matches!(command, "edit.undo" | "edit.redo") {
        return;
    }

    let document = parameters.get("document").and_then(Value::as_u64).unwrap_or(app.session.document_id);
    if let Some(panel) = &mut app.graph.psd_export
        && panel.graph.document() == document
    {
        panel.entries.clear();
        panel.selected = Selection::default();
    }
}

/// The file the Browse button's save dialog picked.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn picked_file(app: &mut MaterialCraftApp, path: String) {
    if let Some(panel) = &mut app.graph.psd_export {
        panel.file = path;
    }
}

/// Draws the panel while it is open on the open graph; another graph closes it.
pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let Some(mut panel) = app.graph.psd_export.take() else { return };
    if panel.graph != GraphRef::active(app) {
        return;
    }

    let mut open = true;

    // The panel's export, or another, runs on a worker: Export waits for it
    #[cfg(not(target_arch = "wasm32"))]
    let busy = app.material_export.busy();
    #[cfg(target_arch = "wasm32")]
    let busy = false;

    // The list owns its scroll. The path, layer tools and Export stay in place as it grows
    let env = Env::of(ui);
    let tokens = &env.tokens;
    let size = egui::vec2(tokens.size.dialog.wrap, 12.0 * (tokens.size.control.md + tokens.space.gap.row));
    let ready = !busy && !cfg!(target_arch = "wasm32") && !panel.file.trim().is_empty() && layer_count(&panel.entries) > 0;
    let button = FooterButton::new(tr("Export"), DialogRole::Accept).enabled(ready).stays_open(true);
    let dialog = Dialog::new(tr("PSD Exporter"))
        .id_salt("psd-export")
        .modeless()
        .resizable(true)
        .default_body_size(size)
        .overlay(|overlay| overlay.body_scroll(false))
        .opened(Bind::bound(&mut open));
    let mut requested = false;
    let dialog = crate::appearance::dialog::actions::with_buttons(ui, dialog, [button], |bar| {
        let bar = bar.close_on_enter(false).on_pick(|_, _| requested = true);
        if !busy {
            return bar;
        }

        bar.footer(|ui, _| {
            Spinner::new().show(ui);
            Text::new(tr("Exporting...")).shade(Shade::Muted).show(ui);
        })
    });
    let shown = dialog.show(ui, |ui, _| {
        if !crate::appearance::is_graphite(&env) {
            return body(ui, &mut panel);
        }

        let content = crate::appearance::dialog::body().fill().show(ui, |ui, _| body(ui, &mut panel));
        crate::appearance::dialog::footer_rule(ui, content.output.rect);
        content.inner.flatten()
    });
    let action = shown.inner.flatten().or_else(|| (requested && ready && !panel.file.trim().is_empty()).then_some(PsdExportAction::Export));
    match action {
        Some(PsdExportAction::AddGroup) => {
            let name = format!("{} {}", tr("Group"), panel.entries.iter().filter(|entry| matches!(entry, PsdEntry::Group { .. })).count() + 1);
            let row_key = panel.next_row_key();
            panel.entries.insert(0, PsdEntry::Group { row_key, name, layers: Vec::new() });
            panel.selected = Selection::single(row_key);
        }
        Some(PsdExportAction::AddSelection) => add_selection(app, &mut panel),
        Some(PsdExportAction::RemoveSelection) => remove_selected(&mut panel),
        Some(PsdExportAction::RemoveAll) => {
            panel.entries.clear();
            panel.selected = Selection::default();
        }
        Some(PsdExportAction::Browse) => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let name = app.session.graph().map(|graph| graph.name.clone()).unwrap_or_default();
                let request = craft_host::PickRequest::save("psd").title(tr("Export Layered PSD")).file_name(format!("{name}.psd")).filter(tr("PSD"), &["psd"]);
                let target = GraphRef::active(app);
                crate::native_dialogs::ask(app, request, crate::native_dialogs::Then::PsdFile(target));
            }
        }
        Some(PsdExportAction::Export) => export(app, &panel),
        None => {}
    }

    if open {
        app.graph.psd_export = Some(panel);
    }
}

/// The file row, layer tools and layer list above the dialog footer.
fn body(ui: &mut Ui, panel: &mut PsdExporter) -> Option<PsdExportAction> {
    let mut action = None;
    Field::new(tr("File")).show(ui, |ui, _| {
        if PathRow::new(tr("File"), Bind::bound(&mut panel.file)).browse_look(BrowseLook::Icon).show(ui).browse {
            action = Some(PsdExportAction::Browse);
        }
    });

    let tools = Row::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
        Text::new(tr("Layers")).role(TypeRole::BodyStrong).show(ui);
        let group = tr("Add group");
        if IconButton::new(IconSpec::svg(IconId::new("folder"))).label(group).tooltip(group).show(ui).clicked() {
            action = Some(PsdExportAction::AddGroup);
        }

        let add = tr("Add layer");
        let button = IconButton::new(IconSpec::svg(IconId::new("plus"))).label(add).tooltip(add).popup(PopupKind::Menu).show(ui);
        crate::toolbar::dropdown::show(ui, add, &button.response, |ui| {
            if MenuItem::new(tr("Add layers from graph selection")).show(ui).ran {
                action = Some(PsdExportAction::AddSelection);
            }
        });
        let remove = tr("Remove");
        let button = IconButton::new(IconSpec::svg(IconId::new("trash"))).label(remove).tooltip(remove).popup(PopupKind::Menu).show(ui);
        crate::toolbar::dropdown::show(ui, remove, &button.response, |ui| {
            if MenuItem::new(tr("Remove selection")).enabled(!panel.selected.items.is_empty()).show(ui).ran {
                action = Some(PsdExportAction::RemoveSelection);
            }

            if MenuItem::new(tr("Remove all layers")).enabled(!panel.entries.is_empty()).show(ui).ran {
                action = Some(PsdExportAction::RemoveAll);
            }
        });
    });

    crate::appearance::dialog::section_rule(ui, tools.output.rect);
    let rows = rows(&panel.entries);
    let source = keyed(&rows, |row: &(RowKey, &str, usize, bool)| row.0);
    let _ = List::new(tr("Layers"))
        .select(SelectMode::Single)
        .keyboard_lead(Bind::given(panel.selected.lead))
        .selection(Bind::bound(&mut panel.selected))
        .show_items(ui, &source, &mut |_, item| {
            let (_, name, depth, group) = rows[item.at];
            let row = ListRow::new(name.to_owned()).depth(depth);
            if group { row.icon(IconSpec::svg(IconId::new("folder"))) } else { row }
        });

    action
}

/// The list's rows, top first, with their stable key, name, depth and folder flag
fn rows(entries: &[PsdEntry]) -> Vec<(RowKey, &str, usize, bool)> {
    let mut rows = Vec::new();
    for entry in entries {
        match entry {
            PsdEntry::Layer(layer) => rows.push((layer.row_key, layer.name.as_str(), 0, false)),
            PsdEntry::Group { row_key, name, layers } => {
                rows.push((*row_key, name.as_str(), 0, true));
                rows.extend(layers.iter().map(|layer| (layer.row_key, layer.name.as_str(), 1, false)));
            }
        }
    }
    rows
}

fn layer_count(entries: &[PsdEntry]) -> usize {
    entries
        .iter()
        .map(|entry| match entry {
            PsdEntry::Layer(_) => 1,
            PsdEntry::Group { layers, .. } => layers.len(),
        })
        .sum()
}

/// Adds the selected nodes as layers on top: into the selected folder (or the folder of the selected layer), else
/// at the top of the list.
fn add_selection(app: &MaterialCraftApp, panel: &mut PsdExporter) {
    let Ok(graph) = app.session.graph() else { return };
    let layers: Vec<PsdLayer> = app
        .session
        .selection
        .iter()
        .filter_map(|id| graph.node(*id).ok())
        .map(|node| PsdLayer { row_key: panel.next_row_key(), node: node.id, name: layer_name(node) })
        .collect();

    let selected_folder = panel.selected.items.first().and_then(|selected| {
        panel.entries.iter_mut().find_map(|entry| match entry {
            PsdEntry::Group { row_key, layers, .. } if row_key == selected || layers.iter().any(|layer| layer.row_key == *selected) => Some(layers),
            _ => None,
        })
    });
    if let Some(inside) = selected_folder {
        let below = std::mem::replace(inside, layers);
        inside.extend(below);
    } else {
        let below = std::mem::take(&mut panel.entries);
        panel.entries = layers.into_iter().map(PsdEntry::Layer).chain(below).collect();
        panel.selected = Selection::default();
    }
}

/// A layer's name: the node's label, else the graph it instances, else its definition's name.
fn layer_name(node: &Node) -> String {
    if !node.label.is_empty() {
        return node.label.clone();
    }

    if let Some(instance) = &node.instance {
        return if instance.label.is_empty() { instance.graph.clone() } else { instance.label.clone() };
    }

    materialcraft_engine::nodes::find(&node.def).map_or_else(|| node.def.clone(), |definition| tr(definition.label).to_string())
}

fn remove_selected(panel: &mut PsdExporter) {
    let selected = std::mem::take(&mut panel.selected);
    panel.entries.retain_mut(|entry| match entry {
        PsdEntry::Layer(layer) => !selected.contains(&layer.row_key),
        PsdEntry::Group { row_key, layers, .. } => {
            layers.retain(|layer| !selected.contains(&layer.row_key));
            !selected.contains(row_key)
        }
    });
}

/// Writes the file with `file.exportPsd` off the UI thread: the layers' nodes are computed at full size on a copy of
/// the session, and the finished export reports in a toast and the Console.
fn export(app: &mut MaterialCraftApp, panel: &PsdExporter) {
    // As the Export window: the file may lie outside the folders an agent may write to
    if app.agent_driven() {
        app.toast(tr("An AI agent can't export from this window: it writes outside the agent folders"), true);
        return;
    }

    let layer = |layer: &PsdLayer| json!({"node": layer.node.0, "name": layer.name});
    let layers: Vec<Value> = panel
        .entries
        .iter()
        .map(|entry| match entry {
            PsdEntry::Layer(item) => layer(item),
            PsdEntry::Group { name, layers, .. } => json!({"group": name, "layers": layers.iter().map(layer).collect::<Vec<_>>()}),
        })
        .collect();
    #[cfg(not(target_arch = "wasm32"))]
    if crate::export::export_psd(app, json!({"path": panel.file.trim(), "layers": layers})) {
        app.toast(tr("Exporting the layered PSD"), false);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = layers;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_undo_invalidates_layers(control: bool) {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let original = app.run("graph.node.add", json!({"def": "uniform", "label": "Original"})).unwrap()["id"].clone();
        open(&mut app);
        let mut panel = app.graph.psd_export.take().unwrap();
        add_selection(&app, &mut panel);
        assert_eq!(layer_count(&panel.entries), 1);
        app.graph.psd_export = Some(panel);

        if control {
            let reply = crate::control::handle(&mut app, &egui::Context::default(), "command.run", &json!({"id":"edit.undo"}));
            assert!(reply.get("result").is_some(), "{reply}");
        } else {
            app.run("edit.undo", json!({})).unwrap();
        }
        let replacement = app.run("graph.node.add", json!({"def": "blur", "label": "Replacement"})).unwrap()["id"].clone();
        assert_eq!(original, replacement);

        open(&mut app);
        assert_eq!(layer_count(&app.graph.psd_export.as_ref().unwrap().entries), 0);
    }

    #[test]
    fn undo_through_the_editor_cannot_reuse_a_layer_reference() {
        check_undo_invalidates_layers(false);
    }

    #[test]
    fn undo_through_automation_cannot_reuse_a_layer_reference() {
        check_undo_invalidates_layers(true);
    }

    #[test]
    fn history_in_another_document_keeps_the_layer_list() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let background = app.session.document_id;
        app.run("graph.node.add", json!({"def": "uniform"})).unwrap();
        app.run("file.newPackage", json!({"name": "Layers"})).unwrap();
        app.run("graph.node.add", json!({"def": "uniform"})).unwrap();
        open(&mut app);
        let mut panel = app.graph.psd_export.take().unwrap();
        add_selection(&app, &mut panel);
        panel.file = "layers.psd".into();
        app.graph.psd_export = Some(panel);

        app.run("edit.undo", json!({"document": background})).unwrap();
        app.run("edit.redo", json!({"document": background})).unwrap();

        let panel = app.graph.psd_export.as_ref().unwrap();
        assert_eq!(layer_count(&panel.entries), 1);
        assert_eq!(panel.file, "layers.psd");
    }

    #[test]
    fn adding_a_group_selects_the_same_row_seen_by_layer_actions() {
        use egui::accesskit::Role;
        use egui_kittest::{
            Harness,
            kittest::{By, NodeT, Queryable},
        };

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.run("graph.node.add", json!({"def": "uniform", "label": "First layer"})).unwrap();
        open(&mut app);
        let mut panel = app.graph.psd_export.take().unwrap();
        add_selection(&app, &mut panel);
        app.run("graph.node.add", json!({"def": "uniform", "label": "Second layer"})).unwrap();
        add_selection(&app, &mut panel);
        app.graph.psd_export = Some(panel);

        let mut harness = Harness::builder()
            .with_size(egui::vec2(900.0, 700.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            })
            .build_ui_state(|ui, app| show(app, ui), app);
        harness.run_steps(3);
        harness.get(By::new().role(Role::TreeItem).label("First layer")).click();
        harness.run_steps(3);
        assert_eq!(harness.get(By::new().role(Role::TreeItem).label("First layer")).accesskit_node().is_selected(), Some(true));
        let footer = harness.get(By::new().role(Role::Button).label("Export")).rect();

        harness.get(By::new().role(Role::Button).label("Add group")).click();
        harness.run_steps(3);

        let layers = harness.get(By::new().role(Role::List).label("Layers")).rect();
        assert!(layers.bottom() <= footer.top(), "the list should leave room for the footer");
        assert_eq!(harness.get(By::new().role(Role::Button).label("Export")).rect(), footer, "adding a row moved Export");
        assert_eq!(harness.get(By::new().role(Role::TreeItem).label("Group 1")).accesskit_node().is_selected(), Some(true));
        harness.get(By::new().role(Role::Button).label("Remove")).click();
        harness.run_steps(3);
        harness.get_by_label("Remove selection").click();
        harness.run_steps(3);
        assert!(harness.query(By::new().role(Role::TreeItem).label("Group 1")).is_none());
        assert_eq!(layer_count(&harness.state().graph.psd_export.as_ref().unwrap().entries), 2);
    }

    #[test]
    fn a_replaced_package_cannot_inherit_layers_or_the_destination() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let id = app.session.graph_mut().unwrap().add_node("blur", [0.0; 2]);
        app.session.selection.push(id);
        open(&mut app);
        let mut panel = app.graph.psd_export.take().unwrap();
        add_selection(&app, &mut panel);
        assert_eq!(layer_count(&panel.entries), 1);
        panel.file = "original.psd".into();
        app.graph.psd_export = Some(panel);

        let mut replacement = materialcraft_engine::new_session();
        assert_eq!(replacement.graph_mut().unwrap().add_node("uniform", [0.0; 2]), id);
        materialcraft_engine::file_cmds::replace_package(&mut app.session, replacement.pkg, None);
        open(&mut app);

        let panel = app.graph.psd_export.unwrap();
        assert!(panel.entries.is_empty());
        assert!(panel.file.is_empty());
    }
}

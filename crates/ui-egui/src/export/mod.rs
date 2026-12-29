//! Export graph outputs, bake MaterialX textures, or publish a procedural MCMAT.

mod export_format;
#[cfg(not(target_arch = "wasm32"))]
mod export_jobs;
mod export_settings;
#[cfg(test)]
mod export_tests;
mod material_export_settings;
mod material_tab;
mod outputs;
mod texture_depth;
#[cfg(not(target_arch = "wasm32"))]
mod worker_start;

pub use export_format::ExportFormat;
pub use export_settings::{BatchExportSettings, ExportSettings, ExportTab, output_key};
pub use material_export_settings::MaterialExportSettings;
pub use texture_depth::TextureDepth;

use crate::toolbar::dropdown::Picker as _;
use std::borrow::Cow;
use std::collections::BTreeSet;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use crate::app_icons::link_toggle;
use craft_behavior::{SelectionChange, keyed};
use craft_ui::buttons::Button;
use craft_ui::contract::{
    Bind, CollectionEvent, Entry, Gap, InspectorLabelColumn, LabelScheme, Props as _, RowAlign, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
    clicked, overlay::OverlayFit,
};
use craft_ui::dialog::Dialog;
use craft_ui::display::{Elide, Shade, Text};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::{Row, Stack};
#[cfg(not(target_arch = "wasm32"))]
use craft_ui::patterns::form_dialogs::{BrowseLook, PathRow};
use craft_ui::pickers::{ComboBox, Select};
use craft_ui::runtime::env::{Env, with_values};
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::style::TypeRole;
use craft_ui::tabs::{Tab, TabKind, TabStrip};
use egui::Ui;
use materialcraft_engine::core::Graph;
use serde_json::{Value, json};

use crate::MaterialCraftApp;
use crate::i18n::tr;

/// Output sizes the size lists offer; 0 keeps the graph's size
const SIZES: [u32; 7] = [0, 256, 512, 1024, 2048, 4096, 8192];

/// File name patterns the Pattern menu offers
const PATTERNS: [&str; 3] = ["$(graph)_$(identifier)", "$(identifier)", "$(graph)_$(usage)"];

/// The footer buttons by the index they are given to the dialog
const EXPORT_BUTTON: usize = 0;
const SAVE_BUTTON: usize = 1;

/// Share of the two-column dialog body kept for field labels across all four tabs.
const LABEL_SHARE: f32 = 0.22;

/// Batch shows the most rows: all material outputs, image options and one size pair.
/// Use the expanded tree even while a branch is closed, so only the table's contents move.
fn body_height(env: &Env, graphs: &[Graph]) -> f32 {
    let tokens = &env.tokens;
    let (size, gap) = (&tokens.size, &tokens.space.gap);
    let field = size.row.item.max(size.control.md);
    let tab_strip = size.control.md;
    let fields = if cfg!(target_arch = "wasm32") { 4.0 } else { 5.0 };
    let options = fields * field + (fields - 1.0) * gap.item;
    let outputs = size.button + gap.row + size.control.md + outputs::expanded_rows(graphs) * size.row.tree;
    tab_strip + options + outputs + field + 3.0 * gap.item
}

/// Open the Export window on `tab`
pub(crate) fn open(app: &mut MaterialCraftApp, tab: ExportTab) {
    let mut draft = app.ui.export.clone();
    draft.material.root = app.session.graph().ok().filter(|g| g.function.is_none()).map(Graph::sbs_path).unwrap_or_default();
    draft.material.document = app.session.has_package().then_some(app.session.document_id);
    app.ui.export_draft = Some(draft);
    app.ui.export_tab = tab;
    app.ui.windows.export = true;
}

/// Tools > Reexport outputs: the open graph's outputs again with the saved export settings, or the Export window on
/// its first tab while none are saved.
pub(crate) fn reexport(app: &mut MaterialCraftApp) {
    let settings = app.ui.export.clone();
    let has_destination = !settings.destination.trim().is_empty();
    let saved = settings.saved.unwrap_or(has_destination);
    if !saved || (!cfg!(target_arch = "wasm32") && !has_destination) {
        open(app, ExportTab::FromGraph);
        return;
    }

    // As the window's Export: its destination may lie outside the folders an agent may write to
    if app.agent_driven() {
        app.toast(tr("An AI agent can't export from this window: it writes outside the agent folders"), true);
        return;
    }

    crate::edit_commit::flush_pending_text(app);
    let graph = app.session.graph;
    export_images(app, &settings, &[graph], Value::Null);
}

/// Draw the window on a copy of the saved settings: Save settings and Export keep it, Close drops it
pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let mut open = true;
    let mut draft = app.ui.export_draft.take().unwrap_or_else(|| app.ui.export.clone());
    let export_label = match app.ui.export_tab {
        ExportTab::FromGraph => "Export outputs",
        ExportTab::Batch => "Start export",
        ExportTab::MaterialX => "Export MaterialX",
        ExportTab::Mcmat => "Export",
    };

    // Export and Save settings keep the window open: Export closes it only when the export went through
    let accept = FooterButton::new(tr(export_label), DialogRole::Accept).stays_open(true);
    let cancel = FooterButton::new(tr("Close"), DialogRole::Cancel);
    let save = std::cell::Cell::new(false);
    let env = Env::of(ui);
    let graphite = crate::appearance::is_graphite(&env);
    let width = env.tokens.size.dialog.columns - 2.0 * env.tokens.space.pad.dialog;
    let dialog = Dialog::new(tr("Export outputs")).id_salt("export").opened(Bind::bound(&mut open));
    let dialog = if graphite {
        dialog
            .default_body_size(egui::vec2(width, body_height(&env, &app.session.pkg.graphs)))
            .overlay(|overlay| overlay.fit(OverlayFit::Resizable).fit_saved_layer_size_to_room(true))
            .buttons([accept, cancel])
            .footer(|ui, _| save.set(clicked(&Button::new(tr("Save settings")).show(ui))))
    } else {
        dialog.buttons([accept, FooterButton::new(tr("Save settings"), DialogRole::Other).stays_open(true), cancel])
    };
    let shown = dialog.show(ui, |ui, _| {
        let mut body = |ui: &mut Ui| {
            tabs(ui, &mut app.ui.export_tab);
            let tab = app.ui.export_tab;
            match tab {
                ExportTab::FromGraph => from_graph(app, ui, &mut draft),
                ExportTab::Batch => batch(app, ui, &mut draft),
                ExportTab::MaterialX | ExportTab::Mcmat => material_tab::show(app, ui, &mut draft, tab),
            }
        };
        if !graphite {
            return body(ui);
        }

        let labels = InspectorLabelColumn::at_least(width * LABEL_SHARE);
        with_values(
            ui,
            |values| {
                values.set(labels);
            },
            |ui| Stack::new().fill_width().gap(Gap::Item).labels(LabelScheme::Inspector).show(ui, |ui, _| body(ui)).inner.unwrap_or_default(),
        )
    });

    let mut close = false;
    match shown.output.picked {
        Some(EXPORT_BUTTON) => {
            draft.saved = Some(true);
            app.ui.export = draft.clone();
            close = export(app, &draft);
        }
        _ if save.get() || (!graphite && shown.output.picked == Some(SAVE_BUTTON)) => {
            draft.saved = Some(true);
            app.ui.export = draft.clone();
            app.toast(tr("Export settings saved"), false);
        }
        _ => {}
    }

    let browse = shown.inner.unwrap_or(false) && open && !close;
    let root = draft.material.root.clone();

    // Any close drops the draft: the next opening starts from the saved settings
    if open && !close {
        app.ui.export_draft = Some(draft);
    } else {
        app.ui.windows.export = false;
    }

    // The pick answers into the draft, which is back in the app by now
    #[cfg(not(target_arch = "wasm32"))]
    {
        if browse {
            let tab = app.ui.export_tab;
            match tab {
                ExportTab::FromGraph | ExportTab::Batch => {
                    crate::native_dialogs::ask(app, craft_host::PickRequest::folder("export"), crate::native_dialogs::Then::ExportDestination(tab));
                }
                ExportTab::MaterialX | ExportTab::Mcmat => material_tab::ask_destination(app, tab, &root),
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (browse, root);
}

/// The strip of tabs; a pick makes it the shown tab
fn tabs(ui: &mut Ui, current: &mut ExportTab) {
    let source = keyed(&ExportTab::ALL[..], |tab: &ExportTab| *tab).with_text(|tab| Cow::Borrowed(tr(tab.label())));
    let out = TabStrip::new(tr("Export tabs"))
        .kind(TabKind::Text)
        .shown(*current)
        .natural_height(true)
        .show_items(ui, &source, &mut |tab, _| Tab::new(tr(tab.label())));
    for event in out.response.events {
        if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
            && let Some(chosen) = keys.last()
        {
            *current = *chosen;
        }
    }
}

/// The open graph's outputs; true when Browse was pressed on the destination
fn from_graph(app: &mut MaterialCraftApp, ui: &mut Ui, settings: &mut ExportSettings) -> bool {
    let browse = image_options(app, ui, settings);
    let graph = app.session.graph().ok().filter(|graph| graph.function.is_none());
    outputs_section(ui, settings, &mut app.ui.export_closed, graph.as_slice());

    Row::new().show(ui, |ui, _| {
        crate::toolbar::checkbox::bound(ui, tr("Automatic export when outputs change"), &mut settings.automatic);
        if settings.automatic {
            Text::new(tr("not available yet")).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        }
    });
    browse
}

/// Every Material graph's outputs at one size; true when Browse was pressed on the destination
fn batch(app: &mut MaterialCraftApp, ui: &mut Ui, settings: &mut ExportSettings) -> bool {
    let browse = image_options(app, ui, settings);
    let graphs: Vec<_> = app.session.pkg.graphs.iter().filter(|graph| graph.function.is_none()).collect();
    outputs_section(ui, settings, &mut app.ui.export_closed, &graphs);

    let sizes = size_entries();
    let size = &mut settings.batch;
    let (mut width, mut height, mut linked) = (size.width, size.height, size.linked);
    let graphite = crate::appearance::is_graphite(&Env::of(ui));
    let mut pair = |ui: &mut Ui| {
        let row = if graphite { Row::new().fill_width().gap(Gap::Tight) } else { Row::new() };
        row.show(ui, |ui, _| {
            if !graphite {
                Text::new(format!("{}:", tr("Output Size"))).shade(Shade::Muted).show(ui);
            }
            let dimension = |ui: &mut Ui, label: &'static str, value: &mut u32| {
                let select = Select::new(label, Bind::bound(value), &sizes);
                let _ = if graphite { select.sizing(Sizing::FillWidth) } else { select }.show_picker(ui);
            };
            dimension(ui, tr("Output width"), &mut width);
            let link = link_toggle(tr("Link width and height"), Bind::bound(&mut linked));
            let link = if graphite { link.size(craft_theme::ControlSize::Sm).glyphs(craft_ui::style::GlyphRole::Tool) } else { link };
            let _ = link.show(ui);
            dimension(ui, tr("Output height"), &mut height);
        });
    };
    if graphite {
        Field::new(tr("Output Size")).show(ui, |ui, _| pair(ui));
    } else {
        pair(ui);
    }

    // The graph's own size applies to both sides, and linked sides follow the one that changed
    if width != size.width {
        height = if linked || width == 0 || height == 0 { width } else { height };
    } else if height != size.height {
        width = if linked || width == 0 || height == 0 { height } else { width };
    }
    (size.width, size.height, size.linked) = (width, height, linked);
    browse
}

/// The "Outputs" heading, the outputs table and the All and None buttons
fn outputs_section(ui: &mut Ui, settings: &mut ExportSettings, closed: &mut BTreeSet<String>, graphs: &[&Graph]) {
    let graphite = crate::appearance::is_graphite(&Env::of(ui));
    let heading = |ui: &mut Ui| {
        Text::new(tr("Outputs")).role(TypeRole::BodyStrong).show(ui);
    };
    let actions = |ui: &mut Ui, settings: &mut ExportSettings| {
        let row = if graphite { Row::new().gap(Gap::Item) } else { Row::new() };
        row.show(ui, |ui, _| {
            for (label, include) in [("All", true), ("None", false)] {
                if clicked(&Button::new(tr(label)).show(ui)) {
                    for graph in graphs {
                        settings.include_all(graph, include);
                    }
                }
            }
        });
    };
    if graphite {
        Stack::new().fill_width().gap(Gap::Row).show(ui, |ui, _| {
            Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                heading(ui);
                actions(ui, settings);
            });
            outputs::table(ui, settings, closed, graphs);
        });
    } else {
        heading(ui);
        outputs::table(ui, settings, closed, graphs);
        actions(ui, settings);
    }
}

fn options(ui: &Ui, name: &'static str) -> FieldGroup {
    let group = FieldGroup::new(name);
    if crate::appearance::is_graphite(&Env::of(ui)) { group.gap(Gap::Item) } else { group }
}

/// The entries of the size lists; 0 is the graph's size
fn size_entries() -> Vec<Entry<u32>> {
    SIZES.iter().map(|&size| Entry::new(size, if size == 0 { tr("Graph's size").to_owned() } else { size.to_string() })).collect()
}

/// Destination, format, bit depth, file name pattern and its preview; true when Browse was pressed on the destination
fn image_options(app: &MaterialCraftApp, ui: &mut Ui, settings: &mut ExportSettings) -> bool {
    let preview_graph = if app.ui.export_tab == ExportTab::Batch {
        app.session.pkg.graphs.iter().find(|graph| graph.function.is_none())
    } else {
        app.session.graph().ok().filter(|graph| graph.function.is_none())
    };
    let preview = preview_graph.and_then(|graph| preview_file(settings, graph)).unwrap_or_default();

    let formats: Vec<Entry<String>> =
        ExportFormat::all().filter(|format| format.available).map(|format| Entry::new(format.extension.to_string(), format.title())).collect();
    let depths = [(0, "Output's format"), (8, "8 bits"), (16, "16 bits"), (32, "32 bits float")].map(|(depth, label)| Entry::new(depth, tr(label)));
    let patterns: Vec<Entry<String>> = PATTERNS.iter().map(|pattern| Entry::new((*pattern).to_owned(), *pattern)).collect();

    let browse = std::cell::Cell::new(false);
    let graphite = crate::appearance::is_graphite(&Env::of(ui));
    options(ui, tr("Image options")).show(ui, |ui, _| {
        #[cfg(not(target_arch = "wasm32"))]
        Field::new(tr("Destination")).show(ui, |ui, _| {
            browse.set(PathRow::new(tr("Destination"), Bind::bound(&mut settings.destination)).browse_look(BrowseLook::Icon).show(ui).browse);
        });
        Field::new(tr("Format")).show(ui, |ui, _| {
            let _ = Select::new(tr("Format"), Bind::bound(&mut settings.format), &formats).sizing(Sizing::FillWidth).show_picker(ui);
        });
        Field::new(tr("Bit depth")).show(ui, |ui, _| {
            let _ = Select::new(tr("Bit depth"), Bind::bound(&mut settings.depth), &depths).sizing(Sizing::FillWidth).show_picker(ui);
        });
        Field::new(tr("Pattern")).show(ui, |ui, _| {
            let field = ComboBox::new(tr("Pattern"), Bind::bound(&mut settings.pattern), &patterns);
            let _ = if graphite { field.sizing(Sizing::FillWidth) } else { field }.show_picker(ui);
        });
        Field::new(tr("Preview")).show(ui, |ui, _| {
            let name = Text::new(preview.clone());
            if graphite { name.elide(Elide::Middle) } else { name.italic() }.show(ui);
        });
    });
    if settings.format == "dds" {
        Text::new(tr("DDS uses each output’s format and mipmaps. Bit depth applies to outputs set to Default.")).role(TypeRole::Caption).show(ui);
    }
    browse.get()
}

/// The file name the first checked output of `graph` is written to
fn preview_file(settings: &ExportSettings, graph: &Graph) -> Option<String> {
    let graph_path = graph.sbs_path();
    let output = outputs::listed(graph).find(|output| settings.includes(&graph_path, &output.identifier))?;
    let name = materialcraft_engine::formats::output_name(&settings.pattern, &graph.name, &output.identifier, output.usage);
    Some(format!("{name}.{}", settings.format))
}

/// Export what the current tab describes; true when the window can close
fn export(app: &mut MaterialCraftApp, settings: &ExportSettings) -> bool {
    // The window's destination may be anywhere: an agent exports with outputs_export or material_export into its folders
    if app.agent_driven() {
        app.toast(tr("An AI agent can't export from this window: it writes outside the agent folders"), true);
        return false;
    }
    crate::edit_commit::flush_pending_text(app);
    match app.ui.export_tab {
        ExportTab::MaterialX | ExportTab::Mcmat => publish(app, settings),
        ExportTab::FromGraph => {
            let graph = app.session.graph;
            export_images(app, settings, &[graph], Value::Null)
        }
        ExportTab::Batch => {
            let graphs: Vec<usize> = app.session.pkg.graphs.iter().enumerate().filter(|(_, graph)| graph.function.is_none()).map(|(index, _)| index).collect();
            let size = &settings.batch;
            let size = if size.width == 0 || size.height == 0 { Value::Null } else { json!([size.width, size.height]) };
            export_images(app, settings, &graphs, size)
        }
    }
}

/// Run `file.export` for each of `graphs` with a checked output; true when every export succeeded
fn export_images(app: &mut MaterialCraftApp, settings: &ExportSettings, graphs: &[usize], size: Value) -> bool {
    let format = ExportFormat::find(&settings.format);
    if let Some(format) = format.filter(|format| !format.available) {
        app.toast(crate::i18n::trf("{format} export isn't available yet", &[("format", &format.title())]), true);
        return false;
    }

    if settings.destination.trim().is_empty() && !cfg!(target_arch = "wasm32") {
        app.toast(tr("Choose a folder to export to"), true);
        return false;
    }

    let depth = if settings.depth == 0 { Value::Null } else { json!(settings.depth) };
    let requests: Vec<Value> = graphs
        .iter()
        .filter_map(|&index| {
            let (outputs, color_spaces) = settings.selection(app.session.pkg.graphs.get(index)?)?;
            Some(json!({"dir": settings.destination, "format": settings.format, "pattern": settings.pattern, "depth": depth, "size": size, "graph": index, "outputs": outputs, "colorSpaces": color_spaces}))
        })
        .collect();
    if requests.is_empty() {
        app.toast(tr("Check at least one output to export"), true);
        return false;
    }

    #[cfg(target_arch = "wasm32")]
    {
        for request in &requests {
            crate::web_files::export(app, request);
        }
        true
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if app.material_export.busy() {
            app.toast(tr("An export is running"), true);
            return false;
        }
        app.material_export.submit(&app.session, move |session| {
            let mut count = 0;
            for request in requests {
                match materialcraft_engine::execute(session, "file.export", &request) {
                    Ok(result) => count += result["files"].as_array().map_or(0, Vec::len),
                    Err(error) if count > 0 => {
                        return Err(crate::i18n::trf("Exported {count} files. {error}", &[("count", &count), ("error", &error)]));
                    }
                    Err(error) => return Err(error.to_string()),
                }
            }
            Ok(crate::i18n::trf("Exported {count} files", &[("count", &count)]))
        });
        app.toast(tr("Exporting images"), false);
        true
    }
}

fn publish(app: &mut MaterialCraftApp, settings: &ExportSettings) -> bool {
    let material = &settings.material;

    // Keep the draft tied to its package because graph paths can repeat across documents
    if !app.session.has_package() || material.document != Some(app.session.document_id) {
        app.toast(tr("The export package changed. Reopen the Export window"), true);
        return false;
    }

    let Some((index, graph)) = app.session.pkg.graph_by_name(&material.root) else {
        app.toast(tr("Choose a root graph"), true);
        return false;
    };

    let is_archive = app.ui.export_tab == ExportTab::Mcmat;
    let (command, params) = if is_archive {
        ("file.exportMaterial", json!({"graph":index,"path":material.archive}))
    } else {
        let Some((outputs, color_spaces)) = settings.selection(graph) else {
            app.toast(tr("Check at least one output to export"), true);
            return false;
        };

        let depth = match material.texture_depth {
            TextureDepth::Automatic => None,
            TextureDepth::Eight => Some(8),
            TextureDepth::Sixteen => Some(16),
        };
        (
            "file.export",
            json!({"graph":index,"dir":material.folder,"profile":"materialx","size":material.size,"depth":depth,"outputs":outputs,
            "colorSpaces":color_spaces,"displacementScale":material.displacement_scale,"normalFormat":material.normal_y_down.map(|down| if down { "directx" } else { "opengl" })}),
        )
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        if app.material_export.busy() {
            app.toast(tr("An export is running"), true);
            return false;
        }

        if (if is_archive { &material.archive } else { &material.folder }).trim().is_empty() {
            app.toast(tr("Choose an export destination"), true);
            return false;
        }

        app.material_export.submit(&app.session, move |session| {
            materialcraft_engine::execute(session, command, &params).map(|report| material_export_message(&report)).map_err(|error| error.to_string())
        });
        app.toast(tr("Exporting material"), false);
        true
    }
    #[cfg(target_arch = "wasm32")]
    {
        let name = materialcraft_engine::formats::safe_file_name(&graph.name);
        // The download is handed to the file service, whose answer toasts the outcome
        let result = if command == "file.exportMaterial" {
            materialcraft_engine::material_cmds::material_bytes(&app.session, index).map_err(|e| e.to_string()).map(|bytes| {
                crate::web_files::download(app, &format!("{name}.mcmat"), bytes);
                Value::Null
            })
        } else {
            crate::web_files::export_download(&app.session, &params, format!("{name}_materialx.zip"), true).map(|(file, bytes, report)| {
                crate::web_files::download(app, &file, bytes);
                report
            })
        };
        match result {
            Ok(report) => {
                // The download's own toast reports success; this one only adds the unmapped report
                if report["unmapped"].as_array().is_some_and(|unmapped| !unmapped.is_empty()) {
                    app.toast(material_export_message(&report), false);
                }
                true
            }
            Err(error) => {
                app.toast(error, true);
                false
            }
        }
    }
}

/// The layered PSD panel's export: `file.exportPsd` on a copy of the session, off the UI thread, reported as the
/// image exports are; false when another export still runs.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn export_psd(app: &mut MaterialCraftApp, request: Value) -> bool {
    if app.material_export.busy() {
        app.toast(tr("An export is running"), true);
        return false;
    }

    app.material_export.submit(&app.session, move |session| {
        let done = materialcraft_engine::execute(session, "file.exportPsd", &request).map_err(|error| error.to_string())?;
        let count = done["layers"].as_u64().unwrap_or(0);
        let path = done["path"].as_str().unwrap_or_default().to_string();
        Ok(crate::i18n::trf("Exported a layered PSD with {count} layer(s) to {path}", &[("count", &count), ("path", &path)]))
    });
    true
}

/// Report each export that finished since the last pass
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn poll(app: &mut MaterialCraftApp) {
    if !app.material_export.warned && app.material_export.refused.load(Ordering::Relaxed) {
        app.material_export.warned = true;
        app.toast(tr("The export worker could not start. Retrying automatically."), true);
    }

    // A refused worker spawn leaves the export queued with no lane; without this `busy()` refuses every later export
    app.material_export.queue.resume();
    while let Some(done) = app.material_export.queue.try_recv() {
        match done.result {
            Ok(message) => app.toast(message, false),
            Err(error) => {
                if app.material_export.quit_after_export {
                    app.material_export.quit_after_export = false;
                    app.quit_confirmed = false;
                }
                app.toast(error, true);
            }
        }
    }
}

/// One submitted image batch or material publication, including its completion message.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct PublishJobs {
    queue: craft_host::queue::JobQueue<(), Result<String, String>>,
    refused: Arc<AtomicBool>,
    warned: bool,
    pub(crate) quit_after_export: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl PublishJobs {
    /// A queue that runs its jobs on `jobs` and wakes the UI through `wake` when one finishes.
    pub(crate) fn new(jobs: Arc<dyn craft_host::Jobs>, wake: craft_host::Wake) -> Self {
        let options = craft_host::queue::QueueOptions { lanes: 1, name: "materialcraft-publish", ..craft_host::queue::QueueOptions::default() };
        let refused = Arc::new(AtomicBool::new(false));
        let jobs = Arc::new(export_jobs::ExportJobs { host: jobs, refused: refused.clone() });
        Self { queue: craft_host::queue::JobQueue::new(jobs, wake, options), refused, warned: false, quit_after_export: false }
    }

    /// True while a job is queued, running or finished and not yet drained, so a second export is refused.
    pub(crate) fn busy(&self) -> bool {
        let counts = self.queue.counts();
        counts.queued + counts.running + counts.finished > 0
    }

    fn submit(
        &mut self,
        source: &materialcraft_engine::Session,
        job: impl FnOnce(&mut materialcraft_engine::Session) -> Result<String, String> + Send + 'static,
    ) {
        // Only a new export gets a new warning, even if the queue retries every pass
        self.warned = false;
        self.refused.store(false, Ordering::Relaxed);
        let snapshot = source.export_snapshot();
        self.queue.submit((), craft_host::queue::Priority::VISIBLE, move |_| reported(|| job(&mut snapshot())));
    }

    /// True while an export waits for a worker: one the host could not start is started by a later pass.
    pub(crate) fn waiting(&self) -> bool {
        self.queue.counts().queued > 0
    }
}

/// How often a window with an export waiting for a worker asks the queue to start it again.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const RETRY_AFTER: std::time::Duration = std::time::Duration::from_millis(250);

/// The outcome of `job`; a panic in it is an error to toast, as the queue would otherwise file no result and the
/// export would vanish without a word.
#[cfg(not(target_arch = "wasm32"))]
fn reported(job: impl FnOnce() -> Result<String, String>) -> Result<String, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).unwrap_or_else(|_| Err(tr("The export stopped unexpectedly").to_string()))
}

/// Keep native and browser exports explicit about omitted shader connections.
fn material_export_message(report: &Value) -> String {
    let unmapped = report["unmapped"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>();

    if unmapped.is_empty() { tr("Material exported").to_string() } else { format!("{}: {}", tr("Exported without shader connections"), unmapped.join(", ")) }
}

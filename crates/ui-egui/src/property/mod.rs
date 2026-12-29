mod breadcrumb_properties;
pub(crate) mod caption;
mod expose_parameter_dialog;
mod folder;
mod function_card;
mod graph;
mod graph_attributes;
mod graph_declaration;
mod input;
mod instance;
pub(crate) use input::{button_choices, install_button_choices};
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod navigation_pin_tests;
mod node;
mod node_controls;
pub(crate) use instance::instance_port_visible;
pub(crate) use node_controls::NodeControls;
mod graph_port;
pub(crate) mod output_size;
mod owner_properties;
mod package;
pub(crate) mod parameter;
mod parameter_control;
#[cfg(test)]
mod pending_edit_tests;
mod pinned_properties;
pub(crate) mod portal;
mod resource;
mod section;
mod selection;
mod transform_action;

pub(crate) use breadcrumb_properties::pattern_graph;
pub(crate) use breadcrumb_properties::{BreadcrumbProperties, clear_breadcrumb, clear_stale_breadcrumb, inspect_graph, inspect_owner};
pub(crate) use expose_parameter_dialog::ExposeParameterDialog;
pub(crate) use input::edit_input_value;
pub(crate) use owner_properties::{OwnerProperties, display_value};
pub(crate) use parameter_control::expose;
pub(crate) use pinned_properties::{PinnedProperties, is_pinned, toggle_pin};
pub(crate) use section::{
    action_button, add_action, add_control, enabled_fields, number_events, picker, picker_field, plain_page, remove_action, section, section_closed,
    show_slider, slider_events, slider_underline, with_choice_style, with_controls,
};

use crate::{MaterialCraftApp, graph::editor_target::EditorTarget, i18n::tr};
use craft_ui::contract::{LabelScheme, Props as _, Show as _, ShowContainer as _};
use craft_ui::runtime::env::with_env;
use craft_ui::sections::Panel;
use craft_ui::style::TrackFill;
use craft_ui::text::NumberLook;
use egui::Ui;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Keep the inspector lock and the selected navigation marker independent.
pub(crate) fn refresh_pin(app: &mut MaterialCraftApp, command: &str) {
    pinned_properties::refresh_pin(app, command);
    crate::annotation::refresh_pin_selection(app, command);
}

/// The canvas and selection an explicit inspection remains attached to.
pub(crate) fn panel_context(app: &MaterialCraftApp) -> u64 {
    let mut hasher = DefaultHasher::new();
    let session = &app.session;
    (session.document_id, session.graph, &session.selection, app.graph.inspected_node, &app.inspected_folder, &app.inspected_resource).hash(&mut hasher);
    format!("{:?} {:?} {:?}", app.inspected_graph, app.inspected_package, session.annotation_selection).hash(&mut hasher);
    app.function_editor.as_ref().map(|editor| (editor.node, &editor.target)).hash(&mut hasher);
    app.pattern_editor.as_ref().map(|editor| editor.node).hash(&mut hasher);
    app.function_editor.as_ref().map(|editor| (&editor.selection, editor.inspected_node)).hash(&mut hasher);
    app.pattern_editor.as_ref().map(|editor| (&editor.selection, editor.inspected_node)).hash(&mut hasher);
    hasher.finish()
}

/// The panel title: "<node> - Properties" or "<graph> - Properties"
pub fn title(app: &MaterialCraftApp) -> String {
    if let Some(label) = app.pinned_properties.as_ref().and_then(|pinned| pinned.label(app)) {
        return format!("{label} - {}", tr("Properties"));
    }

    if let Some(title) = crate::view3d::properties::title(app) {
        return title;
    }

    if let Some((_, path)) = &app.inspected_folder {
        return format!("{} - {}", path.rsplit('/').next().unwrap_or(path), tr("Properties"));
    }

    if let Some((_, name)) = &app.inspected_resource {
        return format!("{name} - {}", tr("Properties"));
    }

    if let Some(document) = app.inspected_package
        && let Ok(package) = app.session.package(document)
    {
        return format!("{} - {}", package.name, tr("Properties"));
    }

    if let Some(target) = app.inspected_graph
        && let Ok(graph) = target.get(&app.session)
    {
        if let Some(owner) = breadcrumb_properties::owner(app)
            && let Some(label) = owner.label(graph)
        {
            return format!("{label} - {}", tr("Properties"));
        }

        return format!("{} - {}", graph.name, tr("Properties"));
    }

    match EditorTarget::resolve(app) {
        EditorTarget::Pattern if !EditorTarget::annotation_active(app) => return crate::pattern::properties::title(app),
        EditorTarget::Function if !EditorTarget::annotation_active(app) => {
            return crate::function::properties::title(app).unwrap_or_else(|| {
                let owner = app
                    .function_editor
                    .as_ref()
                    .and_then(|editor| editor.node)
                    .and_then(|id| app.session.graph().ok()?.node(id).ok())
                    .map(crate::graph::node_label);
                let name = owner
                    .or_else(|| app.session.graph().ok().filter(|graph| graph.function.is_some()).map(|graph| graph.name.clone()))
                    .unwrap_or_else(|| tr("Function Graph").into());
                format!("{name} - {}", tr("Properties"))
            });
        }
        _ => {}
    }

    if let Some(selection) = app.session.annotation_selection.filter(|_| EditorTarget::annotation_active(app)) {
        let name = match selection {
            materialcraft_engine::AnnotationSelection::Frame(_) => tr("Frame"),
            materialcraft_engine::AnnotationSelection::Comment(_) => tr("Comment"),
            materialcraft_engine::AnnotationSelection::Pin(_) => tr("Navigation Pin"),
        };
        return format!("{name} - {}", tr("Properties"));
    }

    let sel = crate::graph::node_selection::inspected(&app.session.selection, app.graph.inspected_node)
        .and_then(|id| app.session.graph().ok()?.node(id).ok().map(crate::graph::node_label));
    let name = sel.or_else(|| app.session.graph().ok().map(|g| g.name.clone())).unwrap_or_default();
    format!("{name} - {}", tr("Properties"))
}

/// The inspector panel's content for the current target. The panel scrolls and shows no header: the dock tab names it.
/// `salt` tells one target's controls from another's.
pub(crate) fn inspect(app: &mut MaterialCraftApp, ui: &mut Ui, salt: impl egui::AsIdSalt, mut body: impl FnMut(&mut MaterialCraftApp, &mut Ui)) {
    let title = title(app);
    let _ =
        Panel::new(title).surface(craft_ui::style::SurfaceKind::Chrome).pad(craft_ui::contract::Pad::None).labels(LabelScheme::Inspector).id_salt(salt).show(
            ui,
            |ui, panel| {
                body(app, ui);
                if let Some(editor) = app.property_reveal.take() {
                    panel.reveal_widget(&editor);
                }
            },
        );
}

/// Inspectors without section headers still use the same field insets as expanded sections.
pub(crate) fn inspect_fields(app: &mut MaterialCraftApp, ui: &mut Ui, salt: impl egui::AsIdSalt, mut body: impl FnMut(&mut MaterialCraftApp, &mut Ui)) {
    inspect(app, ui, salt, |app, ui| plain_page(ui, |ui| body(app, ui)));
}

/// The Properties panel. Its values read as plain end-aligned text beside their sliders, boxed only while edited, as
/// production's were.
pub fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let graphite = crate::appearance::is_graphite(&craft_ui::runtime::env::Env::of(ui));
    with_env(
        ui,
        |scope| {
            scope.values.set(NumberLook::Plain);
            if graphite {
                scope.values.set(TrackFill::Accent);
            }
        },
        |ui| {
            let themes = crate::appearance::inspector_themes(ui, &app.ui.prefs);
            section::themed(ui, themes, |ui| shown(app, ui));
        },
    );
}

fn shown(app: &mut MaterialCraftApp, ui: &mut Ui) {
    if let Some(pinned) = app.pinned_properties.clone() {
        pinned.show(app, ui);
        return;
    }

    if crate::view3d::properties::show(app, ui) {
        return;
    }

    if let Some((document, path)) = app.inspected_folder.clone() {
        inspect(app, ui, (document, path.clone()), |app, ui| folder::show(app, ui, document, &path));
        return;
    }

    if let Some((document, name)) = app.inspected_resource.clone() {
        resource::show(app, ui, document, &name);
        return;
    }

    if let Some(document) = app.inspected_package {
        if app.session.package(document).is_ok() {
            inspect(app, ui, (document, "package"), |app, ui| package::show(app, ui, document));
            return;
        }

        app.inspected_package = None;
    }

    if let Some(target) = app.inspected_graph {
        if target.get(&app.session).is_ok() {
            if let Some(owner) = breadcrumb_properties::owner(app).cloned() {
                owner.show(app, ui, target);
                return;
            }

            inspect(app, ui, target, |app, ui| graph::show(app, ui, target));
            return;
        }

        app.inspected_graph = None;
    }

    match EditorTarget::resolve(app) {
        EditorTarget::Pattern if !EditorTarget::annotation_active(app) => {
            crate::pattern::properties::show(app, ui);
            return;
        }

        EditorTarget::Function if !EditorTarget::annotation_active(app) => {
            if !crate::function::properties::show(app, ui) {
                let on_graph = app.function_editor.as_ref().is_some_and(|editor| matches!(editor.target, crate::function::FunctionTarget::Graph));
                let snapshot = app.session.graph().ok().cloned();
                let target = app.function_editor.as_ref().and_then(|editor| editor.command_target());
                let salt = (app.session.graph, "function-fallback");
                inspect(app, ui, salt, |app, ui| {
                    if on_graph {
                        let target = materialcraft_engine::GraphTarget::active(&app.session);
                        graph::show(app, ui, target);
                    } else if let (Some(document), Some(target)) = (&snapshot, &target)
                        && target.in_graph(document).is_ok()
                    {
                        crate::function::properties::body(app, ui, materialcraft_engine::GraphTarget::active(&app.session), document, target);
                    } else {
                        plain_page(ui, |ui| {
                            let _ = craft_ui::display::Text::new(tr("Select a node")).show(ui);
                        });
                    }
                });
            }
            return;
        }

        _ => {}
    }

    if let Some(selection) = app.session.annotation_selection.filter(|_| EditorTarget::annotation_active(app)) {
        // Pin ids are local to a document, graph and embedded canvas.
        let salt = (materialcraft_engine::GraphTarget::active(&app.session), app.session.annotation_target.clone(), format!("{selection:?}"));
        inspect(app, ui, salt, |app, ui| crate::annotation::show(app, ui, selection));
        return;
    }

    if let Some(id) = crate::graph::node_selection::inspected(&app.session.selection, app.graph.inspected_node)
        && app.session.graph().is_ok_and(|graph| graph.node(id).is_ok())
    {
        if app.session.selection.len() > 1
            && let Ok(snapshot) = app.session.graph().cloned()
            && let Ok(node) = snapshot.node(id)
        {
            let target = materialcraft_engine::GraphTarget::active(&app.session);
            let salt = (target, id, app.session.selection.clone());
            inspect(app, ui, salt, |app, ui| {
                selection::show(app, ui, &snapshot, node);
                node::show(app, ui, node);
            });
            return;
        }
        let result = app.session.cooked.nodes.get(&id);
        let view = NodeInspector {
            document: app.session.document_id,
            graph: app.session.graph,
            node: id.0,
            edit: app.session.revision(),
            library: app.session.library_generation(),
            modified: app.session.modified,
            ready: crate::cook::preview_ready(app),
            cooked: result.map(|result| (result.key, result.error.clone())),
            linked_size: app.node_controls.get(&(materialcraft_engine::GraphTarget::active(&app.session), id)).and_then(|state| state.linked),
            language: app.ui.prefs.language.clone(),
            live_edit: (app.hooks.parameter_menu.is_some() || app.pending_text.is_some()).then(|| ui.ctx().cumulative_pass_nr()),
            app,
        };
        // A slider gesture changes the document on every move. Keep the last
        // measurements for this inspector while drawing the new values. Craft
        // remeasures in a discard pass when a dependent row changes size.
        let layout = egui::Id::unique((view.document, view.graph, view.node, view.library, &view.language));
        craft_ui::contract::MemoView::new("node-properties", view, draw_node).layout_version(layout.value()).show(ui);
    } else {
        let view = GraphInspector {
            document: app.session.document_id,
            path: app.session.path.clone(),
            graph: app.session.graph,
            edit: app.session.revision(),
            modified: app.session.modified,
            preview: app.session.view2d.node.map(|id| id.0),
            environment: (app.session.environment.time_seconds.to_bits(), app.session.environment.uv_tile, app.session.environment.normal_format),
            preset: app.preset_name.clone(),
            language: app.ui.prefs.language.clone(),
            live_edit: app.pending_text.is_some().then(|| ui.ctx().cumulative_pass_nr()),
            app,
        };
        let layout = egui::Id::unique((view.document, view.graph, &view.language));
        craft_ui::contract::MemoView::new("graph-properties", view, draw_graph).layout_version(layout.value()).show(ui);
    }
}

/// Only the active graph's ordinary inspector is replayed. Pinned and breadcrumb
/// targets can change independently of the active document's revision.
#[derive(craft_ui::contract::MemoProps)]
struct GraphInspector<'a> {
    document: u64,
    path: Option<String>,
    graph: usize,
    edit: u64,
    modified: bool,
    preview: Option<u64>,
    environment: (u32, [i32; 2], i32),
    preset: String,
    language: String,
    live_edit: Option<u64>,
    #[memo_props(covered_by = "edit", reason = "the graph and resources follow the session revision, the saved path and other inputs are keyed separately")]
    app: &'a mut MaterialCraftApp,
}

fn draw_graph(view: &mut GraphInspector<'_>, ui: &mut Ui) {
    let target = materialcraft_engine::GraphTarget::active(&view.app.session);
    inspect(view.app, ui, (target.graph, None::<materialcraft_engine::core::NodeId>), |app, ui| graph::show(app, ui, target));
}

/// The material node inspector reads the edited package, its saved state and the node's published cook.
/// The shared view also tracks input, focus, overlays, command state, style and accessibility.
#[derive(craft_ui::contract::MemoProps)]
struct NodeInspector<'a> {
    document: u64,
    graph: usize,
    node: u64,
    edit: u64,
    library: u64,
    modified: bool,
    ready: bool,
    cooked: Option<(u64, Option<String>)>,
    linked_size: Option<bool>,
    language: String,
    /// Scripted menu requests and pending text must visit their owning control on each pass.
    live_edit: Option<u64>,
    #[memo_props(covered_by = "edit", reason = "package edits, the displayed cook and inspector state are keyed above")]
    app: &'a mut MaterialCraftApp,
}

fn draw_node(view: &mut NodeInspector<'_>, ui: &mut Ui) {
    let id = materialcraft_engine::core::NodeId(view.node);
    if let Ok(snapshot) = view.app.session.graph().cloned()
        && let Ok(node) = snapshot.node(id)
    {
        inspect(view.app, ui, (view.graph, Some(id)), |app, ui| node::show(app, ui, node));
    }
}

/// A Properties field fills the row and its trailing action takes its measured width.
pub(super) const FIELD_AND_ACTION: &[craft_behavior::ColumnWidth] = &[craft_behavior::ColumnWidth::fill(1.0), craft_behavior::ColumnWidth::Content];

/// Reserve the themed dial width beside the sliders and let the grid stack on narrow panels.
pub(crate) fn dial_and_sliders(ui: &egui::Ui) -> craft_ui::layout_components::Grid {
    use craft_behavior::{ColumnWidth, Proposal};
    use craft_ui::{
        contract::{Bind, Show as _},
        value_drag::AngleDial,
    };
    let side = AngleDial::new(Bind::given(0.0)).measure_in(ui, Proposal::Ideal).x;
    let track = craft_ui::runtime::env::Env::of(ui).tokens.size.length.track;
    craft_ui::layout_components::Grid::of_columns(vec![ColumnWidth::Fixed(side), ColumnWidth::fill_at_least(1.0, track)])
}

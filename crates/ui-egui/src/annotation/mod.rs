mod annotation_item;
mod comment_properties;
mod frame_properties;
mod pin_properties;

use self::annotation_item::{AnnotationItem, item};
use crate::MaterialCraftApp;
use crate::i18n::tr;
use craft_behavior::canvas::CanvasView;
use craft_ui::{
    buttons::Button,
    contract::{Bind, Show as _, ShowContainer as _},
    text::NumberField,
};
use egui::Ui;
use materialcraft_engine::{AnnotationSelection, AnnotationTarget, GraphTarget, core::Graph};
pub(crate) use pin_properties::refresh_pin_selection;
use serde_json::{Value, json};

pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, selection: AnnotationSelection) {
    show_at(app, ui, GraphTarget::active(&app.session), &app.session.annotation_target.clone(), selection);
}

pub(crate) fn label_at(graph: &Graph, canvas: &AnnotationTarget, selection: AnnotationSelection) -> Option<&'static str> {
    Some(match item(graph, canvas, selection)? {
        AnnotationItem::Frame(_) => crate::i18n::tr("Frame"),
        AnnotationItem::Comment(_) => crate::i18n::tr("Comment"),
        AnnotationItem::Pin(_) => crate::i18n::tr("Navigation Pin"),
    })
}

pub(crate) fn show_at(app: &mut MaterialCraftApp, ui: &mut Ui, graph: GraphTarget, canvas: &AnnotationTarget, selection: AnnotationSelection) {
    let active = graph == GraphTarget::active(&app.session) && canvas == &app.graph.annotation_target;
    let Some(item) = graph.get(&app.session).ok().and_then(|g| item(g, canvas, selection)) else { return };
    if !active {
        let key = ui.make_persistent_id(("annotation-edit", graph, canvas, format!("{selection:?}")));
        let mut editing = ui.data(|data| data.get_temp::<bool>(key)).unwrap_or(false);
        let label = if editing { tr("Stop editing pinned annotation") } else { tr("Edit pinned annotation") };
        if Button::new(label).show(ui).clicked() {
            editing = !editing;
            ui.data_mut(|data| data.insert_temp(key, editing));
        }
        if !editing {
            ui.disable();
        }
    }

    match item {
        AnnotationItem::Frame(frame) => {
            let frame = frame.clone();
            let owner = Owner { graph, canvas, id: frame.id, command: "graph.frame.edit" };
            frame_properties::show(app, ui, &frame, owner);
            owner.geometry(app, ui, "rect", &frame.rect, &[f32::MIN, f32::MIN, 10.0, 10.0]);
        }
        AnnotationItem::Comment(comment) => {
            let comment = comment.clone();
            let owner = Owner { graph, canvas, id: comment.id, command: "graph.comment.edit" };
            comment_properties::show(app, ui, &comment, owner);
            owner.geometry(app, ui, "at", &comment.pos, &[f32::MIN; 2]);
            owner.geometry(app, ui, "size", &comment.size, &[40.0, 24.0]);
        }
        AnnotationItem::Pin(pin) => {
            let pin = pin.clone();
            let owner = Owner { graph, canvas, id: pin.id, command: "graph.pin.edit" };
            pin_properties::show(app, ui, owner, &pin);
            owner.geometry(app, ui, "at", &pin.pos, &[f32::MIN; 2]);
        }
    }
}

#[derive(Clone, Copy)]
struct Owner<'a> {
    graph: GraphTarget,
    canvas: &'a AnnotationTarget,
    id: u64,
    command: &'static str,
}

impl Owner<'_> {
    fn send<T>(self, app: &mut MaterialCraftApp, ui: &Ui, events: &craft_behavior::value::EditEvents<T>, patch: impl Fn(&T) -> Value) {
        if !ui.is_enabled() {
            return;
        }
        let _ = crate::edit_commit::send(app, events, self.command, |value| {
            let mut params = patch(value);
            params["document"] = json!(self.graph.document);
            params["graph"] = json!(self.graph.graph);
            params["canvas"] = json!(self.canvas);
            params["id"] = json!(self.id);
            params
        });
    }

    fn geometry(self, app: &mut MaterialCraftApp, ui: &mut Ui, key: &str, values: &[f32], minima: &[f32]) {
        let labels = ["Position X", "Position Y", "Width", "Height"];
        let title = match key {
            "at" => "Position",
            "size" => "Size",
            _ => "Frame rectangle",
        };
        crate::properties::section(ui, &format!("annotation-{key}"), tr(title), |ui| {
            for (index, (&value, &minimum)) in values.iter().zip(minima).enumerate() {
                let label = tr(labels[if key == "size" { index + 2 } else { index }]);
                let _ = crate::properties::caption::field(ui, label).show(ui, |ui, _| {
                    let field =
                        NumberField::named(label, Bind::given(value)).range(f64::from(minimum)..=f64::from(f32::MAX)).scrub_step(1.0).commit_decimals(2);
                    let events = crate::properties::number_events(field.show(ui), ui);
                    self.send(app, ui, &events, |next| {
                        let mut edited = values.to_vec();
                        edited[index] = *next;
                        json!({key:edited})
                    });
                });
            }
        });
    }
}

/// Resolve the destination before an editor is temporarily borrowed for drawing.
pub(crate) fn target(app: &MaterialCraftApp) -> materialcraft_engine::AnnotationTarget {
    use materialcraft_engine::{AnnotationTarget, FunctionGraphTarget};
    if let Some(target) = app.function_editor.as_ref().and_then(|editor| editor.command_target()) {
        return match target {
            FunctionGraphTarget::Graph => AnnotationTarget::Graph,
            target => AnnotationTarget::Function { target },
        };
    }
    if crate::pattern::active(app)
        && let Some(editor) = &app.pattern_editor
    {
        return AnnotationTarget::Pattern { owner: editor.node };
    }
    AnnotationTarget::Graph
}

pub(crate) fn activate(app: &mut MaterialCraftApp, target: materialcraft_engine::AnnotationTarget) {
    if app.graph.annotation_target != target {
        app.session.annotation_selection = None;
        app.graph.pin_description_focus = None;
        // Also closes the search, which adds to the editor it opened over; the canvas calls this every pass, so only a
        // change of editor closes it.
        app.graph.cancel_drag();
    }
    app.graph.annotation_target = target;
}

/// Sets the active editor's live view: the Function or FX-Map editor's own, else the material graph's saved camera.
pub(crate) fn set_camera(app: &mut MaterialCraftApp, view: CanvasView) {
    if let Some(editor) = &mut app.function_editor {
        editor.view = view;
    } else if let Some(editor) = &mut app.pattern_editor {
        editor.view = view;
    } else {
        app.ui.graph_camera = crate::state::GraphCamera::from_view(&view);
    }
}

/// Read the active editor's live view without replacing the parent graph's saved camera.
pub(crate) fn camera(app: &MaterialCraftApp) -> CanvasView {
    if let Some(editor) = &app.function_editor {
        editor.view
    } else if let Some(editor) = &app.pattern_editor {
        editor.view
    } else {
        app.ui.graph_camera.view(app.graph.view)
    }
}

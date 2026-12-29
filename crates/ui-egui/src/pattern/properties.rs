use crate::properties::caption::{caption, saved_graph};
use crate::{MaterialCraftApp, function::FunctionTarget, i18n::tr};
use craft_behavior::IconId;
use craft_ui::buttons::IconButton;
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::primitives::IconSpec;
use egui::Ui;
use materialcraft_engine::core::{FunctionGraph, NodeId, Value};
use std::collections::BTreeMap;

/// The parameters pattern node `id` of the FX-Map node `owner` had as the package was last saved or opened.
fn saved_parameters(saved: &materialcraft_engine::core::Graph, owner: NodeId, id: u32) -> Option<&BTreeMap<String, Value>> {
    let Some(Value::PatternGraph(graph)) = saved.node(owner).ok()?.params.get("pattern") else { return None };
    graph.nodes.iter().find(|node| node.id == id).map(|node| &node.parameters)
}

pub(crate) fn title(app: &MaterialCraftApp) -> String {
    let kind = app.pattern_editor.as_ref().and_then(|editor| {
        let graph = editor.current(app)?;
        let inspected = crate::graph::node_selection::inspected(&editor.selection, editor.inspected_node);
        graph.nodes.iter().find(|node| Some(node.id) == inspected).map(|node| node.kind)
    });
    format!("{} - {}", kind.map_or("FX-Map", |kind| kind.label()), tr("Properties"))
}

pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let Some(editor) = app.pattern_editor.as_ref() else { return };
    let inspected = crate::graph::node_selection::inspected(&editor.selection, editor.inspected_node);
    show_at(app, ui, materialcraft_engine::GraphTarget::active(&app.session), editor.node, inspected);
}

pub(crate) fn show_at(app: &mut MaterialCraftApp, ui: &mut Ui, target: materialcraft_engine::GraphTarget, owner: NodeId, inspected: Option<u32>) {
    let Ok(snapshot) = target.get(&app.session).cloned() else { return };
    let Some(graph) = crate::properties::pattern_graph(&snapshot, owner) else { return };
    let node_data = graph.nodes.iter().find(|node| Some(node.id) == inspected);
    let root = graph.root;
    let mut edits = Vec::new();
    let mut function_target = None;
    let active = target == materialcraft_engine::GraphTarget::active(&app.session);
    let original = saved_graph(app).filter(|_| active).cloned();
    let saved = node_data.and_then(|node| saved_parameters(original.as_ref()?, owner, node.id));

    let salt = (target, owner, node_data.map(|node| node.id));
    crate::properties::inspect_fields(app, ui, salt, |app, ui| {
        let Some(node) = node_data else {
            let name = root
                .and_then(|id| graph.nodes.iter().find(|node| node.id == id))
                .map(|node| format!("{} #{}", tr(node.kind.label()), node.id))
                .unwrap_or_else(|| tr("None").to_owned());
            let _ = craft_ui::display::Text::new(format!("{} · {name}", tr("Root node"))).show(ui);
            let _ = craft_ui::display::Text::new(format!("{} · {}", tr("Pattern nodes"), graph.nodes.len())).show(ui);
            if let Ok(fx) = snapshot.node(owner) {
                crate::image_input_editor::show(app, ui, target, fx);
            }
            let _ = craft_ui::display::Text::new(tr("Select a node to edit its parameters")).show(ui);
            return;
        };

        if root == Some(node.id) {
            let _ = craft_ui::display::Text::new(tr("Root node")).show(ui);
            ui.add_space(craft_ui::runtime::env::Env::of(ui).tokens.space.gap.tight);
        }
        for (slot, child) in node.children.iter().enumerate() {
            let value = child.map(|id| format!("#{id}")).unwrap_or_else(|| tr("Unconnected").to_owned());
            let _ = craft_ui::display::Text::new(format!("{} {slot} · {value}", tr("Child"))).show(ui);
        }

        let Some(definition) = materialcraft_engine::nodes::pattern::definition(node.kind) else { return };

        // Image settings apply only to a pattern that draws an image input
        let pattern = node
            .parameters
            .get("patterntype")
            .or_else(|| definition.params.iter().find(|other| other.id == "patterntype").map(|other| &other.default))
            .and_then(Value::as_i32);

        for (index, parameter) in definition.params.iter().enumerate() {
            if index > 0 {
                crate::properties::caption::parameter_gap(ui);
            }
            let value = node.parameters.get(parameter.id).unwrap_or(&parameter.default);
            let unsaved = saved.as_ref().is_some_and(|saved| saved.get(parameter.id).unwrap_or(&parameter.default) != value);
            let function = matches!(value, Value::Function(_));
            let (mut to_function, mut open, mut reset) = (false, false, false);

            // Keep function and reset actions on the parameter caption line
            let mut actions = |ui: &mut Ui| {
                if function {
                    open |= IconButton::new(IconSpec::svg(IconId::new("fx"))).label(tr("Edit function")).enabled(active).show(ui).clicked();
                    reset |= IconButton::new(IconSpec::svg(IconId::new("undo"))).label(tr("Reset")).show(ui).clicked();
                } else {
                    to_function |= IconButton::new(IconSpec::svg(IconId::new("fx"))).label(tr("Function")).show(ui).clicked();
                }
            };
            let applies = !matches!(parameter.id, "imageindex" | "imagefiltering" | "imagepremul")
                || pattern.is_none_or(materialcraft_engine::nodes::pattern::image_pattern);
            ui.push_id(parameter.id, |ui| {
                if !applies && !function {
                    ui.disable();
                }
                if function {
                    crate::properties::caption::line(ui, |ui| caption(ui, tr(parameter.label), unsaved), &mut actions);
                    let _ = craft_ui::display::Text::new(tr("Function")).tone(craft_theme::variant::Tone::Accent).show(ui);
                } else {
                    super::parameter_value::show(app, ui, (target, owner), node.id, parameter, node.parameters.get(parameter.id), unsaved, &mut actions);
                }
            });
            let function_owner = || FunctionTarget::Pattern { node: node.id, parameter: parameter.id.to_string() };
            if open {
                function_target = Some(function_owner());
            }

            if reset {
                edits.push((materialcraft_engine::PatternEdit::Value { id: node.id, parameter: parameter.id.into(), value: None }, false));
            }

            if to_function {
                let constant =
                    if parameter.id == "opacity" && super::parameter_value::grayscale(app, target, owner) { grayscale_constant(value) } else { value.clone() };
                edits.push((
                    materialcraft_engine::PatternEdit::Value {
                        id: node.id,
                        parameter: parameter.id.into(),
                        value: Some(Value::Function(Box::new(FunctionGraph::constant(constant)))),
                    },
                    false,
                ));
                function_target = active.then(function_owner);
            }
        }
    });
    for (edit, merge) in edits {
        app.run("graph.pattern.edit", serde_json::json!({"document":target.document,"graph":target.graph,"id": owner, "edit": edit, "merge": merge}));
    }

    if let Some(target) = function_target {
        crate::graph::subgraph_navigation::open_function(app, owner, target);
    }
}

fn grayscale_constant(value: &Value) -> Value {
    match value {
        // A grayscale swatch uses mean RGB, but a grayscale expression reads the alpha component
        Value::Float4([r, g, b, _]) | Value::Color([r, g, b, _]) => Value::Float((r + g + b) / 3.0),
        _ => value.clone(),
    }
}

#[cfg(test)]
mod tests {
    use crate::{MaterialCraftApp, UiState};
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{By, NodeT as _, Queryable};
    use materialcraft_engine::core::{FunctionGraph, NodeId, PatternGraph, PatternNodeKind, Value};
    use serde_json::json;

    /// An agent's `graph.select` aimed at the open FX-Map graph selects in its editor, so Properties and `ui.inspect` show
    /// it as they show a click (#449).
    #[test]
    fn an_automation_selection_reaches_the_open_fx_map_editor() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let owner = NodeId(app.run("graph.node.add", json!({"def": "fx_map"})).unwrap()["id"].as_u64().unwrap());
        let graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
        let root = graph.nodes[0].id;
        app.run("graph.pattern.set", json!({"id": owner.0, "pattern": graph})).unwrap();
        app.pattern_editor = Some(crate::pattern::PatternEditor::new(app.session.graph, owner));

        assert!(app.pattern_editor.as_ref().is_some_and(|editor| editor.selection.is_empty()));

        app.run("graph.comment.add", json!({"pattern": owner.0})).unwrap();

        assert!(app.session.annotation_selection.is_some());
        app.run("graph.select", json!({"ids": [root], "pattern": owner.0})).unwrap();

        assert_eq!(app.pattern_editor.as_ref().map(|editor| editor.selection.clone()), Some(vec![root]));
        assert!(app.session.annotation_selection.is_none(), "a selected node replaces the selected annotation");

        app.run("edit.selectNone", json!({"pattern": owner.0})).unwrap();

        assert!(app.pattern_editor.as_ref().is_some_and(|editor| editor.selection.is_empty()));
    }

    /// The Properties panel of an FX-Map's Quadrant, in a panel 320 points wide.
    fn quadrant_harness() -> Harness<'static, MaterialCraftApp> {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let owner = NodeId(app.run("graph.node.add", json!({"def": "fx_map"})).unwrap()["id"].as_u64().unwrap());
        let graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
        let root = graph.nodes[0].id;
        app.run("graph.pattern.set", json!({"id": owner.0, "pattern": graph})).unwrap();
        let mut editor = crate::pattern::PatternEditor::new(app.session.graph, owner);
        editor.selection = vec![root];
        app.pattern_editor = Some(editor);
        let mut harness = Harness::builder()
            .with_size(egui::vec2(320.0, 1400.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
            })
            .build_ui_state(|ui, app: &mut MaterialCraftApp| super::show(app, ui), app);
        harness.run();
        harness
    }

    #[test]
    fn switching_to_a_shape_keeps_an_image_function_editable_and_resettable() {
        let mut harness = quadrant_harness();
        let editor = harness.state().pattern_editor.as_ref().unwrap();
        let (owner, root) = (editor.node, editor.selection[0]);
        let set = |harness: &mut Harness<'_, MaterialCraftApp>, parameter: &str, value: Value| {
            let edit = materialcraft_engine::PatternEdit::Value { id: root, parameter: parameter.into(), value: Some(value) };
            harness.state_mut().run("graph.pattern.edit", json!({"id": owner, "edit": edit})).unwrap();
            harness.run();
        };

        // Configure Image input on an image pattern, then switch to Square
        set(&mut harness, "patterntype", Value::Int(1));
        set(&mut harness, "imageindex", Value::Function(Box::new(FunctionGraph::constant(Value::Int(0)))));
        set(&mut harness, "patterntype", Value::Int(2));

        for action in ["Edit function", "Reset"] {
            let button = harness.get(By::new().role(Role::Button).label(action));

            assert!(!button.accesskit_node().is_disabled(), "{action} remains available");
        }

        harness.get(By::new().role(Role::Button).label("Reset")).click();
        harness.run();
        let image_input = By::new().role(Role::ComboBox).label("Image input");

        assert!(harness.get(image_input).accesskit_node().is_disabled(), "the literal image input is inactive for Square");

        set(&mut harness, "patterntype", Value::Int(1));

        assert!(!harness.get(By::new().role(Role::ComboBox).label("Image input")).accesskit_node().is_disabled());
    }
}

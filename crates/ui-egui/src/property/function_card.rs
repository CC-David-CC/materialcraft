//! The body of a function parameter in the Properties panel: a button to the function graph editor and the function
//! as JSON for copy and paste.

use crate::{MaterialCraftApp, appearance::dialog, i18n::tr};
use craft_behavior::IconId;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Gap, PopupKind, Props as _, RowAlign, Show as _, ShowContainer as _};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::Row;
use craft_ui::popover::Popover;
use craft_ui::primitives::IconSpec;
use craft_ui::style::{TypeRole, Variant};
use craft_ui::text::TextField;
use egui::Ui;
use materialcraft_engine::core::{FunctionGraph, NodeId, Value};
use serde_json::json;

/// The function parameter `param` of `node`: a button opening its function graph editor, the node count, and a
/// separate text editor with Apply and Revert. Text under edit lives in `app.function_json`, one
/// draft per graph, node and parameter, until it is applied or reverted; Apply and Revert act on the shown draft only.
pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui, node: NodeId, param: &str, function: &FunctionGraph) {
    show_at(app, ui, materialcraft_engine::GraphTarget::active(&app.session), node, param, function);
}

pub(super) fn show_at(app: &mut MaterialCraftApp, ui: &mut Ui, target: materialcraft_engine::GraphTarget, node: NodeId, param: &str, function: &FunctionGraph) {
    editor(app, ui, target, node, param, function, None);
}

pub(super) fn editor(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    target: materialcraft_engine::GraphTarget,
    node: NodeId,
    param: &str,
    function: &FunctionGraph,
    driver: Option<bool>,
) {
    let key = (target, node, driver.map_or_else(|| param.to_owned(), |base| format!("driver-{base}-{param}")));
    let title = tr("Edit function as text");
    let editor = ui.scope_id().with(("function-source", &key));
    let mut open = ui.data(|d| d.get_temp::<bool>(editor)).unwrap_or_default();
    let mut anchor = None;
    Row::new().show(ui, |ui, _| {
        if target == materialcraft_engine::GraphTarget::active(&app.session)
            && Button::new(tr("Edit function graph...")).icon(IconId::new("mc-edit-graph")).variant(Variant::PRIMARY).show(ui).clicked()
        {
            crate::graph::subgraph_navigation::open_function(app, node, crate::function::FunctionTarget::Parameter(param.to_string()));
        }
        let button = crate::toolbar::option_button(IconSpec::svg(IconId::new("code"))).label(title).tooltip(title).popup(PopupKind::Dialog).show(ui).response;
        if button.clicked() {
            open = !open;
        }
        anchor = Some(button);
    });
    Text::new(format!("{} {}", function.nodes.len(), tr("function nodes"))).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
    let Some(button) = anchor else { return };
    let popup = Popover::new(tr("Edit Function As Text"), Bind::bound(&mut open)).opened_by(&button);
    let _ = dialog::popover(ui, popup).show(ui, |ui, _| {
        dialog::sections().show(ui, |ui, _| {
            let shown = app.function_json.get(&key).cloned().unwrap_or_else(|| serde_json::to_string_pretty(function).unwrap_or_default());
            let mut text = shown.clone();

            // Scroll longer functions inside the editor so both actions stay visible.
            const EDITOR_LINES: usize = 8;
            TextField::new(tr("Function JSON"), Bind::bound(&mut text)).lines(EDITOR_LINES).max_lines(EDITOR_LINES).mono().show(ui);
            if text != shown {
                app.function_json.insert(key.clone(), text.clone());
            }
            let (mut apply, mut revert) = (false, false);
            Row::new().fill_width().gap(Gap::Section).align(RowAlign::End).show(ui, |ui, _| {
                revert = Button::new(tr("Revert")).show(ui).clicked();
                apply = Button::new(tr("Apply")).variant(Variant::PRIMARY).show(ui).clicked();
            });
            if apply {
                match serde_json::from_str::<FunctionGraph>(&text) {
                    Ok(graph) => {
                        let applied = if let Some(base) = driver {
                            app.run(
                                "graph.node.function",
                                json!({"document":target.document,"graph":target.graph,"id":node,"param":param,"base":base,"function":graph}),
                            )
                        } else {
                            let value = Value::Function(Box::new(graph));
                            app.run("graph.node.param", json!({"document":target.document,"graph":target.graph,"id": node.0, "param": param, "value": value}))
                        };
                        if applied.is_some() {
                            app.function_json.remove(&key);
                        }
                    }
                    Err(error) => app.toast(format!("{}: {error}", tr("Bad function")), true),
                }
            }
            if revert {
                app.function_json.remove(&key);
            }
        });
    });
    ui.data_mut(|d| d.insert_temp(editor, open));
}

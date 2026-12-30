use super::{NodeBadge, NodePalette, NodeType};
use craft_ui::{
    contract::{Props as _, Show as _},
    menu::{Menu, MenuIcons, MenuItem},
    runtime::env::{Env, with_env},
    style::StyleCx,
};
use materialcraft_engine::core::PatternNodeKind;

/// Builds command rows for the supplied node entries in catalog order.
pub(crate) fn rows(
    command: &'static str,
    entries: impl IntoIterator<Item = (&'static str, &'static str, &'static str)>,
    params: impl Fn(&str) -> serde_json::Value,
) -> Vec<craft_menu::Node> {
    let mut rows = Vec::new();
    let mut previous_category = None;
    for (id, label, category) in entries {
        if previous_category.is_some_and(|previous| previous != category) {
            rows.push(craft_menu::Node::Separator);
        }
        previous_category = Some(category);
        rows.push(craft_menu::Node::Item(craft_menu::Item::new(craft_keymap::CommandRef::with_params(command, params(id)), crate::i18n::tr(label))));
    }
    rows
}

pub(super) fn node_type(item: &craft_menu::Item) -> Option<NodeType<'_>> {
    let param = |name: &str| item.command.params.get(name).and_then(serde_json::Value::as_str);
    if let Some(def) = param("def") {
        return Some(NodeType::Material(def));
    }

    if let Some(op) = param("operation") {
        return Some(NodeType::Function(op));
    }

    let name = param("kind")?;
    PatternNodeKind::ALL.into_iter().find(|kind| kind.native_id() == name).map(NodeType::Pattern)
}

/// The same annotation actions are wrapped by each editor with its own placement parameters.
fn annotation_icon(item: &craft_menu::Item) -> Option<craft_behavior::IconId> {
    let id = match item.command.id.as_str() {
        "ui.function.annotate" => item.command.params.get("command")?.as_str()?,
        "ui.pattern.add" => match item.command.params.get("entry")?.as_str()? {
            "item:comment" => "graph.comment.add",
            "item:frame" => "graph.frame.add",
            "item:pin" => "graph.pin.add",
            _ => return None,
        },
        id => id,
    };
    crate::commands::annotation_icon(id)
}

/// Shows node actions with a single themed icon. Each ordinary part of the menu uses the model's renderer.
pub(crate) fn show(ui: &mut egui::Ui, rows: &[craft_menu::Node]) {
    let ctx = ui.ctx().clone();
    let env = Env::of(ui);
    let cx = StyleCx::of_env(&ctx, &env);
    let palette = NodePalette::from_style(&cx);
    let mut ordinary_start = 0;
    for (at, row) in rows.iter().enumerate() {
        match row {
            craft_menu::Node::Submenu { label, children, enabled, .. }
                if children.iter().any(|child| matches!(child, craft_menu::Node::Item(item) if node_type(item).is_some())) =>
            {
                craft_menu::context::rows_with_icons(ui, &rows[ordinary_start..at], annotation_icon);
                Menu::submenu_row_enabled(ui, label.replace('&', "&&"), *enabled, |ui, _| show(ui, children));
            }
            craft_menu::Node::Item(item) if let Some(node) = node_type(item) => {
                craft_menu::context::rows_with_icons(ui, &rows[ordinary_start..at], annotation_icon);
                let badge = NodeBadge::new(node, &palette, &cx);
                let row = MenuItem::command(item.command.clone()).label(item.label.replace('&', "&&")).enabled(item.enabled).id_salt(item.command.key());
                // The node badge is part of its identity, even in a text-only command menu.
                with_env(
                    ui,
                    |scope| {
                        scope.values.set(MenuIcons::Shown);
                    },
                    |ui| row.icon(badge.icon()).show(ui),
                );
            }
            _ => continue,
        }

        ordinary_start = at + 1;
    }
    craft_menu::context::rows_with_icons(ui, &rows[ordinary_start..], annotation_icon);
}

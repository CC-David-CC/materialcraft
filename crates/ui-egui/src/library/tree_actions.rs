//! What the library tree's toolbar and row menu do: add a folder, add a filter, open the editor strip, rename and
//! remove, as the reference's library does.

use craft_behavior::IconId;
use craft_ui::buttons::IconButton;
use craft_ui::contract::{Props as _, Show as _, ShowContainer as _};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::primitives::IconSpec;
use egui::{Response, Ui};
use materialcraft_engine::node_library::CATEGORIES;

use super::{FAVORITES, LibraryUserItems};
use crate::MaterialCraftApp;
use crate::i18n::tr;

/// The id the category tree's `List` is built with, which a rename request names.
pub(super) fn list_id() -> egui::Id {
    egui::Id::NULL.with("materialcraft.library.tree")
}

/// Whether a filter can go under the row `key`: a built-in top category or a user folder. Favorites, the
/// sub-categories and filters hold none, as in the reference.
pub(super) fn can_add_filter(app: &MaterialCraftApp, key: &str) -> bool {
    if key == FAVORITES || key.is_empty() {
        return false;
    }

    match app.ui.library_user.get(key) {
        Some(item) => !item.is_filter(),
        None => !key.contains('/') && CATEGORIES.iter().any(|(top, _)| *top == key),
    }
}

/// The toolbar over the tree: Add folder, Add a new filter (under the selected top category or folder) and Edit item
/// (opens the editor strip for the selected row).
pub(super) fn toolbar_buttons(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let selected = app.ui.library_category.clone();
    let filter_parent = can_add_filter(app, &selected);
    let folder = button(ui, "new_folder", "Add folder", true).clicked();
    let filter = button(ui, "square_plus", "Add a new filter", filter_parent).clicked();
    let edit = button(ui, "pencil", "Edit item", !selected.is_empty()).clicked();

    if folder {
        add_folder(app);
    }

    if filter {
        add_filter(app, &selected);
    }
    if edit {
        app.ui.library_editor = true;
    }
}

/// An icon button named `name`, its name its tooltip.
fn button(ui: &mut Ui, icon: &'static str, name: &'static str, enabled: bool) -> Response {
    let name = tr(name);
    IconButton::new(IconSpec::svg(IconId::new(icon))).label(name).tooltip(name).enabled(enabled).show(ui).response
}

/// Adds a folder at the end of the tree, open and selected, with the editor strip showing it.
pub(super) fn add_folder(app: &mut MaterialCraftApp) {
    if let Some(key) = app.ui.library_user.add_folder(tr("Folder")) {
        app.ui.library_expanded.insert(key.clone());
        select(app, key);
    }
}

/// Adds a filter under `parent`, opens `parent` and selects the filter, with the editor strip showing its rules.
pub(super) fn add_filter(app: &mut MaterialCraftApp, parent: &str) {
    if !can_add_filter(app, parent) {
        return;
    }

    if let Some(key) = app.ui.library_user.add_filter(parent, tr("Filter")) {
        app.ui.library_expanded.insert(parent.to_string());
        select(app, key);
    }
}

/// The passes a new row waits before it is scrolled into view: the editor strip opening with it shortens the tree.
const REVEAL_AFTER: u8 = 2;

/// Selects the tree row `key` and shows it in the editor strip.
fn select(app: &mut MaterialCraftApp, key: String) {
    app.ui.library_reveal = Some((key.clone(), REVEAL_AFTER));
    app.ui.library_category = key;
    app.ui.library_search.clear();
    app.ui.library_editor = true;
}

/// Removes the user folder or filter `key` and what it holds, with no question, as the reference's Remove; the row
/// before it in the tree's display order `order` becomes the selection.
pub(super) fn remove(app: &mut MaterialCraftApp, key: &str, order: &[String]) {
    let before = order.iter().position(|row| row == key).and_then(|at| at.checked_sub(1)).and_then(|at| order.get(at)).cloned();
    if !app.ui.library_user.remove(key) {
        return;
    }

    app.ui.library_expanded.remove(key);

    // Removing a folder can also remove the selected child
    let selected = &app.ui.library_category;
    if LibraryUserItems::is_user(selected) && app.ui.library_user.get(selected).is_none() {
        app.ui.library_category = before.unwrap_or_else(|| FAVORITES.to_string());
    }
}

/// The row menu of the tree row `key`: Add Filter, Edit, Rename and Remove (Del). Rename and Remove act on the user's
/// folders and filters only.
pub(super) fn context_menu(app: &mut MaterialCraftApp, ui: &mut Ui, opener: &Response, key: &str, order: &[String]) {
    let user = LibraryUserItems::is_user(key);
    let filter_parent = can_add_filter(app, key);
    let (mut filter, mut edit, mut rename, mut gone) = (false, false, false, false);

    let shown = Menu::context(tr("Library category"), opener).show(ui, |ui, _| {
        let icon = |name: &'static str| IconSpec::svg(IconId::new(name));
        filter = MenuItem::new(tr("Add Filter")).icon(icon("square_plus")).enabled(filter_parent).show(ui).ran;
        edit = MenuItem::new(tr("Edit")).icon(icon("pencil")).show(ui).ran;
        rename = MenuItem::new(tr("Rename")).enabled(user).show(ui).ran;
        gone = MenuItem::new(tr("Remove")).icon(icon("trash")).shortcut(tr("Del")).enabled(user).show(ui).ran;
    });

    if shown.output.closed.is_some() || filter || edit || rename || gone {
        app.ui.library_tree_menu = None;
    }

    if filter {
        add_filter(app, key);
    }
    if edit {
        app.ui.library_category = key.to_string();
        app.ui.library_editor = true;
    }
    if rename {
        craft_ui::contract::request_rename(ui.ctx(), list_id(), &key.to_string());
    }
    if gone {
        remove(app, key, order);
    }
}

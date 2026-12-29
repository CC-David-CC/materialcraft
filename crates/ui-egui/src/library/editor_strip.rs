//! The strip under the library's panes that shows the selected tree row, as the reference's: its icon, its name and
//! project, a close button, and for a filter one line per rule (kind, field, comparison, value, remove and add). The
//! user's own folders and filters can be edited there; a built-in row reads the same way, greyed.

use crate::toolbar::dropdown::Picker as _;
use craft_ui::buttons::IconButton;
use craft_ui::contract::{Bind, Entry, Gap, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Divider, Icon, Text};
use craft_ui::layout::RowAlign;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::primitives::IconSpec;
use craft_ui::text::TextField;
use egui::Ui;

use super::{FAVORITES, FilterRule, LibraryUserItems, RuleField, RuleMatch, RuleScope};
use crate::MaterialCraftApp;
use crate::i18n::tr;

/// The rules a built-in row reads with: Favorites keeps the starred entries, a sub-category the entries filed under it.
/// A top category shows none, as the reference's.
fn built_in_rules(key: &str) -> Vec<FilterRule> {
    if LibraryUserItems::is_user(key) {
        return Vec::new();
    }

    if key == FAVORITES {
        return vec![FilterRule { scope: RuleScope::Favorites, ..FilterRule::default() }];
    }

    if key.contains('/') {
        return vec![FilterRule { field: RuleField::Category, matching: RuleMatch::Equal, value: key.to_string(), ..FilterRule::default() }];
    }

    Vec::new()
}

/// The strip for the tree row the library has selected.
pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let key = app.ui.library_category.clone();
    let user = LibraryUserItems::is_user(&key);
    if user && app.ui.library_user.get(&key).is_none() {
        return;
    }

    Divider::horizontal().show(ui);
    Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
        Row::new().fill_width().gap(Gap::Tight).align(RowAlign::SpaceBetween).show(ui, |ui, _| {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| heading(app, ui, &key));
            let name = tr("Close editor");
            if IconButton::new(IconSpec::svg(craft_behavior::IconId::new("close"))).label(name).tooltip(name).show(ui).clicked() {
                app.ui.library_editor = false;
            }
        });
        rules(app, ui, &key);
    });
}

/// The row's icon, name and project.
fn heading(app: &mut MaterialCraftApp, ui: &mut Ui, key: &str) {
    let _ = Icon::new(IconSpec::svg(super::tree_icon(app, key))).show(ui);
    match app.ui.library_user.get(key) {
        Some(item) => {
            let folder = !item.is_filter();

            let events = TextField::new(tr("Name"), Bind::given(item.name.clone())).edit_target(key).width_chars(30).show(ui).events;

            if let Some(name) = events.committed() {
                app.ui.library_user.rename(key, name);
            }

            Text::new(tr("Project:")).show(ui);

            // Only folders choose a project because filters inherit it
            let mut project = 0_u8;
            let projects = [Entry::new(0_u8, tr("User project"))];
            let _ = Select::new(tr("Project"), Bind::bound(&mut project), &projects).enabled(folder).show_picker(ui);
        }
        None => {
            let mut name = tr(key.rsplit('/').next().unwrap_or(key)).to_string();
            if key == FAVORITES {
                name = tr("Favorites").to_string();
            }
            let _ = TextField::new(tr("Name"), Bind::bound(&mut name)).width_chars(30).enabled(false).show(ui);
        }
    }
}

/// One line per rule: a user filter's to edit, a built-in row's greyed.
fn rules(app: &mut MaterialCraftApp, ui: &mut Ui, key: &str) {
    let scopes: Vec<Entry<RuleScope>> = RuleScope::ALL.iter().map(|scope| Entry::new(*scope, tr(scope.label()))).collect();
    let fields: Vec<Entry<RuleField>> = RuleField::ALL.iter().map(|field| Entry::new(*field, tr(field.label()))).collect();
    let matches: Vec<Entry<RuleMatch>> = RuleMatch::ALL.iter().map(|matching| Entry::new(*matching, tr(matching.label()))).collect();

    let mut fixed = built_in_rules(key);
    let editable = app.ui.library_user.rules(key).is_some();
    let Some(rules) = (if editable { app.ui.library_user.rules_mut(key) } else { Some(&mut fixed) }) else { return };
    if rules.is_empty() && !editable {
        return;
    }

    let (mut removed, mut added) = (None, None);
    let count = rules.len();
    for (at, rule) in rules.iter_mut().enumerate() {
        Row::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
            let _ = Select::new(tr("Type"), Bind::bound(&mut rule.scope), &scopes).enabled(editable).show_picker(ui);
            let _ = Select::new(tr("Field"), Bind::bound(&mut rule.field), &fields).enabled(editable).show_picker(ui);
            let _ = Select::new(tr("Match"), Bind::bound(&mut rule.matching), &matches).enabled(editable).show_picker(ui);
            let _ = TextField::new(tr("Value"), Bind::bound(&mut rule.value)).edit_target((key, at)).enabled(editable).sizing(Sizing::FillWidth).show(ui);

            if rule.value.chars().count() > FilterRule::MAX_VALUE {
                rule.value = rule.value.chars().take(FilterRule::MAX_VALUE).collect();
            }

            let remove = tr("Remove rule");
            let can_remove = editable && count > 1;
            if IconButton::new(IconSpec::svg(craft_behavior::IconId::new("close"))).label(remove).tooltip(remove).enabled(can_remove).show(ui).clicked() {
                removed = Some(at);
            }

            let add = tr("Add rule");
            let can_add = editable && count < LibraryUserItems::MAX_RULES;
            if IconButton::new(IconSpec::svg(craft_behavior::IconId::new("plus"))).label(add).tooltip(add).enabled(can_add).show(ui).clicked() {
                added = Some(at + 1);
            }
        });
    }

    if let Some(at) = removed.filter(|at| *at < rules.len()) {
        rules.remove(at);
    }
    if let Some(at) = added.filter(|at| *at <= rules.len()) {
        rules.insert(at, FilterRule::default());
    }
}

//! Graph creation. Only the template gallery scrolls. The editing form and
//! actions keep their positions as sections expand or filters change.
mod gallery;

use crate::{MaterialCraftApp, UiState, app_icons::link_toggle, appearance::dialog, i18n::tr, state::TemplateGrouping, toolbar::dropdown::Picker as _};
use craft_ui::{
    buttons::Button,
    contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing},
    dialog::Dialog,
    display::Text,
    pickers::Select,
    runtime::env::Env,
    style::TypeRole,
    text::TextField,
};
use egui::{Rect, Ui, pos2, vec2};
use materialcraft_engine::{
    core::GraphKind,
    samples::{CatalogEntry, Starter, catalog, starter, valid_name},
};
use serde_json::json;

/// An accepted draft is restored if the window is dismissed by any route.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NewGraph {
    kind: GraphKind,
    template: String,
    name: String,
    width: u32,
    height: u32,
    linked: bool,
    package: Option<u64>,
    category: Option<String>,
    source: Option<&'static str>,
    list: bool,
    grouping: Option<TemplateGrouping>,
}

const MIN_SIDE: u32 = 16;
const MAX_SIDE: u32 = 1 << materialcraft_engine::core::MAX_SIZE_LOG2;

impl NewGraph {
    fn draft(ui: &UiState) -> Self {
        Self {
            kind: ui.new_graph_kind,
            template: ui.new_graph_template.clone(),
            name: ui.new_graph_name.clone(),
            width: ui.new_graph_size,
            height: ui.new_graph_height,
            linked: ui.new_graph_linked,
            package: ui.new_graph_package,
            category: ui.new_graph_category.clone(),
            source: ui.new_graph_source,
            list: ui.new_graph_list,
            grouping: ui.new_graph_grouping.and_then(TemplateGrouping::from_key),
        }
    }

    fn store(self, ui: &mut UiState) {
        ui.new_graph_kind = self.kind;
        ui.new_graph_template = self.template;
        ui.new_graph_name = self.name;
        ui.new_graph_size = self.width;
        ui.new_graph_height = self.height;
        ui.new_graph_linked = self.linked;
        ui.new_graph_package = self.package;
        ui.new_graph_category = self.category;
        ui.new_graph_source = self.source;
        ui.new_graph_list = self.list;
        ui.new_graph_grouping = self.grouping.map(TemplateGrouping::key);
    }

    fn visible(&self, card: &CatalogEntry) -> bool {
        self.category.as_deref().is_none_or(|category| category == card.category)
            && self.source.is_none_or(|source| (source == "personal") == card.source.is_some())
    }

    fn choose(&mut self, card: &CatalogEntry) {
        if let Some([w, h]) = card.source.as_ref().and_then(|source| source.size) {
            self.width = w.clamp(MIN_SIDE, MAX_SIDE);
            self.height = h.clamp(MIN_SIDE, MAX_SIDE);
        }
        self.template.clone_from(&card.id);
        self.sync_size(card);
    }

    fn sync_size(&mut self, card: &CatalogEntry) {
        if self.linked
            && let Some([w, h]) = card.aspect
        {
            if w.max(h) > MAX_SIDE / MIN_SIDE {
                self.linked = false;
                return;
            }
            self.width = self.width.clamp(MIN_SIDE * w, MAX_SIDE / h);
            self.height = card.linked_height(self.width);
        }
    }

    fn problem(&self, app: &MaterialCraftApp, cards: &[CatalogEntry]) -> Option<&'static str> {
        if !cards.iter().any(|card| card.id == self.template && self.visible(card)) {
            return Some("Choose a visible template or change the filters to continue");
        }
        if !self.name.trim().is_empty() && !valid_name(&self.name) {
            return Some("Use up to 256 bytes. Avoid path separators, control characters and reserved dot names.");
        }
        if self.package.is_some_and(|id| app.session.package(id).is_err()) {
            return Some("The selected package is closed. Choose another destination.");
        }
        None
    }

    fn create(&self, app: &mut MaterialCraftApp, cards: &[CatalogEntry]) -> bool {
        if let Some(problem) = self.problem(app, cards) {
            app.toast(tr(problem), true);
            return false;
        }

        let mut args = json!({"template":self.template,"document":self.package,"newPackage":self.package.is_none()});
        if !self.name.trim().is_empty() {
            args["name"] = json!(self.name.trim());
        }
        if self.kind == GraphKind::Material {
            args["size"] = json!(self.width);
            args["height"] = json!(self.height);
        }

        if app.run("file.new", args).is_none() {
            return false;
        }

        // Explorer saves the selected package even when another package is active
        app.ui.explorer.selected = Some(crate::explorer::ExplorerTarget::Graph { document: app.session.document_id, index: app.session.graph });
        app.ui.frame_all = true;
        true
    }
}

pub(crate) fn open(app: &mut MaterialCraftApp, kind: GraphKind) {
    if let Some(card) = starter(if kind == GraphKind::Material { "layered" } else { "function" }) {
        open_with(app, card);
    }
}

pub(crate) fn open_with(app: &mut MaterialCraftApp, card: &Starter) {
    let old = NewGraph::draft(&app.ui);
    let mut draft = NewGraph {
        kind: if card.kind == "function" { GraphKind::Function } else { GraphKind::Material },
        name: String::new(),
        template: card.id.into(),
        width: 128,
        height: 128,
        linked: true,
        package: None,
        category: None,
        source: None,
        list: old.list,
        grouping: old.grouping,
    };
    draft.choose(&card.into());
    app.ui.new_graph_before = Some(old);
    draft.store(&mut app.ui);
    app.ui.new_graph_initial_focus = true;
    app.ui.windows.new_graph = true;
}

pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let mut draft = NewGraph::draft(&app.ui);
    let function = draft.kind == GraphKind::Function;
    let mut cards = catalog(&app.session);
    cards.retain(|card| (card.kind == "function") == function);
    if function && let Some(blank) = starter("function") {
        cards.insert(0, blank.into());
    }

    // The gallery needs room for a complete tile beside the form
    const GALLERY_SIZE: egui::Vec2 = egui::Vec2::new(774.0, 671.0);
    const GALLERY_MINIMUM: egui::Vec2 = egui::Vec2::new(480.0, 360.0);
    const FUNCTION_SIZE: egui::Vec2 = egui::Vec2::new(380.0, 286.0);
    const FUNCTION_MINIMUM: egui::Vec2 = egui::Vec2::new(280.0, 278.0);
    const FUNCTION_CHOOSER_SIZE: egui::Vec2 = egui::Vec2::new(380.0, 355.0);
    const FUNCTION_CHOOSER_MINIMUM: egui::Vec2 = egui::Vec2::new(280.0, 340.0);

    let (size, minimum) = if !function {
        // Four large Library tiles beside the form at the default scale
        (GALLERY_SIZE, GALLERY_MINIMUM)
    } else if cards.len() > 1 {
        (FUNCTION_CHOOSER_SIZE, FUNCTION_CHOOSER_MINIMUM)
    } else {
        (FUNCTION_SIZE, FUNCTION_MINIMUM)
    };
    let room = dialog::room(ui);
    let title =
        if function { crate::i18n::dialog_title("New Function Graph", "New function graph") } else { crate::i18n::dialog_title("New Graph", "New graph") };

    let mut open = true;
    let shown = Dialog::new(title)
        .id_salt(("project-creation", function))
        .opened(Bind::bound(&mut open))
        .resizable(true)
        .overlay(|window| window.body_scroll(false).min_size(minimum.min(room)).size(size.min(room)))
        .show(ui, |ui, _| {
            let body = ui.available_rect_before_wrap();

            // Only the placed pass knows where to register interactive surfaces
            if craft_ui::runtime::measure::active(ui.ctx()) || ui.is_sizing_pass() {
                return (false, false);
            }

            let env = Env::of(ui);
            let pane = dialog::pane(&env, body);
            let outer = env.tokens.space.pad.regular;

            // The shell supplies the outer margin so only the split needs an inset
            const WIDE_SPLIT_POINTS: f32 = 580.0;
            const FORM_WIDTH_POINTS: f32 = 285.0;
            const MAX_FORM_SHARE: f32 = 0.42;
            let split = if body.width() < WIDE_SPLIT_POINTS { outer } else { outer + env.tokens.space.pad.dialog };
            let width = FORM_WIDTH_POINTS.min(body.width() * MAX_FORM_SHARE);
            let start = if function { body.left() + outer } else { body.right() - width - split };
            let right = pane.with_min_x(start).with_max_x(body.right() - outer);
            let activated = if function {
                false
            } else {
                let left = dialog::rail(&env, body, right.left() - split, false);
                gallery::show(app, ui, left, &mut draft, &cards)
            };
            let (create, cancel) = form(app, ui, right, &mut draft, &cards);
            (activated || create, cancel)
        });

    let (create, cancel) = shown.inner.unwrap_or_default();
    if !open || cancel {
        open = false;
        if let Some(before) = app.ui.new_graph_before.take() {
            // Cancel discards graph edits but keeps the chosen gallery view
            NewGraph { list: draft.list, grouping: draft.grouping, ..before }.store(&mut app.ui);
        }
    } else {
        if create && draft.create(app, &cards) {
            open = false;
            app.ui.new_graph_before = None;
        }
        draft.store(&mut app.ui);
    }
    app.ui.windows.new_graph = open;
}

fn form(app: &mut MaterialCraftApp, ui: &mut Ui, rect: Rect, draft: &mut NewGraph, cards: &[CatalogEntry]) -> (bool, bool) {
    let tokens = &Env::of(ui).tokens;
    let control = tokens.size.control.sm.max(19.0);
    let rows = if draft.kind == GraphKind::Function && cards.len() == 1 { 3.0 } else { 4.0 };
    let step = 71.0_f32.min(rect.height() / rows).max(2.0 * control + tokens.space.gap.section);
    let slot = |row: usize| Rect::from_min_size(rect.min + vec2(0.0, step * row as f32), vec2(rect.width(), control));
    let field = |row: usize| slot(row).translate(vec2(0.0, control + tokens.space.gap.section));

    Text::new(tr("Graph name")).role(TypeRole::BodyStrong).show_at(ui, slot(0));
    let field_name = TextField::new(tr("Graph name"), Bind::bound(&mut draft.name)).sizing(Sizing::FillWidth).select_on_focus().submits().show_at(ui, field(0));
    if app.ui.new_graph_initial_focus {
        field_name.response.request_focus();
        app.ui.new_graph_initial_focus = false;
    }

    let selected = cards.iter().find(|card| card.id == draft.template);
    let destination = if draft.kind == GraphKind::Material {
        Text::new(tr("Size")).role(TypeRole::BodyStrong).show_at(ui, slot(1));
        dimensions(ui, field(1), draft, selected);
        2
    } else if cards.len() > 1 {
        Text::new(tr("Template")).role(TypeRole::BodyStrong).show_at(ui, slot(1));
        let choices: Vec<_> = cards
            .iter()
            .map(|card| {
                Entry::new(card.id.clone(), if card.source.is_none() { tr("Blank function").to_string() } else { format!("{} · {}", card.label, card.section) })
            })
            .collect();
        let _ = Select::new(tr("Template"), Bind::bound(&mut draft.template), &choices).show_picker_at(ui, field(1));
        2
    } else {
        1
    };

    let mut entries = vec![Entry::new(None, tr("New package"))];
    for (id, package, path, _) in app.session.open_packages() {
        let label = match path {
            Some(path) => format!("{} (#{id}) · {path}", package.name),
            None => format!("{} (#{id})", package.name),
        };
        entries.push(Entry::new(Some(id), label));
    }
    Text::new(tr("Create graph in")).role(TypeRole::BodyStrong).show_at(ui, slot(destination));
    let _ = Select::new(tr("Create graph in"), Bind::bound(&mut draft.package), &entries)
        .placeholder(tr("Choose a package"))
        .show_picker_at(ui, field(destination));
    let issue = draft.problem(app, cards);

    // Keeping the buttons in this column leaves the gallery its full height
    let gap = tokens.space.gap.section;
    let button = vec2(tokens.size.dialog.button.min((rect.width() - gap) / 2.0), tokens.size.dialog.button_height.max(control));
    let cancel = Rect::from_min_size(rect.max - button, button);
    let create = cancel.translate(vec2(-gap - button.x, 0.0));
    if let Some(problem) = issue {
        let start = field(destination).left_bottom() + vec2(0.0, tokens.space.gap.item);
        let bounds = Rect::from_min_max(start, pos2(rect.right(), create.top() - tokens.space.gap.item));
        let message = Text::new(tr(problem)).show_at(ui, Rect::from_min_size(start, vec2(rect.width(), bounds.height().clamp(0.0, step))));
        ui.ctx().accesskit_node_builder(message.id, |node| node.set_live(egui::accesskit::Live::Polite));
    }
    let accept = Button::new(tr("Create")).variant(craft_theme::Variant::PRIMARY).enabled(issue.is_none()).show_at(ui, create);
    let cancel = Button::new(tr("Cancel")).show_at(ui, cancel);
    (accept.clicked() || (field_name.submitted && issue.is_none()), cancel.clicked())
}

fn dimensions(ui: &mut Ui, rect: Rect, draft: &mut NewGraph, card: Option<&CatalogEntry>) {
    let [w, h] = card.and_then(|card| card.aspect).unwrap_or([1, 1]);
    let options = |low: u32, high: u32| {
        (MIN_SIDE.ilog2()..=MAX_SIDE.ilog2())
            .map(|power| 1_u32 << power)
            .filter(|side| (low..=high).contains(side))
            .map(|side| Entry::new(side, format!("{side} px")))
            .collect::<Vec<_>>()
    };
    let heights = if draft.linked { options(MIN_SIDE * h, MAX_SIDE / w) } else { options(MIN_SIDE, MAX_SIDE) };
    let widths = if draft.linked { options(MIN_SIDE * w, MAX_SIDE / h) } else { options(MIN_SIDE, MAX_SIDE) };
    let center = Rect::from_center_size(rect.center(), egui::Vec2::splat(rect.height()));
    let gap = Env::of(ui).tokens.space.gap.item;
    let width = Rect::from_min_max(rect.min, pos2(center.left() - gap, rect.bottom()));
    let height = Rect::from_min_max(pos2(center.right() + gap, rect.top()), rect.max);
    let _ = Select::new(tr("Width"), Bind::bound(&mut draft.width), &widths).show_picker_at(ui, width);
    let label = match [w, h] {
        [1, 1] => tr("Keep the width and height the same"),
        [2, 1] => tr("Keep a 2:1 aspect ratio"),
        _ => tr("Keep the template aspect ratio"),
    };
    let _ = link_toggle(label, Bind::bound(&mut draft.linked)).tooltip(label).show_at(ui, center);
    if let Some(card) = card {
        draft.sync_size(card);
    }
    let before = draft.height;
    let _ = Select::new(tr("Height"), Bind::bound(&mut draft.height), &heights).show_picker_at(ui, height);
    if draft.linked && before != draft.height {
        draft.width = (draft.height * w / h).clamp(MIN_SIDE, MAX_SIDE);
        if let Some(card) = card {
            draft.sync_size(card);
        }
    }
}

//! Classic preferences, with Apply alongside the standard dialog actions.

use std::cell::RefCell;

use craft_behavior::ColumnWidth;
use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, CaptionAlign, Container as _, FormLabelColumn, LabelGap, Pad, Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::dialog::{Dialog, TitleSlot};
use craft_ui::layout_components::{Grid, Stack};
use craft_ui::notices::{Notice, NoticeLayout};
use craft_ui::patterns::preferences::{
    MIN_SIZE, PreferencesDraft, PreferencesLayout, PreferencesModel, PreferencesPage, PreferencesPageOutput, PreferencesState, PreferencesWords,
};
use craft_ui::runtime::env::{Env, ListItemMotion, WordRows, WordsOverride, with_env, with_values};
use craft_ui::runtime::memory::SaveKey;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::style::{StyleCx, SurfaceKind, rgba_color};
use egui::{Rect, Shape, Ui, Vec2, pos2, vec2};

use super::PrefsDraft;
use super::{preferences_page, shortcut_tab::ShortcutTab};
use crate::appearance::dialog;

/// Reserve Classic's own search control in a left-aligned header below the window title.
/// Only the header runs here. The preferences page fills its slot, including focus and suggestions.
fn search_header(ui: &mut Ui, env: &Env) -> Option<TitleSlot> {
    let control = StyleCx::of_env(ui.ctx(), env).control();
    let label = &env.words::<PreferencesWords>().search_label;
    let columns = vec![ColumnWidth::Fixed(control.field + control.gap), ColumnWidth::fill(1.0)];
    let row = Grid::of_columns(columns).label(label.clone()).fill_width().pad(Pad::Regular).show(ui, |ui, cx| {
        with_values(ui, dialog::prompt_style, |ui| {
            Dialog::new(label.clone()).modeless().closable(false).title_room(control.field).header(ui, cx);
            Dialog::title_slot(cx, ui)
        })
    });
    row.inner.flatten()
}

/// Classic insets its list inside the frame. Let the native row fill and focus
/// outline continue through the side padding, up to the divider.
#[derive(Clone, Copy)]
struct PageRail {
    list: Rect,
    pane: Rect,
    height: f32,
}

impl PageRail {
    /// The tabs scroll with the content, but their rules run all the way
    /// from the navigation divider to the inner edge of the window.
    fn tab_rules(self, ui: &Ui, env: &Env, page: Rect, edges: [Option<f32>; 2]) {
        let stroke = env.tokens.stroke.thin;
        let span = if env.direction.is_rtl() { page.left()..=self.pane.left() } else { self.pane.right()..=page.right() };
        let painter = ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(page);
        for y in edges.into_iter().flatten().filter(|y| page.y_range().contains(*y)) {
            let rule = Rect::from_x_y_ranges(span.clone(), y - stroke * 0.5..=y + stroke * 0.5);
            painter.rect_filled(rule, 0, crate::appearance::panel_divider(env));
        }
    }

    fn widen(self, shape: &mut Shape) -> bool {
        match shape {
            Shape::Vec(parts) => {
                let mut widened = false;
                for part in parts {
                    widened |= self.widen(part);
                }
                widened
            }
            Shape::Rect(row) if self.list.contains(row.rect.center()) && row.rect.width() > self.list.width() * 0.5 && row.rect.height() <= self.height => {
                let inset = (row.rect.left() - self.list.left()).max(0.0);
                row.rect = Rect::from_x_y_ranges(self.pane.shrink(inset).x_range(), row.rect.y_range());
                true
            }
            _ => false,
        }
    }

    /// The list still owns its labels, selection, keyboard navigation and scrolling.
    /// Extend only the two exposed margins, without introducing extra tab stops.
    fn margins(self, ui: &mut Ui, env: &Env, background: egui::layers::ShapeIdx, result: &PreferencesPageOutput, state: &mut PreferencesState) {
        if !env.enabled || env.read_only || self.height * result.pages.len() as f32 > self.list.height() {
            return;
        }
        let clip = ui.clip_rect();
        ui.set_clip_rect(self.pane);
        for (index, page) in result.pages.iter().enumerate() {
            let y = self.list.top() + index as f32 * self.height;
            let row = Rect::from_x_y_ranges(self.pane.x_range(), y..=y + self.height);
            let id = ui.scope_id().with(("page-margins", page));
            let left = ui.interact(row.with_max_x(self.list.left()), id.with("left"), egui::Sense::CLICK);
            let right = ui.interact(row.with_min_x(self.list.right()), id.with("right"), egui::Sense::CLICK);
            let hit = left | right;
            if !hit.contains_pointer() {
                continue;
            }
            // The dialog owns a pointer press in its padding, so egui can stop
            // reporting hover there while the primary button is held down.
            let (pressed, clicked) = ui.input(|input| (input.pointer.primary_down(), input.pointer.primary_clicked()));
            if clicked {
                state.pick_page(page);
            }
            if result.page.as_ref() != Some(page) {
                let colors = &env.tokens.color.state;
                let fill = if pressed { colors.pressed } else { colors.hover };
                ui.painter().set(background, Shape::rect_filled(row, 0, rgba_color(fill)));
            }
        }
        ui.set_clip_rect(clip);
    }
}

/// Keep Classic's search results, keyboard focus and scroll tracking. Its category list
/// and groups always paint a Frame surface. Replace just those outlines in this page
/// with rules in the existing gaps, leaving field and button surfaces intact.
fn flatten_frames(ui: &Ui, env: &Env, first: egui::layers::ShapeIdx, page: Rect, divider: Option<f32>) -> Option<PageRail> {
    let layer = ui.layer_id();
    let style = StyleCx::of_env(ui.ctx(), env);
    let frame = style.surface(SurfaceKind::Frame);
    let height = style.tree_row_height();
    let color = crate::appearance::panel_divider(env);
    let edge = env.tokens.stroke.thin;
    let gap = &env.tokens.space.gap;
    let footer = page.bottom();
    let rtl = env.direction.is_rtl();
    let pad = &env.tokens.space.pad;
    let bleed = pad.dialog + pad.regular - edge;
    let mut rail: Option<PageRail> = None;
    let mut top = page.top();
    ui.ctx().graphics_mut(|layers| {
        let Some(list) = layers.get_mut(layer) else { return };
        for index in first.0 + 1..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(index), |entry| {
                if let Some(rail) = rail
                    && rail.list.intersects(entry.clip_rect)
                    && rail.widen(&mut entry.shape)
                {
                    entry.clip_rect = Rect::from_x_y_ranges(rail.pane.x_range(), entry.clip_rect.y_range());
                    return;
                }
                let Shape::Vec(surface) = &mut entry.shape else { return };
                let [Shape::Rect(outline)] = surface.as_slice() else { return };
                if outline.fill != frame.fill || outline.corner_radius != frame.radius || outline.stroke.color != color {
                    return;
                }
                let rect = outline.rect;
                // The rail is first and fills the height beside the scrolling settings.
                let rule = if rect.width() < page.width() * 0.5 && (rect.bottom() - page.bottom()).abs() <= edge {
                    top = rect.top();
                    let x = if rtl { rect.left() - gap.section * 0.5 } else { rect.right() + gap.section * 0.5 };
                    let span = if rtl { x + edge * 0.5..=page.right() + bleed } else { page.left() - bleed..=x - edge * 0.5 };
                    rail = Some(PageRail { list: rect.shrink(gap.tight), pane: Rect::from_x_y_ranges(span, rect.y_range()), height });
                    Rect::from_x_y_ranges(x - edge * 0.5..=x + edge * 0.5, divider.unwrap_or(top)..=footer)
                } else if rect.top() > top + gap.row {
                    let y = rect.top() - gap.row * 0.5;
                    Rect::from_center_size(pos2(rect.center().x, y), vec2(rect.width(), edge))
                } else {
                    entry.shape = Shape::Noop;
                    return;
                };
                // Each old outline was clipped to its box. The gap is outside it.
                entry.clip_rect = page.with_min_y(divider.unwrap_or(top)).with_max_y(footer);
                entry.shape = Shape::rect_filled(rule, 0, color);
            });
        }
    });
    rail
}

pub(super) fn show(ui: &mut Ui, state: &mut PreferencesState, model: PrefsDraft<'_>) -> bool {
    // Craft's Classic opening dimensions are private to PreferencesWindow.
    const CLASSIC_SIZE: Vec2 = vec2(1030.0, 660.0);
    let env = Env::of(ui);
    let words = env.words::<PreferencesWords>();
    let common = env.words::<CommonWords>();
    let buttons = [
        FooterButton::new(words.apply.clone(), DialogRole::Other).stays_open(true).enabled(model.differs()).key("apply"),
        FooterButton::new(common.cancel.clone(), DialogRole::Cancel).key("cancel"),
        FooterButton::new(common.ok.clone(), DialogRole::Accept).key("ok"),
    ];

    // The page and button callbacks run in sequence over the same draft.
    let session = RefCell::new((model, state));
    let mut open = true;
    let window = Dialog::new(words.title.clone())
        .collection_body()
        .opened(Bind::bound(&mut open))
        .resizable(true)
        .remember(SaveKey::new("materialcraft.preferences"))
        .overlay(|overlay| overlay.size(CLASSIC_SIZE).min_size(MIN_SIZE));
    let window = dialog::actions::grouped(
        ui,
        window,
        buttons,
        true,
        |ui| {
            let (model, state) = &mut *session.borrow_mut();
            let page = state.selected.as_str();
            let can_reset = match page {
                preferences_page::SHORTCUTS => matches!(model.app.ui.preferences.shortcut_tab, ShortcutTab::Application | ShortcutTab::Mouse),
                _ => super::PAGES.contains(&page),
            };
            // Filtering can show a different page from the saved selection.
            let reset = Button::new(words.reset_section.clone()).enabled(can_reset && state.search.trim().is_empty()).id_salt("reset");
            if clicked(&reset.show(ui)) {
                model.reset_page(page);
                state.error = None;
            }
        },
        |_| {
            let (model, state) = &mut *session.borrow_mut();
            state.error = model.apply().err();
            state.error.is_none()
        },
    );
    let shown = window.show(ui, |ui, cx| {
        let (model, state) = &mut *session.borrow_mut();
        // Validation needs its own line. In the footer's leading slot it can crowd out the action buttons.
        let graphite = crate::appearance::is_graphite(&env);
        let search = graphite.then(|| search_header(ui, &env)).flatten();
        // Classic already insets its list by Pad::Tight. Leave the body flush
        // and put the search rule immediately above the first real row.
        let stack = if graphite { dialog::inset_sides() } else { Stack::new() };
        let mut divider = None;
        let body = stack.fill().show(ui, |ui, _| {
            let first = (graphite && !ui.is_sizing_pass() && !craft_ui::runtime::measure::active(ui.ctx())).then(|| ui.painter().add(Shape::Noop));
            let page = PreferencesPage::new(Bind::bound(state)).layout(PreferencesLayout::Classic);
            let align = |values: &mut craft_ui::runtime::env::AppValues| {
                values.set(CaptionAlign::Start);
            };
            let result = if let Some(slot) = search {
                // The scrolling settings beside the inset list start at the
                // frame edge. Clip them to the same line as the first row.
                let top = ui.available_rect_before_wrap().top() + env.tokens.space.gap.tight;
                divider = Some(top - env.tokens.stroke.thin * 0.5);
                let clip = ui.clip_rect();
                ui.set_clip_rect(clip.with_min_y(clip.top().max(top)));
                // The field is still in the body, so retain the ordinary localized placeholder.
                let key = craft_i18n::Word::keyed("preferences.titleSearchPlaceholder", "Search Preferences");
                let rows = WordRows::new().row(key, words.search_placeholder.as_str());
                let column = StyleCx::of_env(ui.ctx(), &env).control().field.min(ui.available_width() * 0.25);
                let result = with_env(
                    ui,
                    |scope| {
                        scope.words = Some(WordsOverride::Overlay(rows));
                        scope.values.set(ListItemMotion::Immediate);
                        align(&mut scope.values);
                        scope.values.set(LabelGap::Section);
                        scope.values.set(FormLabelColumn::at_least(column));
                        if crate::appearance::accent_dock(&env) {
                            scope.values.set(crate::sidebar::selection_tint(crate::appearance::graphite::palette(&env).accent.tree_selection));
                        }
                    },
                    |ui| page.search_in(slot).show(ui, model),
                );
                ui.set_clip_rect(clip);
                result
            } else {
                with_values(ui, align, |ui| page.show(ui, model))
            };
            if let Some(first) = first
                && let Some(rail) = flatten_frames(ui, &env, first, result.response.rect, divider)
            {
                rail.margins(ui, &env, first, &result, state);
                let margin = env.tokens.space.pad.regular + env.tokens.space.pad.dialog - env.tokens.stroke.thin;
                let page = result.response.rect.expand2(vec2(margin, 0.0)).with_min_y(divider.unwrap_or(rail.pane.top()));
                rail.tab_rules(ui, &env, page, model.tab_edges);
            }
            if result.escaped {
                cx.request_close();
            }
            if let Some(error) = &state.error {
                Notice::new(Tone::Bad, error.clone()).layout(NoticeLayout::Inline).show(ui);
            }
        });
        if let Some(y) = divider {
            dialog::rule(ui, body.output.rect, y);
        }
        dialog::footer_rule(ui, body.output.rect);
    });
    if let Some(reason) = shown.output.closed {
        if reason != CloseReason::Activated {
            session.borrow_mut().0.cancel();
        }
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use crate::{MaterialCraftApp, UiState};
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};

    fn preferences(page: &str) -> Harness<'static, MaterialCraftApp> {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.ui.windows.preferences = true;
        app.ui.preferences_page = page.into();
        let mut h = Harness::builder()
            .with_size(egui::vec2(1400.0, 960.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
                craft_ui::shell::embed::before_input(ctx, |_| craft_ui::runtime::frame::FrameInput::new(crate::appearance::root_env(&Default::default())));
            })
            .build_ui_state(|ui, app| super::super::show(app, ui), app);
        h.run_steps(4);
        h
    }

    #[test]
    fn page_list_responds_immediately_across_the_full_rail() {
        use craft_ui::runtime::env::Env;
        use craft_ui::style::rgba_color;
        use egui::{Color32, Event, Modifiers, PointerButton, Rect, Shape};

        fn fill(shape: &Shape, bounds: Rect) -> Option<Color32> {
            match shape {
                Shape::Vec(parts) => parts.iter().find_map(|part| fill(part, bounds)),
                Shape::PaintChunk(parts) => parts.iter().find_map(|part| fill(&part.shape, bounds)),
                Shape::Rect(r) if r.rect.contains(bounds.center()) && r.rect.height() == bounds.height() && r.fill != Color32::TRANSPARENT => Some(r.fill),
                _ => None,
            }
        }

        let mut h = preferences("general");
        h.ctx.all_styles_mut(|style| style.animation_time = egui::Style::default().animation_time);
        let env = Env::of_root(&h.ctx);
        let colors = &env.tokens.color.state;
        let general = h.get_by_role_and_label(Role::ListItem, "General").rect();
        let projects = h.get_by_role_and_label(Role::ListItem, "Projects").rect();
        let dialog = h.get_by_role_and_label(Role::Dialog, "Preferences").rect();
        let search = h.get_by_role_and_label(Role::TextInput, "Search settings").rect();
        let rule = h
            .output()
            .shapes
            .iter()
            .find_map(|part| match &part.shape {
                Shape::Rect(r) if r.rect.width() > dialog.width() * 0.9 && r.rect.top() >= search.bottom() && r.rect.center().y < general.center().y => {
                    Some(r.rect)
                }
                _ => None,
            })
            .expect("divider under search");
        assert!((general.top() - rule.bottom()).abs() <= env.tokens.stroke.thin, "first navigation row {general:?} meets divider {rule:?}");
        let x = dialog.left().midpoint(projects.left());
        let edge = |row: Rect| egui::pos2(x, row.center().y);
        let ink = |h: &Harness<'_, MaterialCraftApp>, row: Rect| {
            let margin = row.translate(edge(row) - row.center());
            h.output().shapes.iter().find_map(|part| part.clip_rect.contains(edge(row)).then(|| fill(&part.shape, margin)).flatten())
        };
        assert_eq!(ink(&h, general), Some(rgba_color(colors.selected)));
        h.hover_at(projects.center());
        h.step();
        assert_eq!(ink(&h, projects), Some(rgba_color(colors.hover)));
        h.hover_at(general.center());
        h.step();
        assert_eq!(ink(&h, projects), None, "navigation must not leave a hover trail");
        assert_eq!(ink(&h, general), Some(rgba_color(colors.selected)));
        h.hover_at(edge(projects));
        h.step();
        assert_eq!(ink(&h, projects), Some(rgba_color(colors.hover)));
        for pressed in [true, false] {
            h.input_mut().events.push(Event::PointerButton { pos: edge(projects), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.step();
            if pressed {
                assert_eq!(ink(&h, projects), Some(rgba_color(colors.pressed)));
            }
        }
        h.run_steps(2);
        assert_eq!(h.state().ui.preferences_page, "projects");
        assert_eq!(ink(&h, projects), Some(rgba_color(colors.selected)));
    }

    #[test]
    fn library_captions_start_at_the_heading_and_cache_actions_align_with_the_values() {
        let mut h = preferences("library");
        for compact in [false, true] {
            if compact {
                h.set_size(egui::vec2(680.0, 510.0));
                h.run_steps(6);
            }
            let heading = h.get_by_role_and_label(Role::Heading, "Library preview cache").rect();
            for label in ["Disk limit (MiB, 0 = off)", "Maximum stored previews", "Cache maintenance", "Items"] {
                let caption = h.get_by_role_and_label(Role::Label, label).rect();
                assert!((caption.left() - heading.left()).abs() <= 1.0, "{label} at {caption:?}, heading at {heading:?}");
            }
            let limit = h.get_by_role_and_label(Role::SpinButton, "Maximum stored previews").rect();
            let action = h.get_by_role_and_label(Role::Button, "Rebuild thumbnails").rect();
            let note = h.get_by_role_and_label(Role::Label, "Previews rebuild as they come into view.").rect();
            assert!(limit.bottom() < action.top() && action.bottom() < note.top());
            assert!((limit.left() - action.left()).abs() <= 1.0 && (note.left() - action.left()).abs() <= 1.0);
        }
    }

    #[test]
    fn page_actions_stay_in_the_footer_and_settings_keep_their_draft() {
        use egui_kittest::kittest::NodeT as _;

        let mut h = preferences("general");
        let reset = h.get_by_role_and_label(Role::Button, "Reset Section").rect();
        let apply = h.get_by_role_and_label(Role::Button, "Apply").rect();
        assert!(reset.right() < apply.left() && reset.y_range().contains(apply.center().y));
        let samples = h.state().ui.prefs.initial_view3d().samples;
        for page in ["3D View", "Library", "Graph", "Projects"] {
            h.get_by_role_and_label(Role::ListItem, page).click();
            h.run_steps(5);
            assert_eq!(h.get_by_role_and_label(Role::Button, "Reset Section").rect(), reset, "{page}");
            if page == "3D View" {
                let count = h.get_by_role_and_label(Role::Slider, "Sample count");
                assert_eq!(count.accesskit_node().numeric_value(), Some(f64::from(samples)));
            }
        }
        let original = h.state().ui.prefs.initial_view3d().environment;
        let &(id, file) = materialcraft_engine::view_cmds::ENVIRONMENTS.iter().find(|(id, _)| *id != original).unwrap();
        h.get_by_role_and_label(Role::ComboBox, "Default environment").click();
        h.run_steps(4);
        h.get_by_role_and_label(Role::ListBoxOption, file).click();
        h.run_steps(4);
        assert_eq!(h.state().ui.preferences.draft.as_ref().unwrap().prefs.initial_view3d().environment, id);
        assert_eq!(h.state().ui.prefs.initial_view3d().environment, original);
        h.get_by_role_and_label(Role::Button, "Reset Section").click();
        h.run_steps(4);
        assert_eq!(h.state().ui.preferences.draft.as_ref().unwrap().prefs.initial_view3d().environment, original);
    }

    #[test]
    fn shortcuts_separate_the_filters_and_align_the_action_column() {
        let h = preferences("shortcuts");
        let category = h.get_by_role_and_label(Role::Tab, "Application shortcuts").rect();
        let search = h.get_by_role_and_label(Role::TextInput, "Search").rect();
        let note = h
            .get_by_role_and_label(Role::Label, "Use + to add an alternative and × to remove it. Select the pencil to edit a shortcut. Esc cancels recording.")
            .rect();
        let heading = h.get_by_role_and_label(Role::Label, "ACTIONS").rect();
        let action = h.get_by_role_and_label(Role::Label, "New graph").rect();
        let inside = note.top() - search.bottom();
        assert!(inside > 0.0 && search.top() - category.bottom() > inside, "tabs {category:?}, search {search:?}, note {note:?}");
        assert!(heading.top() - note.bottom() > inside, "separate help {note:?} from the table {heading:?}");
        for row in [heading, action] {
            assert!((row.left() - search.left()).abs() < inside, "align {row:?} with {search:?}");
        }
    }

    #[test]
    fn classic_page_selection_keeps_materialcraft_edits_staged() {
        let mut h = preferences("general");
        let initial = h.state().ui.prefs.invert_zoom;
        let search = h.get_by_role_and_label(Role::TextInput, "Search settings").rect();
        let general = h.get_by_role_and_label(Role::ListItem, "General").rect();
        assert!(search.bottom() <= general.top() && search.x_range().contains(general.center().x), "search {search:?} above categories {general:?}");
        assert!(general.top() - search.bottom() > search.height() * 0.5, "allow room for a divider between {search:?} and {general:?}");
        let invert = h.get_by_role_and_label(Role::CheckBox, "Invert zoom in views");
        let brightness = h.get_by_role_and_label(Role::ComboBox, "Brightness").rect();
        let check = invert.rect();
        assert!(check.x_range().contains(brightness.left()) && check.width() >= check.height(), "uncropped checkbox {check:?} aligned with {brightness:?}");
        invert.click();
        h.run_steps(3);
        assert!(h.query_by_role_and_label(Role::Button, "Prev").is_none());
        assert!(h.query_by_role_and_label(Role::Button, "Next").is_none());
        h.get_by_role_and_label(Role::ListItem, "Projects").click();
        h.run_steps(3);
        assert_eq!(h.state().ui.preferences_page, "projects");
        h.get_by_role_and_label(Role::ListItem, "General").click();
        h.run_steps(3);
        assert_eq!(h.state().ui.preferences_page, "general");
        assert_eq!(h.state().ui.prefs.invert_zoom, initial);
        let apply = h.get_by_role_and_label(Role::Button, "Apply").rect();
        assert!(apply.top() >= general.bottom(), "actions belong below the page and category rail");
        for label in ["Cancel", "OK"] {
            let button = h.get_by_role_and_label(Role::Button, label).rect();
            assert!(button.y_range().contains(apply.center().y), "{label} and Apply should share the footer");
        }
        h.get_by_role_and_label(Role::Button, "Reset Section").scroll_to_me();
        h.run_steps(4);
        assert_eq!(h.get_by_role_and_label(Role::Button, "Apply").rect(), apply, "actions stay pinned when the page scrolls");
        h.get_by_role_and_label(Role::Button, "Apply").click();
        h.run_steps(3);
        assert_ne!(h.state().ui.prefs.invert_zoom, initial);
        assert!(h.state().ui.windows.preferences);
    }
}

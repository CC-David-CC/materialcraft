//! Classic preferences, with Apply alongside the standard dialog actions.

mod page_rail;
use page_rail::PageRail;

use std::cell::RefCell;

use craft_behavior::ColumnWidth;
use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, CaptionAlign, Container as _, FormLabelColumn, LabelGap, Pad, Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::dialog::{Dialog, TitleSlot};
use craft_ui::layout_components::{Grid, Stack};
use craft_ui::notices::{Notice, NoticeLayout};
use craft_ui::patterns::preferences::{MIN_SIZE, PreferencesDraft, PreferencesLayout, PreferencesModel, PreferencesPage, PreferencesState, PreferencesWords};
use craft_ui::runtime::env::{Env, ListItemMotion, WordRows, WordsOverride, with_env, with_values};
use craft_ui::runtime::memory::SaveKey;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::style::{StyleCx, SurfaceKind};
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

    // The settings column reserves Craft's scrollbar lane when its content overflows
    let scrollbar = style.scroll_bar().thickness + edge;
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

                // The rail is first and fills the height beside the scrolling settings
                let rule = if rail.is_none()
                    && rect.width() < page.width() * 0.5
                    && (rect.bottom() - page.bottom()).abs() <= edge
                    && (if rtl { rect.right() - page.right() } else { rect.left() - page.left() }).abs() <= edge
                {
                    top = rect.top();
                    let x = if rtl { rect.left() - gap.section * 0.5 } else { rect.right() + gap.section * 0.5 };
                    let span = if rtl { x + edge * 0.5..=page.right() + bleed } else { page.left() - bleed..=x - edge * 0.5 };
                    rail = Some(PageRail { list: rect.shrink(gap.tight), pane: Rect::from_x_y_ranges(span, rect.y_range()), height, stroke: edge });
                    Rect::from_x_y_ranges(x - edge * 0.5..=x + edge * 0.5, divider.unwrap_or(top)..=footer)
                } else {
                    let Some(rail) = rail else { return };

                    // Only a full settings group spans the gap beside the rail and the outer edge
                    let list = rail.list.expand(gap.tight);
                    let (start, end) = if rtl { (page.left(), list.left() - gap.section) } else { (list.right() + gap.section, page.right()) };
                    if (rect.left() - start).abs() > if rtl { scrollbar } else { edge } || (rect.right() - end).abs() > if rtl { edge } else { scrollbar } {
                        return;
                    }

                    if rect.top() <= top + gap.row {
                        entry.shape = Shape::Noop;
                        return;
                    }

                    let y = rect.top() - gap.row * 0.5;
                    Rect::from_center_size(pos2(rect.center().x, y), vec2(rect.width(), edge))
                };

                // The divider lies outside the old outline's clip
                entry.clip_rect = page.with_min_y(divider.unwrap_or(top)).with_max_y(footer);
                entry.shape = Shape::rect_filled(rule, 0, color);
            });
        }
    });
    rail
}

pub(super) fn show(ui: &mut Ui, state: &mut PreferencesState, model: PrefsDraft<'_>) -> bool {
    // Craft's Classic opening dimensions are private to PreferencesWindow
    const CLASSIC_SIZE: Vec2 = vec2(1030.0, 660.0);
    let env = Env::of(ui);
    let words = env.words::<PreferencesWords>();
    let common = env.words::<CommonWords>();
    let buttons = [
        FooterButton::new(words.apply.clone(), DialogRole::Other).stays_open(true).enabled(model.differs()).key("apply"),
        FooterButton::new(common.cancel.clone(), DialogRole::Cancel).key("cancel"),
        FooterButton::new(common.ok.clone(), DialogRole::Accept).key("ok"),
    ];

    // The page and button callbacks run in sequence over the same draft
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

            // Filtering can show a different page from the saved selection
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

        // A separate validation line keeps the footer actions reachable
        let graphite = crate::appearance::is_graphite(&env);
        let search = graphite.then(|| search_header(ui, &env)).flatten();

        // Classic already insets the list below the search divider
        let stack = if graphite { dialog::inset_sides() } else { Stack::new() };
        let mut divider = None;
        let body = stack.fill().show(ui, |ui, _| {
            // Classic puts its search field inside the page when it has no header slot
            let search_height = if search.is_some() { 0.0 } else { StyleCx::of_env(ui.ctx(), &env).control().height + env.tokens.space.gap.row };
            model.page_height = (ui.available_height() - search_height).max(0.0);

            let first = (graphite && !ui.is_sizing_pass() && !craft_ui::runtime::measure::active(ui.ctx())).then(|| ui.painter().add(Shape::Noop));
            let page = PreferencesPage::new(Bind::bound(state)).layout(PreferencesLayout::Classic);
            let align = |values: &mut craft_ui::runtime::env::AppValues| {
                values.set(CaptionAlign::Start);
            };
            let result = if let Some(slot) = search {
                // Clip scrolling settings at the first visible row
                let top = ui.available_rect_before_wrap().top() + env.tokens.space.gap.tight;
                divider = Some(top - env.tokens.stroke.thin * 0.5);
                let clip = ui.clip_rect();
                ui.set_clip_rect(clip.with_min_y(clip.top().max(top)));

                // The field is still in the body, so retain the ordinary localized placeholder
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
                rail.shortcut_rules(ui, &env, page, model.shortcut_rules);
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

#[test]
fn flattening_preferences_preserves_nested_frames_and_text_highlights() {
    let mut harness = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            crate::MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
        })
        .build_ui(|ui| {
            let env = Env::of(ui);
            let style = StyleCx::of_env(ui.ctx(), &env);
            let frame = style.surface(SurfaceKind::Frame);
            let color = crate::appearance::panel_divider(&env);
            let page = Rect::from_min_size(pos2(20.0, 20.0), vec2(600.0, 400.0));
            let rail = page.with_max_x(200.0);
            let field = Rect::from_min_size(pos2(260.0, page.top()), vec2(140.0, 24.0));
            let highlight = Rect::from_min_size(rail.min + vec2(15.0, 8.0), vec2(120.0, 10.0));
            let first = ui.painter().add(Shape::Noop);
            let outline = |rect| {
                Shape::Vec(vec![Shape::Rect(egui::epaint::RectShape::new(
                    rect,
                    frame.radius,
                    frame.fill,
                    egui::Stroke::new(env.tokens.stroke.thin, color),
                    egui::StrokeKind::Inside,
                ))])
            };
            ui.painter().add(outline(rail));
            let nested = ui.painter().add(outline(field));
            let selection = ui.painter().rect_filled(highlight, 0, color);

            flatten_frames(ui, &env, first, page, None).unwrap();

            ui.ctx().graphics_mut(|layers| {
                let list = layers.get_mut(ui.layer_id()).unwrap();
                list.mutate_shape(nested, |entry| assert_eq!(entry.shape, outline(field)));
                list.mutate_shape(selection, |entry| assert_eq!(entry.shape.visual_bounding_rect(), highlight));
            });
        });
    harness.run();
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
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1400.0, 960.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
                craft_ui::shell::embed::before_input(ctx, |_| craft_ui::runtime::frame::FrameInput::new(crate::appearance::root_env(&Default::default())));
            })
            .build_ui_state(|ui, app| super::super::show(app, ui), app);
        harness.run_steps(4);
        harness
    }

    #[test]
    fn shortcut_filters_stay_above_scrolling_bindings() {
        use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase};

        let mut h = preferences("shortcuts");
        let filter = h.get_by_role_and_label(Role::TextInput, "Search by shortcut").rect();
        let header = h.get_by_label("ACTIONS").rect();
        h.hover_at(header.center() + egui::vec2(0.0, header.height() * 2.0));
        h.step();

        h.event(Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -header.height() * 3.0),
            phase: TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: MouseWheelSource::Wheel,
        });
        h.run_steps(6);

        assert_eq!(h.get_by_role_and_label(Role::TextInput, "Search by shortcut").rect(), filter);
        let moved = h.query_by_label("ACTIONS").is_none_or(|node| node.rect().top() < header.top());
        assert!(moved, "the list must scroll independently of the filters");
    }

    #[test]
    fn clicking_the_navigation_margin_switches_the_preferences_page() {
        use egui::{Event, Modifiers, PointerButton};

        let mut harness = preferences("general");
        let projects = harness.get_by_role_and_label(Role::ListItem, "Projects").rect();
        let dialog = harness.get_by_role_and_label(Role::Dialog, "Preferences").rect();
        let pos = egui::pos2(dialog.left().midpoint(projects.left()), projects.center().y);
        harness.hover_at(pos);
        harness.step();
        for pressed in [true, false] {
            harness.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            harness.step();
        }

        assert_eq!(harness.state().ui.preferences_page, "projects");
    }

    #[test]
    fn page_actions_stay_in_the_footer_and_settings_keep_their_draft() {
        use egui_kittest::kittest::NodeT as _;

        let mut harness = preferences("general");
        let reset = harness.get_by_role_and_label(Role::Button, "Reset Section").rect();
        let apply = harness.get_by_role_and_label(Role::Button, "Apply").rect();

        assert!(reset.right() < apply.left() && reset.y_range().contains(apply.center().y));
        let samples = harness.state().ui.prefs.initial_view3d().samples;
        for page in ["3D View", "Library", "Graph", "Projects"] {
            harness.get_by_role_and_label(Role::ListItem, page).click();
            harness.run_steps(5);

            assert_eq!(harness.get_by_role_and_label(Role::Button, "Reset Section").rect(), reset, "{page}");
            if page == "3D View" {
                let count = harness.get_by_role_and_label(Role::Slider, "Sample count");

                assert_eq!(count.accesskit_node().numeric_value(), Some(f64::from(samples)));
            }
        }
        let original = harness.state().ui.prefs.initial_view3d().environment;
        let &(id, file) = materialcraft_engine::view_cmds::ENVIRONMENTS.iter().find(|(id, _)| *id != original).unwrap();
        harness.get_by_role_and_label(Role::ComboBox, "Default environment").click();
        harness.run_steps(4);
        harness.get_by_role_and_label(Role::ListBoxOption, file).click();
        harness.run_steps(4);

        assert_eq!(harness.state().ui.preferences.draft.as_ref().unwrap().prefs.initial_view3d().environment, id);
        assert_eq!(harness.state().ui.prefs.initial_view3d().environment, original);
        harness.get_by_role_and_label(Role::Button, "Reset Section").click();
        harness.run_steps(4);

        assert_eq!(harness.state().ui.preferences.draft.as_ref().unwrap().prefs.initial_view3d().environment, original);
    }

    #[test]
    fn classic_page_selection_keeps_materialcraft_edits_staged() {
        let mut harness = preferences("general");
        let initial = harness.state().ui.prefs.invert_zoom;
        let search = harness.get_by_role_and_label(Role::TextInput, "Search settings").rect();
        let general = harness.get_by_role_and_label(Role::ListItem, "General").rect();

        assert!(search.bottom() <= general.top() && search.x_range().contains(general.center().x), "search {search:?} above categories {general:?}");
        assert!(general.top() - search.bottom() > search.height() * 0.5, "allow room for a divider between {search:?} and {general:?}");
        let invert = harness.get_by_role_and_label(Role::CheckBox, "Invert zoom in views");
        let brightness = harness.get_by_role_and_label(Role::ComboBox, "Brightness").rect();
        let check = invert.rect();

        assert!(check.x_range().contains(brightness.left()) && check.width() >= check.height(), "uncropped checkbox {check:?} aligned with {brightness:?}");
        invert.click();
        harness.run_steps(3);

        assert!(harness.query_by_role_and_label(Role::Button, "Prev").is_none());
        assert!(harness.query_by_role_and_label(Role::Button, "Next").is_none());
        harness.get_by_role_and_label(Role::ListItem, "Projects").click();
        harness.run_steps(3);

        assert_eq!(harness.state().ui.preferences_page, "projects");
        harness.get_by_role_and_label(Role::ListItem, "General").click();
        harness.run_steps(3);

        assert_eq!(harness.state().ui.preferences_page, "general");
        assert_eq!(harness.state().ui.prefs.invert_zoom, initial);
        let apply = harness.get_by_role_and_label(Role::Button, "Apply").rect();

        assert!(apply.top() >= general.bottom(), "actions belong below the page and category rail");
        for label in ["Cancel", "OK"] {
            let button = harness.get_by_role_and_label(Role::Button, label).rect();

            assert!(button.y_range().contains(apply.center().y), "{label} and Apply should share the footer");
        }
        harness.get_by_role_and_label(Role::Button, "Reset Section").scroll_to_me();
        harness.run_steps(4);

        assert_eq!(harness.get_by_role_and_label(Role::Button, "Apply").rect(), apply, "actions stay pinned when the page scrolls");
        harness.get_by_role_and_label(Role::Button, "Apply").click();
        harness.run_steps(3);

        assert_ne!(harness.state().ui.prefs.invert_zoom, initial);
        assert!(harness.state().ui.windows.preferences);
    }
}

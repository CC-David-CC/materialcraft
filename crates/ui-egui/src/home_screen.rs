//! Help ▸ Home screen, also shown at startup: start a graph from a template, open a package or a
//! recent one, and find the tutorials, documentation and community

use craft_theme::Variant;
use craft_ui::buttons::{Button, Link};
use craft_ui::contract::{Bind, Gap, Props as _, RowAlign, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui::dialog::Dialog;
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::primitives::HAlign;
use craft_ui::runtime::commands::{self, CommandRef, FireSource};
use craft_ui::runtime::env::Env;
use craft_ui::shell::StartAction;
use craft_ui::style::{TypeRole, rgba_color};
use egui::{Rect, Ui, vec2};

use crate::MaterialCraftApp;
use crate::appearance::dialog;
use crate::i18n::tr;
use crate::template_card::TemplateCard;

/// The links down the left side, under their headings: (heading, [(label, Help menu id)])
const LINKS: [(&str, &[(&str, &str)]); 2] = [
    ("Learn", &[("Tutorials", "ui.help.tutorials"), ("Documentation", "ui.help.docs"), ("What's new", "ui.help.news")]),
    ("Community", &[("Community (Discord)", "ui.help.discord"), ("Report a bug", "ui.help.bug"), ("All Craft apps", "ui.help.apps")]),
];

/// Home is modeless. Only a package or graph action closes the window.
pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let mut open = app.ui.windows.home;
    let mut startup = app.ui.prefs.show_home;
    let room = dialog::room(ui);
    let shown = Dialog::new(tr("Home"))
        .id_salt("home")
        .modeless()
        .resizable(true)
        .overlay(|overlay| overlay.body_scroll(false).min_size(vec2(460.0, 320.0).min(room)).size(vec2(880.0, 540.0).min(room)))
        .opened(Bind::bound(&mut open))
        .footer(|ui, cx| {
            dialog::actions::inset(ui, cx.dialog().rect, |ui| {
                Row::new().fill_width().align(RowAlign::End).show(ui, |ui, _| {
                    crate::toolbar::checkbox::bound(ui, tr("Show at startup"), &mut startup);
                });
            });
        })
        .show(ui, |ui, _| {
            if ui.is_sizing_pass() || craft_ui::runtime::measure::active(ui.ctx()) {
                return None;
            }

            let body = ui.available_rect_before_wrap();
            let env = Env::of(ui);
            let tokens = &env.tokens;
            let edge = tokens.stroke.thin;
            let inset = tokens.space.gap.section;
            let split = body.left() + (body.width() * 0.36).min(184.0);
            let rail = dialog::rail(&env, body, split, true);
            let painter = ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(rail.intersect(ui.ctx().content_rect()));
            painter.rect_filled(rail, 0, rgba_color(tokens.color.surface.canvas));
            painter.rect_filled(rail.with_min_x(split - edge), 0, crate::appearance::panel_divider(&env));

            // Keep both scroll areas and the footer independent when the window is shortened.
            let pane = dialog::pane(&env, body);
            let left = pane.with_max_x(split - inset);
            let right = pane.with_min_x(split + inset);
            let mut action = None;
            scroll_pane(ui, left, "home-rail", |ui| rail_actions(ui, &mut action));
            scroll_pane(ui, right, "home-page", |ui| page(ui, app, &mut action));
            dialog::footer_rule(ui, body);
            action
        });

    app.ui.windows.home = open;
    app.ui.prefs.show_home = startup;
    if let Some(action) = shown.inner.flatten() {
        run_action(app, ui.ctx(), action);
    }
}

fn scroll_pane(ui: &mut Ui, area: Rect, id: &'static str, mut contents: impl FnMut(&mut Ui)) {
    Stack::new().fill().scroll(Scroll::vertical()).id_salt(id).show_at(ui, area, |ui, _| {
        // Keep the padding between the scrollbar and the contents, even on narrow screens.
        dialog::inset_sides().show(ui, |ui, _| contents(ui));
    });
}

fn heading(ui: &mut Ui, label: &'static str, role: TypeRole) {
    let text = Text::new(tr(label)).role(role).show(ui);
    ui.ctx().accesskit_node_builder(text.id, |node| node.set_role(egui::accesskit::Role::Heading));
}

fn rail_actions(ui: &mut Ui, action: &mut Option<StartAction>) {
    dialog::fields().fill_width().show(ui, |ui, _| {
        if Button::new(tr("New Graph...")).variant(Variant::PRIMARY).sizing(Sizing::FillWidth).show(ui).clicked() {
            *action = Some(StartAction::New);
        }
        if Button::new(tr("Open Package...")).variant(Variant::SECONDARY).sizing(Sizing::FillWidth).show(ui).clicked() {
            *action = Some(StartAction::Open);
        }
    });
    for (title, links) in LINKS {
        dialog::separator(ui);
        Stack::new().fill_width().gap(Gap::None).show(ui, |ui, _| {
            heading(ui, title, TypeRole::BodyStrong);
            for &(label, id) in links {
                let button = Button::new(tr(label)).variant(Variant::GHOST).align(HAlign::Start).sizing(Sizing::FillWidth);
                if button.show(ui).clicked() {
                    let _ = commands::fire(ui.ctx(), CommandRef::new(id), FireSource::Pointer);
                }
            }
        });
    }
}

fn page(ui: &mut Ui, app: &MaterialCraftApp, action: &mut Option<StartAction>) {
    let header = || Row::new().fill_width().wrap(true).align(RowAlign::SpaceBetween);
    dialog::fields().fill_width().show(ui, |ui, _| {
        header().show(ui, |ui, _| {
            heading(ui, "Welcome to MaterialCraft", TypeRole::Heading);
            Text::new(format!("{} {}", tr("Version"), materialcraft_engine::VERSION)).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        });
        Text::new(tr("Build tileable materials, preview them in 2D and 3D, and export maps for your engine.")).shade(Shade::Muted).show(ui);
    });
    dialog::separator(ui);
    header().show(ui, |ui, _| {
        heading(ui, "Start from a template", TypeRole::BodyStrong);
        if Link::new(tr("Browse all templates")).show(ui).clicked() {
            *action = Some(StartAction::MoreTemplates);
        }
    });
    if let Some(id) = crate::template_card::show(ui, &app.thumbs) {
        *action = Some(StartAction::UseTemplate(id));
    }

    // Browser packages have no path that can be reopened.
    #[cfg(not(target_arch = "wasm32"))]
    {
        use craft_ui::contract::{ActivateOn, CollectionEvent, SelectMode, ShowCollection as _};
        use craft_ui::list::{List, ListRow};

        dialog::separator(ui);
        heading(ui, "Recent packages", TypeRole::BodyStrong);
        if app.ui.recent.is_empty() {
            Text::new(tr("No recent packages")).shade(Shade::Muted).show(ui);
            return;
        }
        let source = craft_behavior::keyed(&app.ui.recent, |path| path.clone());
        let list = List::new(tr("Recent packages")).natural_height(true).select(SelectMode::Single).activate(ActivateOn::Click);
        let out = list.show_items(ui, &source, &mut |path, _| {
            let folder = std::path::Path::new(path).parent().map_or_else(String::new, |p| p.to_string_lossy().into_owned());
            ListRow::new(file_name(path)).detail(folder).detail_after().tooltip(path.clone())
        });
        for event in out.events {
            if let CollectionEvent::Activate(path) = event {
                *action = Some(StartAction::OpenRecent(path.into()));
            }
        }
    }
}

/// Run what the user did on the start screen. A recent package or a template waits while a file dialog is open, and
/// Home stays open then; the start screen reads no command state, so its cards look enabled.
fn run_action(app: &mut MaterialCraftApp, ctx: &egui::Context, action: StartAction) {
    let waits = crate::native_dialogs::pending(app);
    match action {
        StartAction::New | StartAction::MoreTemplates => {
            app.ui.windows.home = false;
            crate::new_graph_dialog::open(app, materialcraft_engine::core::GraphKind::Material);
        }
        StartAction::Open => {
            app.ui.windows.home = false;
            crate::menus::invoke(app, ctx, "file.open");
        }
        #[cfg(not(target_arch = "wasm32"))]
        StartAction::OpenRecent(path) if !waits => {
            crate::windows::open_path(app, &path.to_string_lossy());
            app.ui.windows.home = false;
        }
        StartAction::UseTemplate(id) if !waits => {
            if let Some(card) = materialcraft_engine::samples::starter(&id) {
                begin_with(app, card);
            }
        }
        // Home offers no actions for pinned folders or removing files
        _ => {}
    }
}

/// A card opens the New graph dialog with its template chosen
fn begin_with(app: &mut MaterialCraftApp, card: &TemplateCard) {
    app.ui.windows.home = false;
    crate::new_graph_dialog::open_with(app, card);
}

/// The name a recent package is listed by: its file name, else the whole path
#[cfg(not(target_arch = "wasm32"))]
fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(|| path.to_owned(), |name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    use crate::{MaterialCraftApp, UiState};

    fn home(recent: &[&str]) -> Harness<'static, MaterialCraftApp> {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default());
        app.ui.recent = recent.iter().map(|path| (*path).to_owned()).collect();
        app.ui.windows.home = true;
        let builder = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_render_cursor(false);
        let builder = if std::env::var_os("MC_SNAPSHOT_DIR").is_some() { builder.wgpu() } else { builder };
        let mut harness = builder.build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
            app
        });
        harness.run_steps(6);
        harness
    }

    /// Home lists each recent package by its file name, inside the window, with Show at startup below.
    #[test]
    fn recent_packages_and_show_at_startup_are_in_view() {
        let mut harness = home(&["/tmp/a.sbs", "/projects/Materials/brick wall variations final.sbs"]);
        if let Some(directory) = std::env::var_os("MC_SNAPSHOT_DIR").map(std::path::PathBuf::from) {
            std::fs::create_dir_all(&directory).unwrap();
            let capture = |h: &mut Harness<'static, MaterialCraftApp>, name: &str| {
                crate::spacing::record(h, &directory, &format!("dialog-home-{name}"));
                let frame = h.render().unwrap();
                frame.save(directory.join(format!("dialog-home-{name}.png"))).unwrap();
                std::fs::write(directory.join(format!("dialog-home-{name}-accessibility.txt")), format!("{:#?}", h.root())).unwrap();
            };
            capture(&mut harness, "recent");
            let mut small = home(&["/tmp/a.sbs", "/projects/Materials/brick wall variations final.sbs"]);
            small.set_size(egui::vec2(620.0, 460.0));
            small.run_steps(12);
            capture(&mut small, "compact");
        }
        let window = harness.query_all_by_label("Home").map(|node| node.rect()).max_by(|a, b| a.area().total_cmp(&b.area())).expect("the Home window");
        for name in ["a.sbs", "brick wall variations final.sbs", "Show at startup"] {
            let found = harness.query_all_by_label_contains(name).next().unwrap_or_else(|| panic!("{name} is listed"));
            let rect = found.rect();
            assert!(rect.height() > 1.0 && window.contains_rect(rect), "{name} shows inside the window: {rect:?}");
        }
    }

    #[test]
    fn starter_cards_use_the_button_cursor_but_the_gaps_do_not() {
        use egui::accesskit::Role;

        let mut h = home(&[]);
        h.get_by_role_and_label(Role::Button, "New Graph...").hover();
        h.run_steps(3);
        let button = h.output().platform_output.cursor_icon;
        assert_ne!(button, egui::CursorIcon::Default);
        let templates = h.get_by_role_and_label(Role::ListBox, "Templates");
        let cards: Vec<_> = templates.get_all(egui_kittest::kittest::By::new().role(Role::ListItem)).map(|item| item.rect()).collect();
        for card in &cards {
            h.hover_at(card.center());
            h.run_steps(3);
            assert_eq!(h.output().platform_output.cursor_icon, button);
        }
        let gap = cards[0].right_center().lerp(cards[1].left_center(), 0.5);
        h.hover_at(gap);
        h.run_steps(3);
        assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::Default);
    }

    #[test]
    fn home_chooses_a_starter_with_the_keyboard() {
        let mut h = home(&[]);
        let first = h.get_by_role_and_label(egui::accesskit::Role::ListBox, "Templates");
        first.focus();
        h.run_steps(3);
        h.key_press(egui::Key::Home);
        h.run_steps(3);
        h.key_press(egui::Key::ArrowRight);
        h.run_steps(3);
        h.key_press(egui::Key::Enter);
        h.run_steps(5);
        assert!(!h.state().ui.windows.home && h.state().ui.windows.new_graph);
        assert_eq!(h.state().ui.new_graph_template, "layered_direction");
    }
}

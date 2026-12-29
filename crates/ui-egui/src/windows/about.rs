//! Help ▸ About. Keep the credit controls in the same field columns as Export Outputs.
mod credits;

use craft_behavior::IconId;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Entry, Gap, LeastWidth, Props as _, Remember as _, Show as _, ShowContainer as _, Sizing, clicked};
use craft_ui::dialog::Dialog;
use craft_ui::display::{Picture, PictureSize, Shade, Text};
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::list::ThumbSize;
use craft_ui::patterns::form_dialogs::{AboutTab, AboutWords, ContributorSort, NameMode};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::Env;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::style::TypeRole;
use craft_ui::text::SelectableText;
use egui::Ui;

use crate::appearance::dialog;
use crate::toolbar::{dialog_tabs, dropdown::Picker as _};
use crate::{MaterialCraftApp, i18n::tr, os_window, properties};

#[derive(Clone, Default, PartialEq)]
struct Page {
    tab: AboutTab,
    names: NameMode,
    sort: ContributorSort,
    descending: bool,
    table: bool,
}

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let identity = os_window::identity();
    let name = os_window::name_for(identity);
    let nightly = identity == os_window::LaunchIdentity::NightlyV1;
    let words = Env::of(ui).words::<AboutWords>();
    let title = words.title.fill(&[("app", name)]);
    let mut open = true;
    let window = Dialog::new(title.clone()).automation_key("about").opened(Bind::bound(&mut open)).least_width(LeastWidth::WideDialog).collection_body();
    let close = FooterButton::new(words.close.clone(), DialogRole::Accept);
    let window = dialog::actions::with_buttons(ui, window, [close], |bar| {
        bar.close_on_enter(true).footer(|ui, _| {
            Row::new().gap(Gap::Section).wrap(true).show(ui, |ui, _| {
                let mut link = |label, url: &str| {
                    if clicked(&Button::new(tr(label)).show(ui)) {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                    }
                };
                link("Website", "https://getartcraft.com/apps/materialcraft");
                link("Community", "https://discord.gg/artcraft");
                if nightly {
                    link("Report a problem", "https://github.com/storytold/materialcraft/issues/new");
                }
            });
        })
    });
    window.show(ui, |ui, cx| {
        let mut page = if cx.appeared() { Page::default() } else { cx.memory::<Page>().clone() };
        let room = ui.available_rect_before_wrap();
        dialog::tabbed(ui, |ui| {
            let tabs = [AboutTab::About, AboutTab::Contributors, AboutTab::Models];
            let details = |key| match key {
                AboutTab::Contributors => (&words.contributors_tab, &words.contributors_hint, "about.tab.contributors"),
                AboutTab::Models => (&words.models_tab, &words.models_hint, "about.tab.models"),
                _ => (&words.about_tab, &words.about_hint, "about.tab.about"),
            };
            let strip = dialog_tabs::named(
                ui,
                title.clone(),
                &tabs,
                &mut page.tab,
                |key| details(key).0.clone(),
                |key, tab| tab.tooltip(details(key).1.clone()).automation_key(details(key).2),
            );
            dialog::rule(ui, room, strip.bottom());
            match page.tab {
                AboutTab::Contributors => {
                    let themes = crate::appearance::inspector_themes(ui, &app.ui.prefs);
                    dialog::sections().show(ui, |ui, _| {
                        properties::with_choice_style(ui, &themes, |ui| controls(ui, &words, &mut page));
                    });
                    dialog::separator(ui);
                    dialog::inset_ends().show(ui, |ui, _| credits::people(ui, &words, &mut page));
                }
                AboutTab::Models => {
                    dialog::sections().show(ui, |ui, _| credits::models(ui, &words));
                }
                _ => identity_page(ui, app, &words, name, nightly),
            }
        });
        // A full-height table already uses all the space above the pinned actions.
        // Keep the separator inside the original body even if a child extends its UI.
        let gap = Env::of(ui).tokens.space.gap.section;
        let remaining = room.bottom() - ui.min_rect().bottom();
        if remaining > 0.0 {
            ui.add_space(gap.min(remaining));
        }
        dialog::footer_rule(ui, room.with_max_y(room.bottom().min(ui.min_rect().bottom())));
        *cx.memory::<Page>() = page;
    });
    app.ui.windows.about = open;
}

fn identity_page(ui: &mut Ui, app: &MaterialCraftApp, words: &AboutWords, name: &'static str, nightly: bool) {
    let version = if nightly {
        let commit = if app.build_commit.is_empty() { tr("unavailable") } else { app.build_commit.as_str() };
        format!("{} ({commit})", app.build_version)
    } else {
        app.build_version.clone()
    };
    let version = words.version.fill(&[("version", &version)]);
    dialog::sections().show(ui, |ui, _| {
        Row::new().gap(Gap::Section).fill_width().show(ui, |ui, _| {
            Picture::svg(name, include_bytes!("../../../../assets/app-icon/materialcraft-small.svg")).extent(PictureSize::Thumb(ThumbSize::Large)).show(ui);
            dialog::fields().fill_width().show(ui, |ui, _| {
                Text::new(name).role(TypeRole::Heading).show(ui);
                SelectableText::new(version.clone(), &version).multiline().id_salt("version").show(ui);
                Text::new("MIT OR Apache-2.0").shade(Shade::Muted).show(ui);
            });
        });
    });
    dialog::separator(ui);
    dialog::inset_ends().gap(Gap::Item).show(ui, |ui, _| {
        Text::new(tr("Node-based procedural materials, built in pure Rust.")).show(ui);
        Text::new(tr("An open-source Crafting App by the ArtCraft team and community.")).shade(Shade::Muted).show(ui);
    });
}

fn controls(ui: &mut Ui, words: &AboutWords, page: &mut Page) {
    let names = [
        Entry::new(NameMode::Username, words.username.clone()).full_key("about.credits.names.username"),
        Entry::new(NameMode::DisplayName, words.display_name.clone()).full_key("about.credits.names.displayName"),
        Entry::new(NameMode::RealName, words.real_name.clone()).full_key("about.credits.names.realName"),
    ];
    let views =
        [Entry::new(false, words.grab_bag.clone()).full_key("about.credits.grabBag"), Entry::new(true, words.table.clone()).full_key("about.credits.table")];
    let sorts = credits::columns(words).map(|column| Entry::new(column.sort, column.option.clone()));
    dialog::field_group(ui, words.contributors_tab.clone()).gap(Gap::Item).show(ui, |ui, _| {
        Field::new(words.show.clone()).show(ui, |ui, _| {
            let _ = properties::button_choices(ui, words.show.clone(), Bind::bound(&mut page.names), &names);
        });
        Field::new(words.sort.clone()).show(ui, |ui, _| {
            Row::new().gap(Gap::Tight).fill_width().show(ui, |ui, _| {
                let prior = page.sort;
                let _ = Select::new(words.sort.clone(), Bind::bound(&mut page.sort), &sorts)
                    .automation_key("about.credits.sort")
                    .sizing(Sizing::FillWidth)
                    .show_picker(ui);
                if prior != page.sort {
                    page.descending = !page.sort.default_ascending();
                }
                let icon = IconId::new(if page.descending { "chevron_down" } else { "chevron_up" });
                let reverse =
                    crate::toolbar::option_button(icon).label(words.reverse.clone()).tooltip(words.reverse.clone()).automation_key("about.credits.reverse");
                if clicked(&reverse.show(ui)) {
                    page.descending = !page.descending;
                }
            });
        });
        Field::new(words.view.clone()).show(ui, |ui, _| {
            let _ = properties::button_choices(ui, words.view.clone(), Bind::bound(&mut page.table), &views);
        });
    });
}

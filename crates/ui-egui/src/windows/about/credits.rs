//! About's linked names and sortable credit tables use the same baked credit data.
use craft_behavior::{ColumnKey, ColumnWidth, keyed};
use craft_i18n::{CalendarDate, DateStyle, DateTime};
use craft_ui::buttons::Link;
use craft_ui::contract::{
    CollectionEvent, ColumnEvent, ColumnSort, ColumnSpec, Gap, Props as _, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, clicked,
};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::ListRow;
use craft_ui::patterns::form_dialogs::{AboutWords, Contributor, ContributorSort as Sort};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::table::Table;
use egui::Ui;
use std::borrow::Cow;

use super::Page;

pub(super) struct Column<'a> {
    pub sort: Sort,
    pub option: &'a Label,
    heading: &'a Label,
    key: ColumnKey,
}

pub(super) fn columns(w: &AboutWords) -> [Column<'_>; 10] {
    [
        (Sort::Name, &w.sort_name, &w.head_name, "name"),
        (Sort::Prs, &w.sort_prs, &w.head_prs, "prs"),
        (Sort::Commits, &w.sort_commits, &w.commits, "commits"),
        (Sort::LinesAdded, &w.sort_lines_added, &w.head_lines_added, "linesAdded"),
        (Sort::LinesDeleted, &w.sort_lines_deleted, &w.head_lines_deleted, "linesDeleted"),
        (Sort::LinesDelta, &w.sort_line_delta, &w.head_line_delta, "linesDelta"),
        (Sort::BinaryAdded, &w.sort_binary_added, &w.head_binary_added, "binaryAdded"),
        (Sort::BinaryDeleted, &w.sort_binary_deleted, &w.head_binary_deleted, "binaryDeleted"),
        (Sort::FirstCommit, &w.sort_first, &w.head_first, "firstCommit"),
        (Sort::LastCommit, &w.sort_last, &w.head_last, "lastCommit"),
    ]
    .map(|(sort, option, heading, key)| Column { sort, option, heading, key: ColumnKey::new(key) })
}

fn order(list: &[Contributor], page: &Page) -> Vec<usize> {
    let mut order: Vec<_> = (0..list.len()).collect();
    let names: Vec<_> = list.iter().map(|c| c.name(page.names).trim_start_matches('@').to_lowercase()).collect();
    order.sort_by(|&a, &b| {
        let (left, right) = (&list[a], &list[b]);
        let (x, y) = if page.descending { (right, left) } else { (left, right) };
        let dates = |a: &str, b: &str| {
            let empty = a.is_empty().cmp(&b.is_empty());
            if page.descending { empty.reverse() } else { empty }.then_with(|| a.cmp(b))
        };
        match page.sort {
            Sort::Prs => x.prs.cmp(&y.prs),
            Sort::Commits => x.commits.cmp(&y.commits),
            Sort::LinesAdded => x.lines_added.cmp(&y.lines_added),
            Sort::LinesDeleted => x.lines_deleted.cmp(&y.lines_deleted),
            Sort::LinesDelta => x.lines_delta().cmp(&y.lines_delta()),
            Sort::BinaryAdded => x.binary_added.cmp(&y.binary_added),
            Sort::BinaryDeleted => x.binary_deleted.cmp(&y.binary_deleted),
            Sort::FirstCommit => dates(&x.first_commit, &y.first_commit),
            Sort::LastCommit => dates(&x.last_commit, &y.last_commit),
            _ if page.descending => names[b].cmp(&names[a]),
            _ => names[a].cmp(&names[b]),
        }
        .then_with(|| names[a].cmp(&names[b]))
        .then_with(|| left.login.cmp(&right.login))
    });
    order
}

fn day(env: &Env, iso: &str) -> String {
    if iso.is_empty() {
        return "—".to_owned();
    }
    let prefix = iso.get(..10).unwrap_or(iso);
    let mut parts = prefix.split('-');
    let mut parse = || CalendarDate::new(parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    parse().map_or_else(|| prefix.to_owned(), |date| env.dates().format(DateTime { date, hour: 0, minute: 0, second: 0 }, DateStyle::DATE))
}

/// The summary and the table present the same localized figures.
fn details(env: &Env, w: &AboutWords, c: &Contributor) -> ([String; 9], String) {
    let count = |n| env.format().integer(n);
    let delta = c.lines_delta();
    let sign = if delta < 0 { &w.minus } else { &w.plus };
    let cells = [
        count(c.prs),
        count(c.commits),
        count(c.lines_added),
        count(c.lines_deleted),
        sign.fill(&[("count", &count(delta.unsigned_abs() as u64))]),
        count(c.binary_added),
        count(c.binary_deleted),
        day(env, &c.first_commit),
        day(env, &c.last_commit),
    ];
    let [prs, commits, added, deleted, change, assets, removed, first, last] = &cells;
    let summary = w.summary.fill(&[
        ("login", &c.login),
        ("prs", &w.prs.text(c.prs, prs)),
        ("commits", &w.commit_count.text(c.commits, commits)),
        ("added", added),
        ("deleted", deleted),
        ("delta", change),
        ("binAdded", assets),
        ("binDeleted", removed),
        ("first", first),
        ("last", last),
    ]);
    (cells, summary)
}

pub(super) fn people(ui: &mut Ui, w: &AboutWords, page: &mut Page) {
    let data = crate::credits_data::embedded();
    let list = &data.contributors;
    let env = Env::of(ui);
    let total = list.len() as u64;
    let commits = data.total_commits;
    if list.is_empty() {
        Text::new(w.no_contributors.clone()).show(ui);
        return;
    }
    let counts = w.counts.fill(&[
        ("contributors", &w.contributor_count.text(total, &env.format().integer(total))),
        ("commits", &w.commit_count.text(commits, &env.format().integer(commits))),
    ]);
    Text::new(counts).shade(Shade::Muted).show(ui);
    let rows = order(list, page);
    let activate = |ui: &Ui, index| {
        if let Some(profile) = list.get(index).and_then(|c: &Contributor| c.profile.as_deref()) {
            ui.ctx().open_url(egui::OpenUrl::new_tab(profile));
        }
    };
    if !page.table {
        Stack::new().scroll(Scroll::vertical()).fill().show(ui, |ui, _| {
            Row::new().gap(Gap::Section).wrap(true).show(ui, |ui, _| {
                for &index in &rows {
                    let c = &list[index];
                    let link = Link::new(c.name(page.names).into_owned()).tooltip(details(&env, w, c).1).id_salt(("name", index));
                    if clicked(&link.show(ui)) {
                        activate(ui, index);
                    }
                }
            });
        });
        return;
    }
    let fields = columns(w);
    let specs: Vec<_> = fields
        .iter()
        .map(|column| {
            let width = if column.sort == Sort::Name { ColumnWidth::fill(1.0) } else { ColumnWidth::Content };
            let spec = ColumnSpec::new(column.key.clone(), column.heading.clone(), width).sortable().resizable();
            if column.sort.default_ascending() { spec } else { spec.numeric().first_descending() }
        })
        .collect();
    let sort = fields
        .iter()
        .find(|field| field.sort == page.sort)
        .map(|field| if page.descending { ColumnSort::descending(field.key.clone()) } else { ColumnSort::ascending(field.key.clone()) });
    let mode = page.names;
    let source = keyed(&rows[..], |at: &usize| *at).with_text(|at| Cow::Owned(list[*at].name(mode).into_owned()));
    let table = Table::<usize>::new(w.contributors_tab.clone(), specs).select(SelectMode::Single).sort(sort).rows_stamp(mode as u64);
    let result = table.show_items(ui, &source, &mut |key, cx| {
        let c = &list[*key];
        let (cells, tip) = details(&env, w, c);
        let row = ListRow::new(c.name(mode).into_owned()).cells(cx.cells()).striped(cx.row.striped).tooltip(tip);
        fields.iter().skip(1).zip(cells).fold(row, |row, (field, value)| row.cell(field.key.clone(), value))
    });
    for event in result.events {
        match event {
            CollectionEvent::Column(ColumnEvent::Sort { key, descending, .. }) => {
                if let Some(column) = fields.iter().find(|column| column.key == key) {
                    page.sort = column.sort;
                    page.descending = descending;
                }
            }
            CollectionEvent::Activate(at) => activate(ui, at),
            _ => {}
        }
    }
}

pub(super) fn models(ui: &mut Ui, words: &AboutWords) {
    let data = crate::credits_data::embedded();
    let models = &data.models;
    if models.is_empty() {
        Text::new(words.no_models.clone()).show(ui);
        return;
    }
    let env = Env::of(ui);
    let format = env.format();
    let labels = [&words.company, &words.model, &words.model_version, &words.commits, &words.share, &words.lines];
    let columns: Vec<_> = labels
        .into_iter()
        .enumerate()
        .map(|(i, label)| {
            let width = if i == 0 { ColumnWidth::fill(1.0) } else { ColumnWidth::Content };
            let spec = ColumnSpec::new(ColumnKey::index(i as u32), label.clone(), width).resizable();
            if i >= 3 { spec.numeric() } else { spec }
        })
        .collect();
    let rows: Vec<_> = (0..models.len()).collect();
    let source = keyed(&rows[..], |at: &usize| *at).with_text(|at| Cow::Borrowed(models[*at].company.as_ref()));
    let table = Table::<usize>::new(words.models_tab.clone(), columns).select(SelectMode::None);
    let _ = table.show_items(ui, &source, &mut |key, cx| {
        let m = &models[*key];
        let ratio = m.commits as f64 / data.share_total().max(1) as f64;
        let percent =
            if ratio > 0.0 && ratio < 0.005 { words.under_one.fill(&[("percent", &format.percent(0.01, 0))]) } else { format.percent(ratio.min(1.0), 0) };
        let lines = words.lines_range.fill(&[("added", &format.integer(m.lines_added)), ("deleted", &format.integer(m.lines_deleted))]);
        ListRow::new(m.company.to_string())
            .cells(cx.cells())
            .striped(cx.row.striped)
            .cell(ColumnKey::index(1), m.model.to_string())
            .cell(ColumnKey::index(2), m.version.to_string())
            .cell(ColumnKey::index(3), format.integer(m.commits))
            .cell(ColumnKey::index(4), percent)
            .cell(ColumnKey::index(5), lines)
    });
}

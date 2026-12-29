//! Dialog page selectors use the graph path's accent underline and muted inactive labels.

use std::borrow::Cow;

use craft_behavior::{SelectionChange, keyed};
use craft_ui::contract::{CollectionEvent, ShowCollection as _};
use craft_ui::runtime::env::{Env, Label, with_values};
use craft_ui::style::TypeRole;
use craft_ui::tabs::{Tab, TabKind, TabStrip, TextTabHeight, TextTabLook};

use crate::i18n::tr;

/// Scope the dialog category style to the window, including library-owned strips.
pub(crate) fn styled<T>(ui: &mut egui::Ui, show: impl FnOnce(&mut egui::Ui) -> T) -> T {
    if !crate::appearance::is_graphite(&Env::of(ui)) {
        return show(ui);
    }

    with_values(
        ui,
        |values| {
            values.set(TextTabLook::Accent);
            values.set(TextTabHeight::Row);
        },
        show,
    )
}

pub(crate) fn show<T: Copy + Eq + std::hash::Hash + std::fmt::Debug + Send + Sync + 'static>(
    ui: &mut egui::Ui,
    name: &'static str,
    tabs: &[T],
    label: fn(T) -> &'static str,
    current: &mut T,
) -> egui::Rect {
    named(ui, tr(name), tabs, current, |tab| Label::from(tr(label(tab))), |_, tab| tab)
}

/// A dialog can retain translated tab hints and automation keys without changing the tab style.
pub(crate) fn named<T: Copy + Eq + std::hash::Hash + std::fmt::Debug + Send + Sync + 'static>(
    ui: &mut egui::Ui,
    name: impl Into<Label>,
    tabs: &[T],
    current: &mut T,
    label: impl Fn(T) -> Label,
    decorate: impl Fn(T, Tab<'static>) -> Tab<'static>,
) -> egui::Rect {
    let source = keyed(tabs, |tab: &T| *tab).with_text(|tab| Cow::Owned(label(*tab).as_str().to_owned()));
    let strip = TabStrip::new(name).kind(TabKind::Text).shown(*current).natural_height(true);
    let out = styled(ui, |ui| strip.show_items(ui, &source, &mut |tab, _| decorate(*tab, Tab::new(label(*tab)).text_role(TypeRole::Body))));

    super::collection_cursor(&out.response);

    // An overflow menu pick is reported separately from clicks and keyboard navigation
    if let Some(chosen) = out.picked.or_else(|| {
        out.response.events.iter().find_map(|event| match event {
            CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => keys.last().copied(),
            _ => None,
        })
    }) {
        *current = chosen;
    }
    out.response.response.rect
}

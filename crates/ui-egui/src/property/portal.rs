//! The same two Dot properties apply to material and function graphs.
use crate::i18n::tr;
use craft_behavior::value::EditEvents;
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, Sizing};
use craft_ui::pickers::Select;
use craft_ui::text::TextField;
use materialcraft_engine::core::DotPortal;

pub(crate) fn fields(
    ui: &mut egui::Ui,
    portal: Option<&DotPortal>,
    source: Option<u64>,
    peers: impl Iterator<Item = (u64, String)>,
) -> (EditEvents<String>, EditEvents<Option<u64>>) {
    super::caption::variable(ui, tr("Name"), false);
    let name = TextField::new(tr("Name"), Bind::given(portal.map(|p| p.name.clone()).unwrap_or_default())).sizing(Sizing::FillWidth).show(ui).events;
    let mut choices = vec![Entry::new(None, tr("None"))];
    choices.extend(peers.filter(|(_, name)| !name.is_empty()).map(|(id, name)| Entry::new(Some(id), name)));
    let selected = source.filter(|_| portal.is_some_and(|p| p.linked));
    super::caption::variable(ui, tr("Input portal"), false);
    let link = super::picker(ui, || Select::new(tr("Input portal"), Bind::given(selected), &choices).enabled(choices.len() > 1 || selected.is_some()));
    (name, link)
}

use craft_ui::patterns::form_dialogs::{AboutTab, ContributorSort, NameMode};

#[derive(Clone, Default, PartialEq)]
pub(super) struct Page {
    pub(super) tab: AboutTab,
    pub(super) names: NameMode,
    pub(super) sort: ContributorSort,
    pub(super) descending: bool,
    pub(super) table: bool,
}

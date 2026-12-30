use craft_behavior::ColumnKey;
use craft_ui::patterns::form_dialogs::ContributorSort as Sort;
use craft_ui::runtime::env::Label;

pub(in crate::windows::about) struct Column<'a> {
    pub sort: Sort,
    pub option: &'a Label,
    pub(super) heading: &'a Label,
    pub(super) key: ColumnKey,
}

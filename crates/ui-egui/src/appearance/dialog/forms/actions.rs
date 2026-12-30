use craft_ui::sections::DialogRole;

#[derive(Clone, Default)]
pub(super) struct Actions<T> {
    pub(super) opened: Option<T>,
    pub(super) changed: bool,
    pub(super) enabled: bool,
    pub(super) picked: Option<DialogRole>,
}

use craft_theme::Srgba;

#[derive(Clone, Copy)]
pub(super) struct AreaEdit<T> {
    pub(super) values: T,
    pub(super) before: Srgba,
    pub(super) after: Srgba,
}

impl<T> AreaEdit<T> {
    pub(super) fn reading(self, color: Srgba) -> Option<T> {
        (self.before == color || self.after == color).then_some(self.values)
    }
}

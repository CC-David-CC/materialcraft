/// A visible card can keep its previous picture while a new cook is queued.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct CardThumb {
    pub(crate) node: egui::Id,
    pub(crate) port: usize,
}

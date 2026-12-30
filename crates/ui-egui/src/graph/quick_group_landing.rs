use super::quick_group::QuickGroup;

#[derive(Clone, Copy)]
pub(super) enum QuickGroupLanding {
    Floating([f32; 2]),
    Dock(Option<QuickGroup>),
}

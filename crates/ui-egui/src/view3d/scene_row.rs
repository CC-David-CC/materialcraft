use super::scene_item::SceneItem;

pub(super) struct SceneRow {
    pub(super) item: SceneItem,
    pub(super) name: String,
    pub(super) icon: &'static str,
    pub(super) depth: usize,
    pub(super) open: Option<bool>,
}

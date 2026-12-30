use craft_behavior::{DisplayOrder, ItemSource};
use materialcraft_engine::geom::view::PARAMETERS;

use super::{scene_browser::SceneBrowser, scene_item::SceneItem, scene_row::SceneRow};
use crate::{MaterialCraftApp, i18n::tr};

#[derive(Default)]
pub(super) struct SceneRows(pub(super) Vec<SceneRow>);

impl SceneRows {
    fn leaf(&mut self, item: SceneItem, depth: usize, icon: &'static str, name: String) {
        self.0.push(SceneRow { item, name, icon, depth, open: None });
    }

    fn branch(&mut self, browser: &SceneBrowser, item: SceneItem, depth: usize, icon: &'static str, name: String) -> bool {
        let open = browser.open.contains(&item);
        self.0.push(SceneRow { item, name, icon, depth, open: Some(open) });
        open
    }

    pub(super) fn of(app: &MaterialCraftApp) -> Self {
        let browser = &app.view3d.browser;
        let mut rows = Self::default();
        if !rows.branch(browser, SceneItem::Root, 0, "mc-tree", tr("Root").to_string()) {
            return rows;
        }

        rows.leaf(SceneItem::Camera, 1, "mc-camera-c", tr("Camera").to_string());
        rows.leaf(SceneItem::Environment, 1, "mc-world", tr("Environment").to_string());
        let light_name = |name, enabled| if enabled { tr(name).to_string() } else { format!("{} ({})", tr(name), tr("disabled")) };
        rows.leaf(SceneItem::Ambient, 1, "mc-light", light_name("Ambient Light", app.session.view3d.ambient.enabled));
        for (index, name) in ["Point Light 1", "Point Light 2"].into_iter().enumerate() {
            rows.leaf(SceneItem::Light(index), 1, "mc-light", light_name(name, app.session.view3d.lights[index].enabled));
        }
        if rows.branch(browser, SceneItem::Object, 1, "mc-cube", super::scene_label(app)) {
            rows.leaf(SceneItem::Mesh, 2, "mc-cube", tr("Mesh").to_string());
        }

        if rows.branch(browser, SceneItem::Materials, 1, "mc-folder", tr("Materials").to_string()) {
            let view = &super::material_view(app);
            let materials =
                std::iter::once((tr("Default").to_string(), view.shader)).chain(view.materials.iter().map(|material| (material.name.clone(), material.shader)));
            for (index, (name, shader)) in materials.enumerate() {
                if rows.branch(browser, SceneItem::Material(index), 2, "palette", name) {
                    for parameter in PARAMETERS.iter().filter(|parameter| parameter.applies_to(shader)) {
                        let Some(label) = super::Subject::input_label(parameter) else { continue };
                        let icon = if parameter.usage.is_some() { "mc-node-bitmap" } else { "mc-flow" };
                        rows.leaf(SceneItem::Input(index, parameter.id), 3, icon, tr(label).to_string());
                    }
                }
            }
        }

        rows
    }
}

impl DisplayOrder<SceneItem> for SceneRows {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> SceneItem {
        self.0[at].item
    }

    fn index_of(&self, key: &SceneItem) -> Option<usize> {
        self.0.iter().position(|row| &row.item == key)
    }

    fn depth(&self, at: usize) -> usize {
        self.0[at].depth
    }

    fn has_children(&self, at: usize) -> bool {
        self.0[at].open.is_some()
    }

    fn open(&self, at: usize) -> bool {
        self.0[at].open == Some(true)
    }
}

impl ItemSource<SceneItem> for SceneRows {}

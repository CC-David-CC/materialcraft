//! The scene hierarchy beside the 3D viewport.
use std::collections::BTreeSet;

use craft_behavior::{DisplayOrder, IconId, Selection, SelectionChange};
use craft_ui::contract::{ActivateOn, Bind, CollectionEvent, SelectMode};
use craft_ui::list::{List, ListRow};
use craft_ui::runtime::env::Env;
use egui::Ui;

use super::{Subject, scene_item::SceneItem, scene_rows::SceneRows};
use crate::{MaterialCraftApp, i18n::tr};

pub(super) struct SceneBrowser {
    pub(super) selected: Option<SceneItem>,
    pub(super) open: BTreeSet<SceneItem>,
}

impl Default for SceneBrowser {
    fn default() -> Self {
        Self { selected: None, open: BTreeSet::from([SceneItem::Root]) }
    }
}

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let rows = SceneRows::of(app);
    let selection = app.view3d.browser.selected.filter(|key| rows.index_of(key).is_some()).map_or_else(Selection::default, Selection::single);
    let tree = List::new(tr("Scene")).tree(true).select(SelectMode::Single).activate(ActivateOn::Click).selection(Bind::given(selection));
    let graphite = crate::appearance::is_graphite(&Env::of(ui));
    let out = crate::sidebar::tree(ui, tree, &rows, |at| {
        let row = &rows.0[at];
        let item = ListRow::new(row.name.clone()).icon(IconId::new(row.icon).into()).depth(row.depth);
        if let Some(open) = row.open { item.group(open).strong(!graphite) } else { item }
    });
    for event in out.events {
        match event {
            CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => {
                app.view3d.browser.selected = keys.last().copied();
            }
            CollectionEvent::Open(change) => {
                if change.open {
                    app.view3d.browser.open.insert(change.key);
                } else {
                    app.view3d.browser.open.remove(&change.key);
                }
            }
            CollectionEvent::Activate(key) => {
                app.view3d.browser.selected = Some(key);
                match key {
                    SceneItem::Camera => super::inspect(app, Subject::Camera),
                    SceneItem::Environment => super::inspect(app, Subject::Environment),
                    SceneItem::Light(index) => super::inspect(app, Subject::Point(index)),
                    SceneItem::Ambient => super::inspect(app, Subject::Ambient),
                    SceneItem::Mesh => {
                        super::navigation::select_mesh(app);
                        super::inspect(app, Subject::Mesh);
                    }
                    SceneItem::Input(index, id) => {
                        app.view3d.material_index = index;
                        super::inspect(app, Subject::MaterialInput(id));
                    }
                    SceneItem::Material(index) => {
                        app.view3d.material_index = index;
                        super::inspect(app, Subject::Material);
                    }
                    SceneItem::Root => super::inspect(app, Subject::Scene),
                    SceneItem::Object => super::inspect(app, Subject::Mesh),
                    SceneItem::Materials => super::inspect(app, Subject::Material),
                }
            }
            _ => {}
        }
    }
}

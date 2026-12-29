//! Commands shared by docked panel titles and individual floating graph views.

use super::{Dock, Panel, Workspace, permissions, validate};
pub(crate) use super::{panel_title_action::PanelTitleAction, panel_title_target::PanelTitleTarget};
use crate::{MaterialCraftApp, graph::view_tabs};
use craft_behavior::dock::{Action as LayoutAction, DockPlacement, DockSide, Location, Target as Destination, tree_panels};
use serde_json::{Value, json};
use std::sync::Arc;

/// Panel identity on both the dock and the detached window title.
pub(crate) fn glyph(target: PanelTitleTarget) -> &'static str {
    match target.panel() {
        Panel::Graph => "mc-graph",
        Panel::Explorer => "mc-tree",
        Panel::Library => "mc-folder",
        Panel::Properties => "mc-doc",
        Panel::View3d => "mc-cube",
        Panel::View2d => "mc-checker",
        Panel::Console => "code",
        Panel::History => "clock",
        Panel::Histogram => "mc-histogram",
        Panel::Information => "mc-info",
    }
}

pub(crate) fn is_pinned(app: &MaterialCraftApp, target: PanelTitleTarget) -> bool {
    match target {
        PanelTitleTarget::Graph(id) => app.view_tabs.pinned(id),
        PanelTitleTarget::Properties | PanelTitleTarget::Panel(Panel::Properties) => crate::properties::is_pinned(app),
        PanelTitleTarget::Panel(Panel::View2d) => crate::view2d::is_pinned(app),
        PanelTitleTarget::Panel(Panel::View3d) => crate::view3d::is_pinned(app),
        _ => false,
    }
}

pub(crate) fn is_floating(app: &MaterialCraftApp, target: PanelTitleTarget) -> bool {
    if let PanelTitleTarget::Graph(id) = target {
        return view_tabs::is_floating(app, id);
    }

    app.ui.dock.workspace.layout().floating.iter().any(|window| window.column.panels().any(|panel| *panel == target.panel()))
}

pub(crate) fn is_maximized(app: &MaterialCraftApp, target: PanelTitleTarget) -> bool {
    if let PanelTitleTarget::Graph(id) = target {
        if is_floating(app, target) {
            return view_tabs::maximized(app, id);
        }

        if view_tabs::docked_id(app) != Some(id) {
            return false;
        }
    }

    app.ui.dock.maximized.as_ref().is_some_and(|(shown, _)| *shown == target.panel())
}

fn is_open(app: &MaterialCraftApp, target: PanelTitleTarget) -> bool {
    if let PanelTitleTarget::Graph(id) = target {
        return app.view_tabs.contains(id) && (view_tabs::is_floating(app, id) || app.ui.dock.is_open(Panel::Graph));
    }

    app.ui.dock.is_open(target.panel())
}

impl Dock {
    pub(crate) fn hide_graph(&mut self) -> bool {
        self.title_placement(LayoutAction::close(Panel::Graph))
    }

    fn title_placement(&mut self, action: LayoutAction<Panel>) -> bool {
        let mut workspace = Workspace::clone(&self.workspace);
        let allowed = |panel: &Panel| permissions(panel).closable(true);
        if workspace.apply(action, false, allowed).is_err() || validate(&workspace).is_err() {
            return false;
        }

        self.maximized = None;
        self.workspace = Arc::new(workspace);
        true
    }

    fn redock_location(&self, panel: Panel) -> Location<Panel> {
        let docked = self.workspace.layout().root.iter().flat_map(tree_panels).copied().collect::<Vec<_>>();
        let saved = |id| self.workspace.floated().iter().chain(self.workspace.hidden()).find(|(p, _)| *p == id).map(|(_, place)| place.clone());
        let mut next = saved(panel).or_else(|| super::default_workspace().layout().location(&panel).ok());

        // Keep the split around its remaining members if the neighbour closed or floated too
        // Follow missing neighbours' saved places at most once per panel in case of cycles
        for _ in Panel::ALL {
            let Some(mut place) = next.filter(|place| place.floating.is_none()) else { break };
            let Some(anchor) = place.anchor else { break };
            place.sibling.retain(|p| docked.contains(p));
            if docked.contains(&anchor) {
                return place;
            }
            if let Some(&other) = place.sibling.first() {
                place.anchor = Some(other);
                return place;
            }
            next = saved(anchor);
        }

        // Console and History initially have no dock location
        Location::new(docked.first().copied(), DockPlacement::Split(DockSide::Bottom))
    }

    fn toggle_floating(&mut self, panel: Panel, floating: bool) -> bool {
        let action = if floating {
            LayoutAction::restore(panel, self.redock_location(panel))
        } else {
            const DEFAULT_ORIGIN: egui::Pos2 = egui::pos2(120.0, 120.0);
            let rect = self
                .bodies
                .iter()
                .find(|(p, _, _, _)| *p == panel)
                .map(|(_, _, _, rect)| *rect)
                .unwrap_or_else(|| egui::Rect::from_min_size(DEFAULT_ORIGIN, super::FLOAT_SIZE));
            LayoutAction::move_panel(panel, Destination::float(rect))
        };

        if self.title_placement(action) {
            self.focus(panel);
            return true;
        }

        false
    }
}

/// A last, empty graph tab can still host a title, but cannot provide a document to pin or detach.
pub(super) fn available(app: &MaterialCraftApp, target: PanelTitleTarget, action: PanelTitleAction) -> bool {
    use PanelTitleAction::{Pin, Undock};
    match (target, action) {
        (_, Pin) if is_pinned(app, target) => true,
        (PanelTitleTarget::Graph(id), Pin | Undock) => view_tabs::has_graph(app, id),
        (PanelTitleTarget::Properties | PanelTitleTarget::Panel(Panel::Properties), Pin) => crate::properties::PinnedProperties::capture(app).is_some(),
        (PanelTitleTarget::Panel(Panel::View2d), Pin) => app.session.graph().is_ok(),
        (PanelTitleTarget::Panel(panel), Pin) => panel == Panel::View3d,
        _ => true,
    }
}

pub(crate) fn invoke(app: &mut MaterialCraftApp, target: PanelTitleTarget, action: PanelTitleAction) -> bool {
    if !is_open(app, target) || !available(app, target, action) {
        return false;
    }

    let panel = target.panel();
    match action {
        PanelTitleAction::Pin => match target {
            PanelTitleTarget::Graph(id) => app.view_tabs.toggle_pin(id),
            PanelTitleTarget::Properties | PanelTitleTarget::Panel(Panel::Properties) => {
                let was = is_pinned(app, target);
                crate::properties::toggle_pin(app) != was
            }
            PanelTitleTarget::Panel(Panel::View2d) => {
                let was = is_pinned(app, target);
                crate::view2d::toggle_pin(app) != was
            }
            PanelTitleTarget::Panel(Panel::View3d) => {
                let was = is_pinned(app, target);
                crate::view3d::toggle_pin(app) != was
            }
            _ => false,
        },
        PanelTitleAction::Undock => {
            if let PanelTitleTarget::Graph(id) = target {
                return view_tabs::toggle_float(app, id);
            }

            let floating = is_floating(app, target);
            app.ui.dock.toggle_floating(panel, floating)
        }
        PanelTitleAction::Maximize => {
            if let PanelTitleTarget::Graph(id) = target {
                if !view_tabs::activate(app, id) {
                    return false;
                }

                if view_tabs::is_floating(app, id) {
                    return view_tabs::toggle_maximized(app, id);
                }
            }

            let dock = &mut app.ui.dock;
            if dock.maximized.as_ref().is_some_and(|(shown, _)| *shown != panel) {
                dock.maximized = None;
            }
            dock.hovered = Some(panel);
            dock.toggle_maximized();
            true
        }
        PanelTitleAction::Close => {
            if let PanelTitleTarget::Graph(id) = target {
                if view_tabs::multiple(app) {
                    return view_tabs::close(app, id);
                }

                if view_tabs::is_floating(app, id) {
                    view_tabs::toggle_float(app, id);
                }
            }
            crate::edit_commit::flush_pending_text(app);
            if !app.ui.dock.title_placement(LayoutAction::close(panel)) {
                return false;
            }

            if let Some((_, key, true)) = super::image_panels(app).into_iter().find(|(tool, ..)| *tool == panel) {
                app.run("view.2d", json!({key: false}));
            }
            if let PanelTitleTarget::Graph(id) = target
                && app.view_tabs.pinned(id)
            {
                app.view_tabs.toggle_pin(id);
            }

            true
        }
    }
}

/// The window API uses stable view IDs so an action can address an inactive graph tab.
pub(crate) fn request(app: &mut MaterialCraftApp, params: &Value) -> Result<Value, String> {
    let target = match params["panel"].as_str() {
        Some("graph") => {
            let id = match params.get("tab") {
                None => app.view_tabs.active_id(),
                Some(value) => value.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or("invalid graph tab")?,
            };
            PanelTitleTarget::Graph(id)
        }
        Some("properties") => PanelTitleTarget::Properties,
        Some("explorer") => PanelTitleTarget::Panel(Panel::Explorer),
        Some("library") => PanelTitleTarget::Panel(Panel::Library),
        Some("view2d") => PanelTitleTarget::Panel(Panel::View2d),
        Some("view3d") => PanelTitleTarget::Panel(Panel::View3d),
        Some("history") => PanelTitleTarget::Panel(Panel::History),
        Some("histogram") => PanelTitleTarget::Panel(Panel::Histogram),
        Some("information") => PanelTitleTarget::Panel(Panel::Information),
        Some("console") => PanelTitleTarget::Panel(Panel::Console),
        _ => return Err("unknown panel".into()),
    };

    let action = match params["action"].as_str() {
        Some("pin") => PanelTitleAction::Pin,
        Some("undock") => PanelTitleAction::Undock,
        Some("maximize") => PanelTitleAction::Maximize,
        Some("close") => PanelTitleAction::Close,
        _ => return Err("unknown panel title action".into()),
    };

    if !invoke(app, target, action) {
        return Err("this panel title action is unavailable".into());
    }

    Ok(json!({"open":is_open(app,target),"pinned":is_pinned(app,target),"floating":is_floating(app,target),"maximized":is_maximized(app,target)}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UiState;

    #[test]
    fn redocking_still_works_after_the_neighbour_closes_or_floats() {
        for action in [PanelTitleAction::Close, PanelTitleAction::Undock] {
            let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
            let explorer = PanelTitleTarget::Panel(Panel::Explorer);
            let library = PanelTitleTarget::Panel(Panel::Library);

            assert!(invoke(&mut app, explorer, PanelTitleAction::Undock));
            assert!(invoke(&mut app, library, action));
            assert!(invoke(&mut app, explorer, PanelTitleAction::Undock));

            assert!(is_open(&app, explorer) && !is_floating(&app, explorer));
            assert_eq!(is_open(&app, library), matches!(action, PanelTitleAction::Undock));
            assert_eq!(is_floating(&app, library), is_open(&app, library));
        }
    }

    #[test]
    fn pinned_graph_opens_survive_independent_floating_and_title_close() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.run("graph.duplicate", json!({"graph":0})).unwrap();
        app.run("graph.open", json!({"graph":0})).unwrap();
        let first = app.view_tabs.active_id();
        assert!(invoke(&mut app, PanelTitleTarget::Graph(first), PanelTitleAction::Pin));
        app.run("graph.open", json!({"graph":1})).unwrap();
        let second = app.view_tabs.active_id();
        assert_ne!(first, second);
        view_tabs::activate(&mut app, first);
        app.run("graph.open", json!({"graph":1})).unwrap();

        assert_eq!(app.view_tabs.active_id(), second);
        assert_eq!(view_tabs::tabs(&app).len(), 2);

        assert!(invoke(&mut app, PanelTitleTarget::Graph(first), PanelTitleAction::Undock));
        assert_eq!(view_tabs::floating_ids(&app), [first]);
        assert_eq!(view_tabs::docked_id(&app), Some(second));
        view_tabs::show_in(&mut app, first, false, |preview| assert_eq!(preview.session.graph, 0));
        assert_eq!(app.session.graph, 1);
        view_tabs::show_in(&mut app, first, true, |editor| {
            assert_eq!(editor.session.graph, 0);
            editor.run("graph.rename", json!({"name":"Detached graph"})).unwrap();
        });
        assert_eq!(app.session.pkg.graphs[0].name, "Detached graph");
        assert!(invoke(&mut app, PanelTitleTarget::Graph(second), PanelTitleAction::Close));
        assert_eq!(app.view_tabs.active_id(), first);
        assert!(app.ui.dock.graph_detached);
        assert!(invoke(&mut app, PanelTitleTarget::Graph(first), PanelTitleAction::Undock));
        assert!(app.ui.dock.is_open(Panel::Graph));
        assert!(invoke(&mut app, PanelTitleTarget::Graph(first), PanelTitleAction::Close));
        assert!(!app.ui.dock.is_open(Panel::Graph));
        assert!(app.session.modified);
        app.run("graph.open", json!({"graph":0})).unwrap();

        assert!(app.ui.dock.is_open(Panel::Graph));
        assert_eq!(app.session.pkg.graphs[0].name, "Detached graph");
    }
}

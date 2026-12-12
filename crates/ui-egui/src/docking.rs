//! The dock host: every panel (explorer, library, graph, 3D view, 2D view, properties, console,
//! history) is a tab that can be docked, tabbed, resized, floated and closed. craft-ui's dock area
//! (`craft_ui::patterns::dock::DockArea`) draws the frames, tab strips, floating windows and drop
//! previews and owns the gestures; this module names the panels, builds the default arrangement,
//! applies the dock's changes under the graph's rules and hosts the panel bodies.
//!
//! The graph is the central canvas: it stays docked, never takes tabs and is the only panel that
//! cannot close or float. The layout persists with `UiState` as a craft-behavior `Workspace`; a
//! layout that does not load or validate becomes the default.

use std::sync::Arc;

use craft_behavior::Axis as SplitAxis;
use craft_behavior::dock::{Action, DockPlacement, Layout, Location, Node, PanelState, Permissions, SplitSize};
use craft_host::target::WindowKind;
use craft_tracked::Tracked;
use craft_ui::contract::{Bind, BodyCx, SizeLimits};
use craft_ui::docking::{ColumnCards, DockConfig, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::tabs::PanelTabLook;
use egui::{Ui, vec2};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::MaterialCraftApp;
use crate::i18n::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Panel {
    Graph,
    Explorer,
    Library,
    View3d,
    View2d,
    Properties,
    Console,
    History,
}

/// Windows menu items and the panels they show or hide.
pub const VIEWS: [(&str, Panel); 7] = [
    ("ui.view.explorer", Panel::Explorer),
    ("ui.view.properties", Panel::Properties),
    ("ui.view.console", Panel::Console),
    ("ui.view.3d", Panel::View3d),
    ("ui.view.2d", Panel::View2d),
    ("ui.view.library", Panel::Library),
    ("ui.view.history", Panel::History),
];

/// The panel a Windows menu item toggles.
pub fn view_panel(id: &str) -> Option<Panel> {
    VIEWS.iter().find(|(v, _)| *v == id).map(|(_, p)| *p)
}

impl Panel {
    pub const ALL: [Panel; 8] =
        [Panel::Graph, Panel::Explorer, Panel::Library, Panel::View3d, Panel::View2d, Panel::Properties, Panel::Console, Panel::History];

    pub fn name(self) -> &'static str {
        match self {
            Panel::Graph => "Graph",
            Panel::Explorer => "Explorer",
            Panel::Library => "Library",
            Panel::View3d => "3D View",
            Panel::View2d => "2D View",
            Panel::Properties => "Properties",
            Panel::Console => "Console",
            Panel::History => "History",
        }
    }

    /// Where the panel floats when it has never been laid out: `[x, y, width, height]`, cascaded.
    fn float_rect(self) -> Option<[f32; 4]> {
        let slot = match self {
            Panel::Console => 0.0,
            Panel::History => 1.0,
            _ => return None,
        };
        Some([900.0, 120.0 + 50.0 * slot, 420.0, 320.0])
    }
}

/// The saved panel arrangement: craft-ui's workspace over MaterialCraft's panels.
pub type Workspace = craft_behavior::dock::Workspace<Panel>;

/// The graph never moves, floats, closes or takes tabs; panels dock beside it.
pub fn permissions(panel: &Panel) -> Permissions {
    if *panel == Panel::Graph { Permissions::PROTECTED.accepts_splits(true) } else { Permissions::default() }
}

fn tabs(panels: &[Panel]) -> Node<Panel> {
    Node::tabs(panels.to_vec(), 0)
}

fn split(axis: SplitAxis, ratio: f32, first: Node<Panel>, second: Node<Panel>) -> Node<Panel> {
    Node::split(axis, SplitSize::Ratio(ratio), first, second)
}

/// The default: explorer over library on the left; the graph over the 3D and 2D views in the
/// middle; properties on the right. Console and history are closed and open floating.
pub fn default_workspace() -> Workspace {
    use Panel::*;
    let left = split(SplitAxis::Y, 0.36, tabs(&[Explorer]), tabs(&[Library]));
    let views = split(SplitAxis::X, 0.5, tabs(&[View3d]), tabs(&[View2d]));
    let center = split(SplitAxis::Y, 0.52, tabs(&[Graph]), views);
    let root = split(SplitAxis::X, 0.15, left, split(SplitAxis::X, 0.8, center, tabs(&[Properties])));
    let mut hidden = Vec::new();
    for panel in Panel::ALL {
        if let Some([x, y, w, h]) = panel.float_rect() {
            let mut location = Location::new(None, DockPlacement::tab(None));
            location.floating = Some(egui::Rect::from_min_size(egui::pos2(x, y), vec2(w, h)));
            hidden.push((panel, location));
        }
    }
    Workspace::from_parts(Layout::new(Some(root), Vec::new()), hidden, Vec::new())
}

/// craft-behavior's checks plus the graph's: a saved or hand-edited file cannot hide, float,
/// group or collapse it.
pub fn validate(workspace: &Workspace) -> Result<(), String> {
    workspace.validate().map_err(|error| error.to_string())?;
    let layout = workspace.layout();
    if layout.floating.iter().any(|window| window.column.panels().any(|panel| *panel == Panel::Graph)) {
        return Err("The graph cannot float".into());
    }
    if workspace.hidden().iter().any(|(panel, _)| *panel == Panel::Graph) {
        return Err("The graph cannot be hidden".into());
    }
    let mut found = false;
    let mut nodes: Vec<&Node<Panel>> = layout.root.iter().collect();
    while let Some(node) = nodes.pop() {
        match node {
            Node::Split { first, second, .. } => {
                nodes.push(first);
                nodes.push(second);
            }
            Node::Tabs { panels, .. } if panels.contains(&Panel::Graph) => {
                if panels.len() != 1 {
                    return Err("The graph cannot share a tab group".into());
                }
                found = true;
            }
            Node::Stack { entries, .. } if entries.iter().any(|entry| entry.panel == Panel::Graph) => {
                return Err("The graph cannot be collapsed".into());
            }
            Node::Dock { columns, .. } if columns.iter().flat_map(|column| &column.groups).any(|group| group.panels.contains(&Panel::Graph)) => {
                return Err("The graph cannot be in a dock".into());
            }
            _ => {}
        }
    }
    if found { Ok(()) } else { Err("The panel layout must contain the graph".into()) }
}

// ---------------------------------------------------------------------------------------------
// The live dock

/// The dock layout (part of `UiState`; serialized as a craft-behavior `Workspace`).
#[derive(Clone, Debug)]
pub struct Dock {
    /// One `Arc` kept across frames, so the dock area sees a new revision only when the layout changed.
    workspace: Arc<Workspace>,
    /// A panel to bring in front of the other floating windows on the next pass.
    raise: Option<Panel>,
    // A narrow window shows a single panel without changing the saved workspace.
    compact_panel: Option<Panel>,
    /// A panel whose group takes key focus and shows its tab on the next pass.
    focus: Option<Panel>,
    /// What the dock reads of each panel; not saved.
    pub(crate) specs: Tracked<Specs>,
}

/// Each panel's label, limits and float size, as the dock reads them.
#[derive(Clone, Debug, Default, PartialEq, craft_ui::contract::PlainData)]
pub(crate) struct Specs {
    /// Each panel's tab text, in `Panel::ALL` order.
    labels: [String; 8],
}

impl PanelSpecs<Panel> for Specs {
    fn spec(&self, panel: &Panel) -> PanelSpec {
        let label = Panel::ALL.iter().position(|candidate| candidate == panel).and_then(|index| self.labels.get(index)).cloned().unwrap_or_default();
        let min = if *panel == Panel::Graph { vec2(240.0, 160.0) } else { vec2(120.0, 60.0) };
        // Every body is the app's own egui code, which must run once per pass.
        let spec = PanelSpec::new(label).limits(SizeLimits::at_least(min)).float_size(vec2(420.0, 320.0)).host_body();
        match panel {
            Panel::Graph | Panel::View2d | Panel::View3d => spec.window_kind(WindowKind::Document),
            Panel::History => spec.footer(),
            _ => spec,
        }
    }

    fn permissions(&self, panel: &Panel) -> Permissions {
        permissions(panel)
    }
}

impl Default for Dock {
    fn default() -> Self {
        Dock { workspace: Arc::new(default_workspace()), raise: None, compact_panel: None, focus: None, specs: Tracked::default() }
    }
}

impl PartialEq for Dock {
    fn eq(&self, other: &Self) -> bool {
        self.workspace == other.workspace
    }
}

impl Serialize for Dock {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.workspace.as_ref().serialize(s)
    }
}

impl<'de> Deserialize<'de> for Dock {
    /// Never fails: a layout that cannot be read or fails the graph's rules is the default.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Dock::from_value(Value::deserialize(d)?))
    }
}

impl Dock {
    /// The dock for a saved layout; the default when it is not a valid workspace.
    pub fn from_value(value: Value) -> Dock {
        let default = default_workspace();
        let loaded = serde_json::from_value::<Workspace>(value).ok();
        let Some(mut workspace) = loaded.filter(|w| validate(w).is_ok()) else { return Dock::default() };
        workspace.reconcile(|_| true, permissions, &default);
        if validate(&workspace).is_err() {
            return Dock::default();
        }
        Dock { workspace: Arc::new(workspace), raise: None, compact_panel: None, focus: None, specs: Tracked::default() }
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub(crate) fn is_compact(&self) -> bool {
        self.compact_panel.is_some()
    }

    pub fn is_open(&self, p: Panel) -> bool {
        self.compact_panel.map_or_else(|| self.workspace.layout().contains(&p), |panel| panel == p)
    }

    /// Open and the front tab of its group.
    pub fn is_visible(&self, p: Panel) -> bool {
        self.compact_panel.map_or_else(|| self.workspace.layout().panel_state(&p) == PanelState::Front, |panel| panel == p)
    }

    /// Puts the default layout back. It replaces the workspace instead of editing it, which ends a drag in progress.
    pub fn reset(&mut self) {
        let mut next = Workspace::clone(&self.workspace);
        next.replace(default_workspace());
        self.workspace = Arc::new(next);
        self.raise = None;
        self.focus = None;
    }

    /// Hide a visible panel, otherwise bring it up.
    pub fn toggle(&mut self, p: Panel) {
        if self.is_visible(p) { self.close(p) } else { self.focus(p) }
    }

    pub fn close(&mut self, p: Panel) {
        if let Some(panel) = &mut self.compact_panel {
            if *panel == p {
                *panel = Panel::Graph;
            }
            return;
        }
        let mut next = Workspace::clone(&self.workspace);
        match next.set_visible(p, false, None, false, permissions) {
            Ok(()) => self.workspace = Arc::new(next),
            Err(error) => log::warn!("panel {p:?} was not closed: {error}"),
        }
    }

    /// Open `p` (where it was when closed, else where it lives by default), bring it to the
    /// front and give its group key focus on the next pass.
    pub fn focus(&mut self, p: Panel) {
        if self.compact_panel.is_some() {
            self.compact_panel = Some(p);
            return;
        }
        let mut next = Workspace::clone(&self.workspace);
        match next.set_visible(p, true, None, false, permissions) {
            Ok(()) if validate(&next).is_ok() => {
                self.workspace = Arc::new(next);
                self.raise = Some(p);
                self.focus = Some(p);
            }
            Ok(()) => log::warn!("panel {p:?} was not opened: it would break the graph's rules"),
            Err(error) => log::warn!("panel {p:?} was not opened: {error}"),
        }
    }

    /// One change from the dock area. A change that is rejected, or that would break the graph's
    /// rules, leaves the layout as it was.
    fn apply(&mut self, action: Action<Panel>) {
        let mut next = Workspace::clone(&self.workspace);
        match next.apply(action, false, permissions) {
            Ok(_) if validate(&next).is_ok() => self.workspace = Arc::new(next),
            Ok(_) => log::warn!("a panel move would break the graph's rules"),
            Err(error) => log::warn!("a panel move was not applied: {error}"),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing

/// The tab text of `panel`: what it shows, where that has a name.
fn logical_label(app: &MaterialCraftApp, panel: Panel) -> String {
    match panel {
        Panel::Properties => crate::properties::title(app),
        Panel::Graph => app.session.graph().map(|g| format!("{} - {}", g.name, tr("Graph"))).unwrap_or_else(|_| tr("Graph").into()),
        Panel::View3d => format!("{} - {}", crate::view3d::scene_label(app), tr("3D View")),
        Panel::View2d => crate::view2d::title(app),
        p => tr(p.name()).to_string(),
    }
}

/// Draw the dock (graph and panels) into `ui`.
pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    if app.account_package() && ui.available_width() < 900.0 {
        let first = app.ui.dock.compact_panel.is_none();
        let mut selected = *app.ui.dock.compact_panel.get_or_insert(Panel::Graph);
        if first {
            app.ui.frame_all = true;
        }
        let blocked = crate::shell::modality::Modality::capture(app, &ctx).is_blocked();
        ui.add_enabled_ui(!blocked, |ui| {
            use craft_ui::contract::{Entry, Show as _};
            use craft_ui::pickers::Select;
            let panels: Vec<_> = Panel::ALL.into_iter().map(|panel| Entry::new(panel, tr(panel.name()))).collect();
            Select::new(tr("Panel"), Bind::bound(&mut selected), &panels).show(ui);
        });
        app.ui.dock.focus(selected);
        let area = ui.available_rect_before_wrap();
        ui.scope_builder(egui::UiBuilder::new().id_salt(("compact-panel", selected)).max_rect(area), |ui| {
            ui.set_clip_rect(area.intersect(ui.clip_rect()));
            panel_body(app, &selected, ui);
        });
        return;
    }
    if app.ui.dock.compact_panel.take().is_some() {
        app.ui.frame_all = true;
    }
    let labels = Panel::ALL.map(|panel| logical_label(app, panel));
    if app.ui.dock.specs.labels != labels {
        app.ui.dock.specs.edit(|specs| specs.labels = labels);
    }
    let config = DockConfig::default()
        .new_dock_zones(false)
        .title_bar_docks(false)
        // Mixed-case titles, as 0.4.1 set them; the caption face set them in capitals and clipped the long ones
        .tab_look(PanelTabLook::Pill)
        .column_cards(ColumnCards::All)
        // Screen captures through the control channel need floating panels inside the main window.
        .native_windows(app.control.is_none());
    // The area gets a clone of the layout and never writes it: every change goes through `Dock::apply`,
    // which holds the graph's rules. The specs leave `app` for the pass, as the bodies borrow it.
    let shown = Arc::clone(&app.ui.dock.workspace);
    let (focus, raise) = (app.ui.dock.focus.take(), app.ui.dock.raise.take());
    let specs = std::mem::take(&mut app.ui.dock.specs);
    let mut panels = Panels { app: &mut *app };
    let mut area = DockArea::new(tr("Panels"), Bind::given(Arc::clone(&shown)), &specs, &mut panels, config);
    if let Some(panel) = focus {
        area = area.focus(panel);
    }
    if let Some(panel) = raise {
        area = area.raise(panel);
    }
    // Every body is hosted egui code (`host_body`), and the dock fills behind a hosted body with egui's panel fill. egui's
    // visuals are not the theme's, so the fill takes the theme's panel surface; otherwise it is egui's own dark grey in
    // every theme, under lists and pages that paint no background of their own.
    let panel = craft_ui::runtime::env::Env::of(ui).tokens.tokens().color(craft_theme::ColorToken::SurfacePanel);
    ui.visuals_mut().panel_fill = craft_ui::style::rgba_color(panel);
    let output = area.show(ui);
    app.ui.dock.specs = specs;
    if let Some(error) = &output.error {
        log::warn!("docking: {error:?}");
    }
    for action in output.actions {
        app.ui.dock.apply(action);
    }
    for action in output.requested {
        app.ui.dock.apply(action);
    }
}

/// The panels' bodies for the dock area.
struct Panels<'a> {
    app: &'a mut MaterialCraftApp,
}

impl DockPanels<Panel> for Panels<'_> {
    fn body(&mut self, panel: &Panel, ui: &mut Ui, _cx: &mut BodyCx<'_>) {
        panel_body(self.app, panel, ui);
    }

    fn footer(&mut self, panel: &Panel, ui: &mut Ui, _cx: &mut BodyCx<'_>) {
        if *panel == Panel::History {
            crate::windows::history_footer(self.app, ui);
        }
    }
}

fn panel_body(app: &mut MaterialCraftApp, panel: &Panel, ui: &mut Ui) {
    match panel {
        Panel::Graph => crate::graph::show(app, ui),
        Panel::View3d => crate::view3d::show(app, ui),
        Panel::View2d => crate::view2d::show(app, ui),
        Panel::Explorer => crate::explorer::show(app, ui),
        Panel::Library => crate::library::show(app, ui),
        Panel::Properties => crate::properties::show(app, ui),
        Panel::Console => crate::windows::console(app, ui),
        Panel::History => crate::windows::history(app, ui),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_panel_navigation_preserves_the_desktop_workspace() {
        let mut dock = Dock::default();
        let layout = dock.workspace().clone();
        dock.compact_panel = Some(Panel::Graph);
        dock.toggle(Panel::Library);
        assert!(dock.is_visible(Panel::Library));
        assert!(!dock.is_open(Panel::Graph));
        dock.toggle(Panel::Library);
        assert!(dock.is_visible(Panel::Graph));
        dock.focus(Panel::Console);
        dock.close(Panel::Properties);
        assert!(dock.is_visible(Panel::Console));
        assert_eq!(dock.workspace(), &layout);
        let restored = Dock::from_value(serde_json::to_value(&dock).unwrap());
        assert_eq!(restored.workspace(), &layout);
        assert!(restored.compact_panel.is_none());
    }

    #[test]
    fn default_workspace_has_every_panel_and_is_valid() {
        let w = default_workspace();
        assert!(validate(&w).is_ok());
        for panel in Panel::ALL {
            assert!(w.layout().contains(&panel) || w.hidden().iter().any(|(p, _)| *p == panel), "{panel:?} is neither shown nor hidden");
        }
    }

    /// A panel a command shows comes in front of the floating windows on the next pass, and only then.
    #[test]
    fn a_focused_panel_is_raised_for_one_frame() {
        let mut app = crate::MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        app.ui.dock.focus(Panel::Properties);
        assert_eq!(app.ui.dock.raise, Some(Panel::Properties));

        let mut harness = egui_kittest::Harness::builder().with_size(egui::vec2(1600.0, 960.0)).build_eframe(|cc| {
            crate::MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
            app
        });
        harness.run_steps(2);

        assert_eq!(harness.state().ui.dock.raise, None);
    }

    /// A reset ends a tab drag in progress: it replaces the workspace, which moves its generation; edits keep it.
    #[test]
    fn only_a_reset_replaces_the_workspace() {
        let mut dock = Dock::default();
        let start = dock.workspace().generation();
        dock.focus(Panel::Console);
        dock.close(Panel::Library);
        assert_eq!(dock.workspace().generation(), start);
        dock.reset();
        assert_ne!(dock.workspace().generation(), start);
        assert_eq!(dock, Dock::default());
    }

    #[test]
    fn the_graph_stays_put_and_panels_come_back() {
        let mut dock = Dock::default();
        dock.close(Panel::Graph);
        assert!(dock.is_open(Panel::Graph));
        let before = dock.clone();
        for p in [Panel::Properties, Panel::Library, Panel::View3d] {
            dock.close(p);
            assert!(!dock.is_open(p));
            dock.focus(p);
            assert!(dock.is_visible(p), "{p:?}");
            assert_eq!(dock, before, "{p:?} came back elsewhere");
        }
        dock.focus(Panel::Console);
        assert!(dock.is_visible(Panel::Console));
        assert_eq!(serde_json::from_value::<Dock>(serde_json::json!([1, 2])).unwrap(), Dock::default());
    }
}

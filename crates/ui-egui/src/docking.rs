//! The dock host gives each panel its own frame. Panels can split the workspace and float.
//! Tabs within a graph switch documents. The craft-ui dock area
//! (`craft_ui::patterns::dock::DockArea`) draws the frames, tab strips, floating windows and drop
//! previews and owns the gestures; this module names the panels, builds the default arrangement,
//! applies the dock's changes under the graph's rules and hosts the panel bodies.
//!
//! The graph has a dedicated dock group. Its document views can also be detached individually.
//! The layout persists with `UiState` as a craft-behavior `Workspace`.

mod panel_title_action;
mod panel_title_target;
pub(crate) mod title_actions;
pub(crate) mod title_controls;

use std::sync::Arc;

use craft_behavior::Axis as SplitAxis;
use craft_behavior::dock::{Action, DockPlacement, DockSide, Layout, Location, Node, PanelState, Permissions, SplitSize};
use craft_host::target::WindowKind;
use craft_tracked::Tracked;
use craft_ui::contract::{Bind, BodyCx, ShowContainer as _, SizeLimits, ThemeScope};
use craft_ui::docking::{DockConfig, DockPanels, DockSource, GroupAt, HeaderPlace, PanelSpec, PanelSpecs, SourceKind};
use craft_ui::layout_components::Stack;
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
    Histogram,
    Information,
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
    pub const ALL: [Panel; 10] = [
        Panel::Graph,
        Panel::Explorer,
        Panel::Library,
        Panel::View3d,
        Panel::View2d,
        Panel::Properties,
        Panel::Console,
        Panel::History,
        Panel::Histogram,
        Panel::Information,
    ];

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
            Panel::Histogram => "Histogram",
            Panel::Information => "Image Information",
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

/// Panels dock beside one another. Craft uses these permissions for both drop previews and edits.
pub fn permissions(panel: &Panel) -> Permissions {
    if *panel == Panel::Graph { Permissions::PROTECTED.accepts_splits(true) } else { Permissions::default().accepts_tabs(false) }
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
    // Room for the Library's folder names and a column of previews, even in a compact workspace.
    const LEFT_DOCK_SHARE: f32 = 0.20;
    let left = split(SplitAxis::Y, 0.36, tabs(&[Explorer]), tabs(&[Library]));
    let views = split(SplitAxis::X, 0.5, tabs(&[View3d]), tabs(&[View2d]));
    let center = split(SplitAxis::Y, 0.52, tabs(&[Graph]), views);
    let root = split(SplitAxis::X, LEFT_DOCK_SHARE, left, split(SplitAxis::X, 0.8, center, tabs(&[Properties])));
    // The image tools start below the 2D view. Hidden anchors let either one open first.
    let mut image_row = Location::new(Some(View2d), DockPlacement::Split(DockSide::Bottom));
    image_row.size = Some(SplitSize::Ratio(0.6));
    let mut next_to_info = Location::new(Some(Information), DockPlacement::Split(DockSide::End));
    next_to_info.size = Some(SplitSize::Ratio(0.55));
    let mut hidden = vec![(Information, image_row), (Histogram, next_to_info)];
    for panel in Panel::ALL {
        if let Some([x, y, w, h]) = panel.float_rect() {
            let mut location = Location::new(None, DockPlacement::tab(None));
            location.floating = Some(egui::Rect::from_min_size(egui::pos2(x, y), vec2(w, h)));
            hidden.push((panel, location));
        }
    }
    Workspace::from_parts(Layout::new(Some(root), Vec::new()), hidden, Vec::new())
}

/// A saved graph slot is a dedicated docked group, or has a saved dock location for reopening.
pub fn validate(workspace: &Workspace) -> Result<(), String> {
    workspace.validate().map_err(|error| error.to_string())?;
    let layout = workspace.layout();
    if layout.floating.iter().any(|window| window.column.panels().any(|panel| *panel == Panel::Graph)) {
        return Err("The graph cannot float".into());
    }

    let mut found = workspace.hidden().iter().any(|(panel, location)| *panel == Panel::Graph && location.floating.is_none());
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

/// Older workspaces could share frames. A panel's location describes both its current
/// neighbours (including floating groups) and where a hidden or undocked panel returns.
fn has_panel_tabs(workspace: &Workspace) -> bool {
    let shared = |location: &Location<Panel>| {
        // A lone floating window uses an unanchored tab. Accordion entries have their own state.
        location.stack.is_none()
            && (location.closed_with.len() > 1
                || location.anchor.is_some() && matches!(location.placement, DockPlacement::Tab { .. } | DockPlacement::Split(DockSide::Center)))
    };
    let layout = workspace.layout();
    workspace.hidden().iter().chain(workspace.floated()).any(|(_, location)| shared(location))
        || layout.panels().into_iter().any(|panel| layout.location(panel).is_ok_and(|location| shared(&location)))
}

// ---------------------------------------------------------------------------------------------
// The live dock

/// The dock layout (part of `UiState`; serialized as a craft-behavior `Workspace`).
#[derive(Clone, Debug)]
pub struct Dock {
    /// One `Arc` kept across frames, so the dock area sees a new revision only when the layout changed.
    workspace: Arc<Workspace>,
    /// All graph documents are in floating views and their dock slot is temporarily vacant.
    pub(crate) graph_detached: bool,

    // Maximize changes only the presented layout. The saved workspace keeps its splits and tabs
    maximized: Option<(Panel, Arc<Workspace>)>,
    pub(crate) hovered: Option<Panel>,

    // Visible panel bodies from the last pass, including windows floating over another panel
    bodies: Vec<(Panel, egui::ViewportId, egui::LayerId, egui::Rect)>,
    graph_views: Vec<(usize, egui::LayerId, bool)>,
    /// In native child windows a header decorates the tab bounds reported by the previous window pass.
    group_tabs: Vec<DockSource<Panel>>,
    /// A panel to bring in front of the other floating windows on the next pass.
    raise: Option<Panel>,
    /// A panel whose group takes key focus and shows its tab on the next pass.
    focus: Option<Panel>,
    /// What the dock reads of each panel; not saved.
    pub(crate) specs: Tracked<Specs>,
}

/// Each panel's label, limits and float size, as the dock reads them.
#[derive(Clone, Debug, Default, PartialEq, craft_ui::contract::PlainData)]
pub(crate) struct Specs {
    /// Each panel's tab text, in `Panel::ALL` order.
    labels: [String; Panel::ALL.len()],
    /// The dock supplies each inactive panel tab's own Close part. Active tabs use the complete title buttons.
    inactive: [bool; Panel::ALL.len()],
}

pub(crate) const GRAPH_MIN_SIZE: egui::Vec2 = vec2(240.0, 160.0);
const PANEL_MIN_SIZE: egui::Vec2 = vec2(120.0, 60.0);
const FLOAT_SIZE: egui::Vec2 = vec2(420.0, 320.0);

impl PanelSpecs<Panel> for Specs {
    fn spec(&self, panel: &Panel) -> PanelSpec {
        let label = Panel::ALL.iter().position(|candidate| candidate == panel).and_then(|index| self.labels.get(index)).cloned().unwrap_or_default();
        let minimum = if *panel == Panel::Graph { GRAPH_MIN_SIZE } else { PANEL_MIN_SIZE };

        // Run each hosted egui body once per pass
        let spec = PanelSpec::new(label).swatch(None).limits(SizeLimits::at_least(minimum)).float_size(FLOAT_SIZE).host_body();
        match panel {
            Panel::Graph | Panel::View2d | Panel::View3d => spec.window_kind(WindowKind::Document),
            Panel::History => spec.footer(),
            _ => spec,
        }
    }

    fn permissions(&self, panel: &Panel) -> Permissions {
        let inactive = Panel::ALL.iter().position(|candidate| candidate == panel).is_some_and(|index| self.inactive[index]);
        permissions(panel).closable(inactive && *panel != Panel::Graph)
    }
}

impl Default for Dock {
    fn default() -> Self {
        Dock {
            workspace: Arc::new(default_workspace()),
            graph_detached: false,
            maximized: None,
            hovered: None,
            bodies: Vec::new(),
            graph_views: Vec::new(),
            group_tabs: Vec::new(),
            raise: None,
            focus: None,
            specs: Tracked::default(),
        }
    }
}

impl PartialEq for Dock {
    fn eq(&self, other: &Self) -> bool {
        self.workspace == other.workspace
    }
}

impl Serialize for Dock {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.graph_detached {
            let mut workspace = Workspace::clone(&self.workspace);
            if workspace.set_visible(Panel::Graph, true, None, false, permissions).is_ok() {
                return workspace.serialize(s);
            }
        }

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

        // The title can reopen the graph even though dock gestures protect its slot
        workspace.reconcile(|_| true, |panel| permissions(panel).closable(true), &default);
        if validate(&workspace).is_err() || has_panel_tabs(&workspace) {
            return Dock::default();
        }

        Dock { workspace: Arc::new(workspace), ..Dock::default() }
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub fn is_open(&self, p: Panel) -> bool {
        self.workspace.layout().contains(&p)
    }

    /// Open and the front tab of its group.
    pub fn is_visible(&self, p: Panel) -> bool {
        self.workspace.layout().panel_state(&p) == PanelState::Front
    }

    pub(crate) fn is_shown(&self, p: Panel) -> bool {
        self.maximized.as_ref().map_or_else(|| self.is_visible(p), |(shown, _)| *shown == p)
    }

    /// Resolve the press against the front layer even when the pointer just moved onto a panel
    pub(crate) fn panel_at(&self, ctx: &egui::Context, pos: egui::Pos2) -> Option<Panel> {
        self.hit(ctx, pos).map(|(panel, _)| panel)
    }

    pub(crate) fn graph_view_at(&self, ctx: &egui::Context, pos: egui::Pos2) -> Option<usize> {
        let (Panel::Graph, layer) = self.hit(ctx, pos)? else { return None };
        self.graph_views.iter().find(|(_, host, _)| *host == layer).map(|(id, _, _)| *id)
    }

    pub(crate) fn record_graph_view(&mut self, id: usize, ui: &Ui, detached: bool) {
        self.graph_views.push((id, ui.layer_id(), detached));
        if detached {
            let rect = ui.clip_rect().intersect(ui.available_rect_before_wrap());
            self.bodies.push((Panel::Graph, ui.ctx().viewport_id(), ui.layer_id(), rect));
            if ui.rect_contains_pointer(rect) {
                self.hovered = Some(Panel::Graph);
            }
        }
    }

    fn hit(&self, ctx: &egui::Context, pos: egui::Pos2) -> Option<(Panel, egui::LayerId)> {
        let viewport = ctx.viewport_id();
        let mut hits = self.bodies.iter().filter(|(_, window, _, rect)| *window == viewport && rect.contains(pos));
        let first = hits.next()?;
        let detached = |layer| self.graph_views.iter().any(|(_, host, floating)| *floating && *host == layer);
        let &(panel, _, layer, _) = if let Some(second) = hits.next() {
            // Canvases have their own child layers. Compare the hosting panels in paint order
            ctx.memory(|memory| {
                [first, second].into_iter().chain(hits).max_by_key(|(panel, _, layer, _)| {
                    let floating = detached(*layer) || self.workspace.layout().floating.iter().any(|window| window.column.panels().any(|p| p == panel));
                    (floating, memory.layer_ids().position(|id| id == *layer))
                })
            })?
        } else {
            first
        };

        (self.is_shown(panel) || detached(layer)).then_some((panel, layer))
    }

    #[cfg(test)]
    pub(crate) fn body_rect(&self, panel: Panel) -> Option<egui::Rect> {
        self.bodies.iter().find(|(shown, _, _, _)| *shown == panel).map(|(_, _, _, rect)| *rect)
    }

    /// Puts the default layout back. It replaces the workspace instead of editing it, which ends a drag in progress.
    pub fn reset(&mut self) {
        let mut next = Workspace::clone(&self.workspace);
        next.replace(default_workspace());
        self.workspace = Arc::new(next);
        if self.graph_detached {
            self.hide_graph();
        }

        self.maximized = None;
        self.raise = None;
        self.focus = None;
    }

    pub(crate) fn is_maximized(&self) -> bool {
        self.maximized.is_some()
    }

    pub(crate) fn toggle_maximized(&mut self) {
        if let Some((panel, _)) = self.maximized.take() {
            self.focus = Some(panel);
            return;
        }

        let panel = self.hovered.filter(|panel| self.is_visible(*panel)).unwrap_or(Panel::Graph);
        let mut layout = Workspace::clone(&self.workspace);
        layout.replace(Workspace::from_parts(Layout::new(Some(tabs(&[panel])), Vec::new()), Vec::new(), Vec::new()));
        self.maximized = Some((panel, Arc::new(layout)));
        self.focus = Some(panel);
    }

    /// Hide a visible panel, otherwise bring it up.
    pub fn toggle(&mut self, p: Panel) {
        self.maximized = None;
        if self.is_visible(p) { self.close(p) } else { self.focus(p) }
    }

    pub fn close(&mut self, p: Panel) {
        self.maximized = None;
        let mut next = Workspace::clone(&self.workspace);
        match next.set_visible(p, false, None, false, permissions) {
            Ok(()) => self.workspace = Arc::new(next),
            Err(error) => log::warn!("panel {p:?} was not closed: {error}"),
        }
    }

    /// Open `p` (where it was when closed, else where it lives by default), bring it to the
    /// front and give its group key focus on the next pass.
    pub fn focus(&mut self, p: Panel) {
        if self.reveal(p) {
            self.focus = Some(p);
        }
    }

    /// Show and raise a panel without transferring keyboard focus from the control that opened it.
    pub(crate) fn reveal(&mut self, p: Panel) -> bool {
        if p == Panel::Graph && self.graph_detached {
            return false;
        }

        if self.maximized.as_ref().is_some_and(|(shown, _)| *shown != p) {
            self.maximized = None;
        }

        let mut next = Workspace::clone(&self.workspace);
        match next.set_visible(p, true, None, false, permissions) {
            Ok(()) if validate(&next).is_ok() => {
                self.workspace = Arc::new(next);
                self.raise = Some(p);
                return true;
            }
            Ok(()) => log::warn!("panel {p:?} was not opened: it would break the graph's rules"),
            Err(error) => log::warn!("panel {p:?} was not opened: {error}"),
        }

        false
    }

    /// One change from the dock area. A change that is rejected, or that would break the graph's
    /// rules, leaves the layout as it was.
    fn apply(&mut self, action: Action<Panel>) {
        if self.maximized.is_some() {
            // Group ids belong to the temporary layout. Only a panel close also applies to the saved layout
            if let Action::Close { panel, .. } = action {
                self.close(panel);
            }
            return;
        }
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
        Panel::Graph => {
            let id = crate::graph::view_tabs::docked_id(app);
            crate::graph::view_tabs::tabs(app)
                .into_iter()
                .find(|(tab, _, _)| Some(*tab) == id)
                .map_or_else(|| tr("Graph").to_owned(), |(_, label, _)| crate::graph::tabs::title(&label))
        }
        // A CPU-only viewport already knows its renderer. Keep the tab width stable
        // when the first asynchronous frame arrives during an unrelated edit.
        Panel::View3d => match crate::view3d::renderer_label(app).or_else(|| (!app.viewport_gpu_available()).then_some("CPU ray tracer")) {
            Some(renderer) => format!("{} - {} - {}", crate::view3d::scene_label(app), tr(renderer), tr("3D View")),
            None => format!("{} - {}", crate::view3d::scene_label(app), tr("3D View")),
        },
        Panel::View2d => crate::view2d::title(app),
        p => tr(p.name()).to_string(),
    }
}

/// The toolbar and automation both set these flags through view.2d. A hidden tab
/// is still open. Do not activate it again on every paint or steal keyboard focus.
fn image_panels(app: &MaterialCraftApp) -> [(Panel, &'static str, bool); 2] {
    let view = &app.session.view2d;
    [(Panel::Information, "information", view.information), (Panel::Histogram, "histogram", view.histogram)]
}

fn sync_image_panels(app: &mut MaterialCraftApp) {
    for (panel, _, enabled) in image_panels(app) {
        if enabled != app.ui.dock.is_open(panel) {
            if enabled {
                app.ui.dock.reveal(panel);
            } else {
                app.ui.dock.close(panel);
            }
        }
    }
}

/// Draw the dock (graph and panels) into `ui`.
pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    sync_image_panels(app);
    title_controls::keyboard_navigation(ui.ctx());
    let (frame, body) = crate::appearance::dock_themes(ui, &app.ui.prefs);
    let room = ui.available_rect_before_wrap();
    let env = craft_ui::runtime::env::Env::of(ui);
    let margin = env.tokens.space.gap.tight.min(room.width() / 2.0);
    ui.painter().rect_filled(room, 0.0, craft_ui::style::rgba_color(env.tokens.color.surface.background));
    let room = room.shrink2(vec2(margin, 0.0));
    Stack::new().surface(craft_ui::style::SurfaceKind::Background).theme(frame).show_at_taking_room(ui, room, |ui, _| {
        workspace(app, ui, body.clone(), env.tokens.color.surface.panel);
    });
    crate::graph::tabs::floating(app, ui, &body);
}

fn workspace(app: &mut MaterialCraftApp, ui: &mut Ui, body_theme: ThemeScope, panel: craft_theme::Rgba) {
    let labels = Panel::ALL.map(|panel| logical_label(app, panel));
    let inactive = Panel::ALL.map(|panel| app.ui.dock.workspace.layout().panel_state(&panel) == PanelState::Open);
    if app.ui.dock.specs.labels != labels || app.ui.dock.specs.inactive != inactive {
        app.ui.dock.specs.edit(|specs| {
            specs.labels = labels;
            specs.inactive = inactive;
        });
    }

    let config = DockConfig::default()
        .new_dock_zones(false)
        .floating_grip(true)
        .title_bar_docks(true)
        .tab_close_buttons(true)
        // The app paints the panel name in capitals and keeps the subject's spelling.
        .tab_look(PanelTabLook::Underline)
        // Control captures need floating panels inside the main window
        .native_windows(app.control.is_none());
    // Only Dock::apply may change the layout so graph rules always hold
    let dock = &mut app.ui.dock;
    let shown = Arc::clone(dock.maximized.as_ref().map_or(&dock.workspace, |(_, layout)| layout));
    dock.hovered = None;
    dock.bodies.clear();
    dock.graph_views.clear();
    let (focus, raise) = (app.ui.dock.focus.take(), app.ui.dock.raise.take());
    let specs = std::mem::take(&mut app.ui.dock.specs);
    let docked_graphs = crate::graph::view_tabs::tabs(app)
        .into_iter()
        .filter(|(id, _, _)| !crate::graph::view_tabs::is_floating(app, *id))
        .map(|(id, label, _)| (id, label))
        .collect();
    // Hosted lists and pages inherit the panel fill from egui
    let panel_fill = craft_ui::style::rgba_color(panel);
    ui.visuals_mut().panel_fill = panel_fill;
    let mut panels = Panels { app: &mut *app, body_theme, panel_fill, docked_graphs, caption: None, grouped: Vec::new() };
    let mut area = DockArea::new(tr("Panels"), Bind::given(Arc::clone(&shown)), &specs, &mut panels, config);
    if let Some(panel) = focus {
        area = area.focus(panel);
    }

    if let Some(panel) = raise {
        area = area.raise(panel);
    }

    let output = area.show(ui);
    panels.paint_group_titles(ui, &output.sources);
    round_docks(ui, &panels.app.ui.dock);
    panels.app.ui.dock.group_tabs = output.sources.into_iter().filter(|s| matches!(s.kind, SourceKind::Tab(_))).collect();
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
    // A close from the dock context menu or window manager must also release
    // the toolbar toggle. A new toolbar request this pass takes effect next pass.
    for (panel, key, enabled) in image_panels(app) {
        if enabled && shown.layout().contains(&panel) && !app.ui.dock.is_open(panel) {
            app.run("view.2d", serde_json::json!({key: false}));
        }
    }
}

/// egui clips to rectangles. Mask just the four corners after the panel contents, leaving
/// the dock's own splitter, title and drag targets at their full rectangular bounds.
fn round_docks(ui: &Ui, dock: &Dock) {
    let env = craft_ui::runtime::env::Env::of(ui);
    let radius = env.tokens.shape.radius.panel;
    if radius <= 0.0 {
        return;
    }

    let color = craft_ui::style::rgba_color(env.tokens.color.surface.background);
    let viewport = ui.ctx().viewport_id();
    for &(_, id, layer, body) in &dock.bodies {
        if id != viewport || !body.is_positive() || layer != ui.layer_id() {
            continue;
        }

        let rect = body.with_min_y(body.top() - env.tokens.size.panel_header);
        let rect = title_controls::pixel_rect(ui, layer, rect);
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_stroke(rect, radius, egui::Stroke::new(radius, color), egui::StrokeKind::Outside);
    }
}

/// The panels' bodies for the dock area.
struct Panels<'a> {
    app: &'a mut MaterialCraftApp,
    body_theme: ThemeScope,
    panel_fill: egui::Color32,
    docked_graphs: Vec<(usize, String)>,
    caption: Option<(Panel, egui::Rect)>,
    grouped: Vec<(Panel, egui::LayerId, bool)>,
}

impl Panels<'_> {
    fn paint_group_titles(&self, ui: &Ui, tabs: &[DockSource<Panel>]) {
        for source in tabs {
            let SourceKind::Tab(panel) = source.kind else { continue };
            if source.viewport != ui.ctx().viewport_id() {
                continue;
            }

            let Some(&(_, layer, active)) = self.grouped.iter().find(|(p, _, _)| *p == panel) else { continue };
            let target = if panel == Panel::Properties { title_actions::PanelTitleTarget::Properties } else { title_actions::PanelTitleTarget::Panel(panel) };
            let focused = craft_ui::runtime::access::focused_node(ui.ctx()) == Some(source.id);
            title_controls::grouped_heading(ui, layer, target, &logical_label(self.app, panel), source.rect, active, focused);
        }
    }
}

impl DockPanels<Panel> for Panels<'_> {
    fn group_view(&mut self, panels: &[Panel], _active: usize, ui: &mut Ui, at: GroupAt, cx: &mut BodyCx<'_>) -> Option<f32> {
        self.caption = None;
        if panels != [Panel::Graph] || self.docked_graphs.len() < 2 {
            if let ([panel], GroupAt::Show(rect)) = (panels, at) {
                let sizes = craft_ui::docking::DockSizes::of_scope(ui);
                let h = sizes.strip;
                let dock = &self.app.ui.dock;
                let shown = dock.maximized.as_ref().map_or(&dock.workspace, |(_, layout)| layout);
                // A lone floating panel shares its caption with the window's drag grip.
                // Stacked windows retain their separate group tabs.
                if shown.layout().floating.iter().any(|window| {
                    !window.column.iconic && matches!(window.column.groups.as_slice(), [group] if !group.minimized && group.panels.as_slice() == [*panel])
                }) {
                    let top = rect.top() - sizes.title_row;
                    let title = egui::Rect::from_min_size(egui::pos2(rect.left(), top), vec2(rect.width(), h));
                    self.caption = Some((*panel, title));
                    let mut body = rect.with_min_y(title.bottom().max(rect.top()));
                    if *panel == Panel::History {
                        body.max.y = (body.bottom() - h).max(body.top());
                        let mut footer = ui.new_child(egui::UiBuilder::new().id_salt("history footer").max_rect(rect.with_min_y(body.bottom())));
                        self.footer(panel, &mut footer, cx);
                    }
                    let mut view = ui.new_child(egui::UiBuilder::new().id_salt("floating body").max_rect(body));
                    view.shrink_clip_rect(body);
                    self.body(panel, &mut view, cx);
                    return Some(rect.height());
                }
                self.caption = Some((*panel, egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), (rect.top() + h).min(rect.bottom())))));
            }
            return None;
        }

        let GroupAt::Show(rect) = at else { return None };
        let id = crate::graph::view_tabs::docked_id(self.app)?;
        ui.painter().rect_filled(rect, 0.0, ui.visuals().panel_fill);
        crate::graph::tabs::strip(self.app, ui, &self.docked_graphs, id);

        // Match the document body by using the rest of the dock group
        let mut body = ui.new_child(egui::UiBuilder::new().id_salt("graph body").max_rect(ui.available_rect_before_wrap()));
        self.body(&Panel::Graph, &mut body, cx);
        Some(rect.height())
    }

    fn group_header(&mut self, panels: &[Panel], active: usize, ui: &mut Ui, _cx: &mut BodyCx<'_>) {
        if panels.len() == 1 {
            return;
        }

        self.grouped.extend(panels.iter().enumerate().map(|(index, &panel)| (panel, ui.layer_id(), index == active)));
        let Some(&panel) = panels.get(active) else { return };
        let target = match panel {
            Panel::Graph => {
                let Some(id) = crate::graph::view_tabs::docked_id(self.app) else { return };
                title_actions::PanelTitleTarget::Graph(id)
            }
            Panel::Properties => title_actions::PanelTitleTarget::Properties,
            _ => title_actions::PanelTitleTarget::Panel(panel),
        };

        let title = logical_label(self.app, panel);
        let room = ui.max_rect();
        if let (Some(action), _) = title_controls::trailing(self.app, ui, target, &title, room) {
            title_actions::invoke(self.app, target, action);
        }
    }

    fn header_place(&self, _panels: &[Panel], _active: usize) -> HeaderPlace {
        HeaderPlace::end(0.65)
    }

    fn body(&mut self, panel: &Panel, ui: &mut Ui, _cx: &mut BodyCx<'_>) {
        if ui.ctx().viewport_id() != egui::ViewportId::ROOT {
            self.paint_group_titles(ui, &self.app.ui.dock.group_tabs);
        }

        let app = &mut *self.app;
        if let Some((caption, rect)) = self.caption.take()
            && caption == *panel
        {
            let target = match panel {
                Panel::Graph => crate::graph::view_tabs::docked_id(app).map(title_actions::PanelTitleTarget::Graph),
                Panel::Properties => Some(title_actions::PanelTitleTarget::Properties),
                _ => Some(title_actions::PanelTitleTarget::Panel(*panel)),
            };

            if let Some(target) = target {
                let title = logical_label(app, *panel);
                let focus = craft_ui::runtime::access::focused_node(ui.ctx());
                let focused = app.ui.dock.group_tabs.iter().any(|source| matches!(source.kind, SourceKind::Tab(p) if p == *panel) && Some(source.id) == focus);
                title_controls::caption(app, ui, target, &title, rect, focused);
            }
        }

        app.ui.dock.bodies.push((*panel, ui.ctx().viewport_id(), ui.layer_id(), ui.clip_rect().intersect(ui.max_rect())));

        // Include the canvas child layer when checking for the pointer
        if ui.rect_contains_pointer(ui.max_rect())
            || app.ui.dock.hovered.is_none() && ui.ctx().pointer_hover_pos().is_some_and(|pos| ui.clip_rect().contains(pos) && ui.max_rect().contains(pos))
        {
            app.ui.dock.hovered = Some(*panel);
        }

        // A floating window inherits the title rail's fill, exposed through transparent lists
        if title_actions::is_floating(app, title_actions::PanelTitleTarget::Panel(*panel)) {
            ui.visuals_mut().panel_fill = self.panel_fill;
            ui.painter().rect_filled(ui.max_rect(), 0.0, self.panel_fill);
        }

        let start = paint_start(ui);
        Stack::new().theme(self.body_theme.clone()).show_at(ui, ui.max_rect(), |ui, _| match panel {
            Panel::Graph => {
                if let Some(id) = crate::graph::view_tabs::docked_id(app) {
                    crate::graph::tabs::canvas(app, ui, id);
                }
            }
            Panel::View3d => crate::view3d::show(app, ui),
            Panel::View2d => crate::view2d::show_docked(app, ui),
            Panel::Histogram => crate::view2d::show_histogram(app, ui),
            Panel::Information => crate::view2d::show_information(app, ui),
            Panel::Explorer => crate::explorer::show(app, ui),
            Panel::Library => crate::library::show(app, ui),
            Panel::Properties => crate::properties::show(app, ui),
            Panel::Console => crate::windows::console(app, ui),
            Panel::History => crate::windows::history(app, ui),
        });
        style_scrollbars(ui, start);
    }

    fn footer(&mut self, panel: &Panel, ui: &mut Ui, _cx: &mut BodyCx<'_>) {
        if *panel == Panel::History {
            crate::windows::history_footer(self.app, ui);
        }
    }
}

fn paint_start(ui: &Ui) -> usize {
    let layer = ui.layer_id();
    ui.ctx().graphics(|layers| layers.get(layer).map_or(0, |list| list.next_idx().0))
}

/// Match only a track followed by its contained thumb, leaving the dock surface visible
/// through the track. Keep the original width, hit area and hover and drag feedback.
fn style_scrollbars(ui: &Ui, start: usize) {
    use craft_ui::style::{ScrollBarRest, StyleCx, rgba_color};
    use egui::{Shape, layers::ShapeIdx};
    let env = craft_ui::runtime::env::Env::of(ui);
    if !crate::appearance::is_graphite(&env) || craft_ui::runtime::measure::active(ui.ctx()) {
        return;
    }

    // Craft adjusts the resting thumb's contrast against its own track. Resolve that
    // look once per theme so every dock can recognize it on a transparent track.
    let cx = StyleCx::of_env(ui.ctx(), &env);
    let key = egui::Id::unique(("dock-scrollbar", env.tokens.key(), cx.env::<ScrollBarRest>()));
    let (width, track_fill, thumb_fill) = ui.data_mut(|data| {
        *data.get_temp_mut_or_insert_with(key, || {
            let look = cx.scroll_bar();
            (look.thickness, look.track.off.rest.egui(), look.thumb.off.rest.egui())
        })
    });
    let grip = rgba_color(env.tokens.color.line.grip);
    let bar = |shape: &Shape| match shape {
        Shape::Rect(r) if r.rect.size().min_elem() == width && r.corner_radius == egui::CornerRadius::from(width * 0.5) => Some(r.rect),
        _ => None,
    };
    let track = |shape: &Shape| match shape {
        Shape::Rect(r) if r.fill == track_fill => bar(shape),
        _ => None,
    };
    let brighten = |shape: &mut Shape| {
        if let Shape::Rect(r) = shape
            && r.fill == thumb_fill
        {
            r.fill = grip;
        }
    };

    let layer = ui.layer_id();
    ui.ctx().graphics_mut(|layers| {
        let Some(list) = layers.get_mut(layer) else { return };
        let mut pending: Option<egui::Rect> = None;
        for i in start..list.next_idx().0 {
            let mut matched = false;
            list.mutate_shape(ShapeIdx(i), |part| {
                if let Some(rect) = pending.take()
                    && bar(&part.shape).is_some_and(|thumb| rect.contains_rect(thumb))
                {
                    brighten(&mut part.shape);
                    matched = true;
                } else if let Shape::PaintChunk(items) = &mut part.shape {
                    // A cached panel replays both shapes together. Copy only chunks containing a bar.
                    for j in 1..items.len() {
                        if let Some(rect) = track(&items[j - 1].shape)
                            && bar(&items[j].shape).is_some_and(|thumb| rect.contains_rect(thumb))
                        {
                            let slice = Arc::make_mut(items);
                            slice[j - 1].shape = Shape::Noop;
                            brighten(&mut slice[j].shape);
                        }
                    }
                } else {
                    pending = track(&part.shape);
                }
            });
            if matched {
                list.reset_shape(ShapeIdx(i - 1));
            }
        }
    });
}

/// The splitter's generous drag target overlaps its neighbours. Give the collection its own
/// clipped layer so a press on the edge of its scrollbar belongs to the collection. Keep the
/// parent UI for command scope, focus, theme and accessibility.
pub(crate) fn list_body<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let rect = ui.available_rect_before_wrap().intersect(ui.clip_rect());
    let parent = ui.layer_id();
    let id = ui.scope_id().with("dock collection");
    let layer = egui::LayerId::new(parent.order, id);
    if !rect.is_positive() || craft_ui::runtime::measure::active(ui.ctx()) {
        // Keep the child scope and layer identical between measurement and painting.
        return contents(&mut ui.new_child(egui::UiBuilder::new().layer_id(layer)));
    }
    let ctx = ui.ctx().clone();
    ctx.set_sublayer(parent, layer);
    egui::Area::new(id)
        .order(parent.order)
        .fixed_pos(rect.min)
        .default_size(rect.size())
        .constrain(false)
        .movable(false)
        .sense(egui::Sense::hover())
        .show(&ctx, |area| {
            area.set_min_size(rect.size());
            let mut list = ui.new_child(egui::UiBuilder::new().layer_id(layer).max_rect(rect));
            list.shrink_clip_rect(rect);
            let start = paint_start(&list);
            let result = contents(&mut list);
            style_scrollbars(&list, start);
            result
        })
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overflow_window(scale: f32) -> egui_kittest::Harness<'static, MaterialCraftApp> {
        use materialcraft_engine::core::{Graph, Package};

        let mut package = Package::new("Scrolling");
        for i in 0..40 {
            package.graphs.push(Graph::new(&format!("Surface{i:02}")));
        }
        let mut app = MaterialCraftApp::headless(materialcraft_engine::Session::new(package), crate::UiState::default());
        app.ui.library_category = "Atomic nodes".into();
        let mut h = egui_kittest::Harness::builder().with_pixels_per_point(scale).with_size(vec2(1600.0, 960.0)).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
            app
        });
        h.run_steps(6);
        h
    }

    #[test]
    fn detached_graph_body_meets_the_title_without_a_window_gap() {
        use egui_kittest::kittest::Queryable;

        let mut h = overflow_window(1.0);
        let graph = title_actions::PanelTitleTarget::Graph(h.state().view_tabs.active_id());
        assert!(title_actions::invoke(h.state_mut(), graph, title_actions::PanelTitleAction::Undock));
        h.run_steps(6);

        let title = h.get_by_label(tr("Graph tabs")).rect();
        let body = h.state().ui.dock.body_rect(Panel::Graph).unwrap();
        assert!((body.top() - title.bottom()).abs() < 1.0 / h.ctx.pixels_per_point(), "{body:?} below {title:?}");
    }

    // Find the full resting thumb at the current density, independent of toolbar height and row count
    fn idle_thumb(h: &egui_kittest::Harness<'_, MaterialCraftApp>, body: egui::Rect) -> egui::Rect {
        fn find(shape: &egui::Shape, body: egui::Rect, thickness: f32) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, body, thickness)),
                egui::Shape::PaintChunk(shapes) => shapes.iter().find_map(|s| find(&s.shape, body, thickness)),
                egui::Shape::Rect(r) => {
                    let rect = r.rect;
                    let edge = body.right() - rect.right();
                    (body.contains(rect.center())
                        && (-0.5..=8.0).contains(&edge)
                        && (rect.width() - thickness).abs() < 0.1
                        && rect.height() >= 15.0
                        && rect.height() < body.height() * 0.65
                        && r.fill.a() > 0)
                        .then_some(rect)
                }
                _ => None,
            }
        }
        let thickness = craft_ui::style::StyleCx::with_root(&h.ctx, |cx| cx.scroll_bar().thickness);
        h.output().shapes.iter().find_map(|s| find(&s.shape, body, thickness)).unwrap_or_else(|| panic!("No resting thumb in {body:?}"))
    }

    fn drag_in_dock(h: &mut egui_kittest::Harness<'_, MaterialCraftApp>, from: egui::Pos2) {
        let button = |pos, pressed| egui::Event::PointerButton { pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE };
        let to = from + vec2(24.0, 42.0);
        h.event(egui::Event::PointerMoved(from));
        h.run_steps(2);
        h.event(button(from, true));
        h.step();
        for i in 1..=6 {
            h.event(egui::Event::PointerMoved(from.lerp(to, i as f32 / 6.0)));
            h.step();
        }
        h.event(button(to, false));
        h.run_steps(2);
        h.event(egui::Event::PointerMoved(egui::pos2(800.0, 10.0)));
        h.run_steps(4);
    }

    fn assert_scrolls(
        h: &mut egui_kittest::Harness<'_, MaterialCraftApp>,
        inset: f32,
        bounds: impl Fn(&egui_kittest::Harness<'_, MaterialCraftApp>) -> egui::Rect,
    ) {
        let before = bounds(h);
        let thumb = idle_thumb(h, before);
        // Probe the same track locations regardless of the resting thumb width.
        let press = thumb.right_center() - vec2(1.0 + inset, 0.0);
        assert!(thumb.contains(press), "Press at {press:?} missed the visible thumb {thumb:?}");
        drag_in_dock(h, press);
        let after = bounds(h);

        assert!((after.width() - before.width()).abs() < 1.0, "Resized from {before:?} to {after:?}, thumb {thumb:?}, press {press:?}");

        let moved = idle_thumb(h, after);
        assert!(moved.top() > thumb.top() + 5.0, "Thumb stayed at {thumb:?} -> {moved:?}, press {press:?}");
    }

    fn scroll_panel(panel: Panel, inset: f32, scale: f32) {
        assert_scrolls(&mut overflow_window(scale), inset, |h| h.state().ui.dock.body_rect(panel).unwrap());
    }

    #[test]
    fn explorer_visible_thumb_scrolls() {
        scroll_panel(Panel::Explorer, 0.0, 1.0);
    }

    #[test]
    fn library_visible_thumb_scrolls() {
        scroll_panel(Panel::Library, 0.0, 1.0);
    }

    #[test]
    fn library_list_thumb_scrolls() {
        let mut h = overflow_window(1.0);
        // Compact list rows fit many more entries than the tile grid. Keep enough overflow for a full drag.
        h.state_mut().ui.library_category = "Filters".into();
        h.state_mut().ui.prefs.library_list = true;
        h.run_steps(6);
        assert_scrolls(&mut h, 0.0, |h| h.state().ui.dock.body_rect(Panel::Library).unwrap());
    }

    #[test]
    fn library_category_thumb_scrolls_beside_the_inner_divider() {
        use egui_kittest::kittest::{By, Queryable};

        // Overflow the tree but keep Blurs visible on both sides of the drag
        let mut h = overflow_window(1.0);
        h.state_mut().ui.library_expanded.extend([String::from("Filters"), String::from("Functions")]);
        h.run_steps(6);
        let tree = By::new().label(tr("Library categories"));
        let row = By::new().role(egui::accesskit::Role::TreeItem).label(tr("Blurs"));
        let before = h.get(tree.clone()).rect();
        let blurs = h.get(row.clone()).rect();

        // Measure row movement from a drag on the thumb at the top right
        let press = before.right_top() + vec2(-1.0, blurs.height() * 0.5);
        drag_in_dock(&mut h, press);
        let after = h.get(tree).rect();
        let moved = h.get(row).rect();

        assert!((after.width() - before.width()).abs() < 1.0, "Resized from {before:?} to {after:?}, press {press:?}");
        assert!(moved.top() < blurs.top() - 5.0, "Blurs stayed at {blurs:?} -> {moved:?}, press {press:?}");
    }

    #[test]
    fn explorer_visible_thumb_scrolls_at_125_percent() {
        scroll_panel(Panel::Explorer, 0.0, 1.25);
    }

    #[test]
    fn library_visible_thumb_scrolls_at_125_percent() {
        scroll_panel(Panel::Library, 0.0, 1.25);
    }

    #[test]
    fn explorer_inner_track_scrolls() {
        scroll_panel(Panel::Explorer, 4.0, 1.0);
    }

    #[test]
    fn library_inner_track_scrolls() {
        scroll_panel(Panel::Library, 4.0, 1.0);
    }

    #[test]
    fn left_divider_resizes_the_panel() {
        let mut h = overflow_window(1.0);
        let before = h.state().ui.dock.body_rect(Panel::Explorer).unwrap();
        let graph = h.state().ui.dock.body_rect(Panel::Graph).unwrap();
        assert!(graph.left() > before.right(), "No room for a divider between {before:?} and {graph:?}");
        drag_in_dock(&mut h, egui::pos2((before.right() + graph.left()) * 0.5, before.center().y));
        let after = h.state().ui.dock.body_rect(Panel::Explorer).unwrap();

        assert!(after.width() > before.width() + 5.0, "{before:?} -> {after:?}");
    }

    #[test]
    fn image_tools_can_open_in_either_order_detach_and_close_independently() {
        use title_actions::{PanelTitleAction, PanelTitleTarget, invoke, is_floating};
        let histogram = PanelTitleTarget::Panel(Panel::Histogram);
        for (first, second) in [(Panel::Histogram, Panel::Information), (Panel::Information, Panel::Histogram)] {
            let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
            let (_, key, _) = image_panels(&app).into_iter().find(|(panel, ..)| *panel == first).unwrap();
            app.run("view.2d", serde_json::json!({key: true})).unwrap();
            sync_image_panels(&mut app);
            assert!(app.ui.dock.is_visible(first) && app.ui.dock.is_visible(Panel::View2d));
            assert!(!app.ui.dock.is_open(second));
            app.run("view.2d", serde_json::json!({"information": true, "histogram": true})).unwrap();
            sync_image_panels(&mut app);
            assert!(app.ui.dock.is_visible(first) && app.ui.dock.is_visible(second));
            assert!(invoke(&mut app, histogram, PanelTitleAction::Undock));
            assert!(is_floating(&app, histogram));
            assert!(invoke(&mut app, histogram, PanelTitleAction::Undock));
            assert!(!is_floating(&app, histogram));
            assert!(invoke(&mut app, histogram, PanelTitleAction::Close));
            sync_image_panels(&mut app);
            assert!(app.session.view2d.information && app.ui.dock.is_visible(Panel::Information));
            assert!(!app.session.view2d.histogram && !app.ui.dock.is_open(Panel::Histogram));

            // Deleting the last graph leaves the open image tools available to close.
            app.run("graph.delete", serde_json::json!({"graph": 0})).unwrap();
            assert!(invoke(&mut app, PanelTitleTarget::Panel(Panel::Information), PanelTitleAction::Close));
            sync_image_panels(&mut app);
            assert!(!app.session.view2d.information && !app.ui.dock.is_open(Panel::Information));
        }
    }

    #[test]
    fn default_workspace_has_every_panel_and_is_valid() {
        let w = default_workspace();
        assert!(validate(&w).is_ok());
        for panel in Panel::ALL {
            assert!(w.layout().contains(&panel) || w.hidden().iter().any(|(p, _)| *p == panel), "{panel:?} is neither shown nor hidden");
        }
    }

    #[test]
    fn loading_a_tabbed_workspace_resets_only_the_panel_layout() {
        use Panel::{Explorer, Library};
        use craft_behavior::dock::Target;

        let load = |workspace: &Workspace| {
            let state: crate::UiState = serde_json::from_value(serde_json::json!({"dock": workspace, "librarySearch": "stone"})).unwrap();
            assert_eq!(state.library_search, "stone");
            state.dock
        };
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), vec2(400.0, 300.0));
        let mut tabbed = default_workspace();
        tabbed.apply(Action::move_beside(Library, Explorer, DockPlacement::tab(None)), false, |_| Permissions::default()).unwrap();
        assert_eq!(load(&tabbed), Dock::default());
        for action in [Action::close(Library), Action::float(Library, rect), Action::move_panel(Library, Target::float(rect))] {
            let mut saved = tabbed.clone();
            saved.apply(action, false, |_| Permissions::default()).unwrap();
            assert_eq!(load(&saved), Dock::default());
        }

        let mut compatible = Dock::default();
        compatible.apply(Action::float(Library, rect));
        compatible.close(Explorer);
        assert!(compatible.is_visible(Library) && !compatible.is_open(Explorer));
        assert_eq!(load(compatible.workspace()), compatible);
    }

    #[test]
    fn a_floating_view_gets_the_press_over_the_graph_even_before_hover_updates() {
        use crate::gesture::{Button, Pointer};
        let mut app = crate::MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        // The 2D viewport has no bounds until an image is ready
        let graph = app.session.graph_mut().unwrap();
        graph.size = [5; 2];
        app.session.view2d.node = Some(graph.add_node("uniform", [0.0; 2]));
        app.session.cook();
        app.control = Some(craft_automation::ControlChannel::new(std::sync::mpsc::channel().1));
        app.ui.dock.apply(Action::float(Panel::View2d, egui::Rect::from_min_size(egui::pos2(440.0, 120.0), vec2(400.0, 290.0))));
        app.ui.prefs.pointer_shortcuts.insert("node.add.node:blur".into(), vec![Pointer::plain(Button::Middle)]);
        let mut h = egui_kittest::Harness::builder().with_size(vec2(1600.0, 960.0)).build_eframe(|cc| {
            crate::MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
            app
        });
        h.run_steps(5);
        let overlap = h.state().graph.view.intersect(h.state().view2d.viewport);
        assert!(overlap.is_positive());
        let pos = overlap.center();
        assert_eq!(h.state().ui.dock.panel_at(&h.ctx, pos), Some(Panel::View2d));
        let count = h.state().session.graph().unwrap().nodes.len();
        h.input_mut().events.push(egui::Event::PointerMoved(pos));
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Middle, pressed, modifiers: egui::Modifiers::NONE });
            h.run_steps(2);
        }
        assert_eq!(h.state().session.graph().unwrap().nodes.len(), count);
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
    fn panel_drops_keep_separate_frames_and_allow_side_splits() {
        let mut dock = Dock::default();
        dock.focus(Panel::Information);
        dock.focus(Panel::Histogram);
        for (panel, anchor) in [(Panel::Histogram, Panel::Information), (Panel::Information, Panel::Histogram), (Panel::Library, Panel::Properties)] {
            let before = dock.clone();
            for placement in [DockPlacement::tab(None), DockPlacement::Split(DockSide::Center)] {
                dock.apply(Action::move_beside(panel, anchor, placement));
                assert_eq!(dock, before);
            }
            dock.apply(Action::move_beside(panel, anchor, DockPlacement::Split(DockSide::Bottom)));
            assert_ne!(dock, before);
            assert!(dock.is_visible(panel) && dock.is_visible(anchor));
            dock.close(panel);
            assert!(!dock.is_open(panel));
            dock.focus(panel);
            assert!(dock.is_visible(panel) && dock.is_visible(anchor));
        }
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

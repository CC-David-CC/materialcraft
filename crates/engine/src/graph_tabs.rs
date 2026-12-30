//! The graph tabs: the graphs the graph editor holds open, across every open package, in the order their tabs show.
//! The active tab is not stored: it is the session's open graph (`document_id`, `graph`). Opening a graph by any
//! route gives it a tab; closing a tab leaves its package open, and the last tab
//! stays open, so the editor never hides a graph that commands still act on.

use serde_json::{Value, json};

use crate::commands::{CommandSpec, bad};
use crate::graph_tab::GraphTab;
use crate::{GraphTarget, Result, Session, cmd};

/// The graph tabs and the graph the session showed when they were last brought up to date. While a package with a graph
/// is open, the open graph always has a tab: the last tab does not close.
#[derive(Clone, Debug, Default)]
pub(crate) struct GraphTabs {
    tabs: Vec<GraphTab>,
    /// A window manages its own independent editor views and keeps only its active root here.
    single_view: bool,
    /// The open graph at the last update: when its tab closes with its graph or package, the tab beside it opens.
    shown: Option<GraphTarget>,
}

impl GraphTabs {
    /// The package `document` was replaced as a whole (a reload): its tabs follow their graphs by path alone, since a
    /// graph at a tab's place now is another graph, not the tab's graph renamed.
    pub(crate) fn package_replaced(&mut self, document: u64) {
        for tab in self.tabs.iter_mut().filter(|tab| tab.target.document == document) {
            // No package holds `usize::MAX` graphs, so `follow` never takes the graph at the tab's index for it
            tab.package_replaced();
        }
    }
}

/// A tab shortcut, where the page receives it: a browser keeps Ctrl+W and Ctrl+PageUp/PageDown for its own tabs, so
/// the web app leaves these commands to the tabs, the keyboard focus and automation.
fn desktop(chord: &'static str) -> Option<&'static str> {
    if cfg!(target_arch = "wasm32") { None } else { Some(chord) }
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "graph.tab.close",
            "Close graph tab",
            [],
            // Leave Command+W to the package shortcut on macOS
            if cfg!(target_os = "macos") { None } else { desktop("Ctrl+W") },
            "{document?, graph?} closes a graph's tab (default: the open graph's) and leaves its package open; closing the open graph's tab opens the tab beside it; the last tab stays open",
            has_other_tabs,
            close
        ),
        cmd!("graph.tab.next", "Next graph tab", [], desktop("Ctrl+PageDown"), "{} opens the graph of the next tab", has_other_tabs, |session, _| {
            step(session, 1, "graph.tab.next")
        }),
        cmd!("graph.tab.previous", "Previous graph tab", [], desktop("Ctrl+PageUp"), "{} opens the graph of the previous tab", has_other_tabs, |session, _| {
            step(session, -1, "graph.tab.previous")
        }),
    ]
}

fn has_other_tabs(session: &Session) -> std::result::Result<(), String> {
    if session.graph_tabs.tabs.len() < 2 { Err("no other graph tab is open; the last tab stays open".into()) } else { Ok(()) }
}

fn close(session: &mut Session, parameters: &Value) -> Result<Value> {
    session.sync_graph_tabs();
    let target = GraphTarget::resolve(session, parameters)?;
    let at = session.graph_tabs.tabs.iter().position(|tab| tab.target == target).ok_or_else(|| bad("graph.tab.close", "no tab shows that graph"))?;

    session.graph_tabs.tabs.remove(at);
    if session.active_graph() == Some(target) {
        // Prefer another tab of this package so undo stays in the same history
        let tabs = &session.graph_tabs.tabs;
        let same = tabs[at..].iter().chain(tabs[..at].iter().rev()).find(|tab| tab.target.document == target.document);
        if let Some(next) = same.or_else(|| tabs.get(at)).or_else(|| tabs.last()).map(|tab| tab.target) {
            session.show_graph(next)?;
        }
    }
    session.graph_tabs.shown = session.active_graph();

    Ok(json!({"tabs": session.graph_tabs.tabs.len()}))
}

fn step(session: &mut Session, by: isize, command: &str) -> Result<Value> {
    session.sync_graph_tabs();
    let tabs = &session.graph_tabs.tabs;
    let count = tabs.len() as isize;
    let next = match session.active_graph().and_then(|active| tabs.iter().position(|tab| tab.target == active)) {
        Some(at) => (at as isize + by).rem_euclid(count),
        None if by < 0 => count - 1,
        None => 0,
    };

    let target = tabs.get(next as usize).map(|tab| tab.target).ok_or_else(|| bad(command, "no graph tab is open"))?;

    session.show_graph(target)?;
    session.sync_graph_tabs();

    Ok(json!({"document": target.document, "graph": target.graph}))
}

impl Session {
    /// Leave graph opens replaceable in a host that manages its own editor tabs.
    pub fn use_single_graph_view(&mut self) {
        self.graph_tabs.single_view = true;
        self.add_graph_tab();
    }

    /// The open graph, when a package with that graph is open.
    pub(crate) fn active_graph(&self) -> Option<GraphTarget> {
        (self.document_open && self.graph().is_ok()).then(|| GraphTarget::active(self))
    }

    /// The graphs the tabs show, in their order; the open graph's tab is the active one.
    pub fn graph_tabs(&self) -> Vec<GraphTarget> {
        self.graph_tabs.tabs.iter().map(|tab| tab.target).collect()
    }

    /// Opens `target`'s package, then the graph, as `graph.open` does.
    pub(crate) fn show_graph(&mut self, target: GraphTarget) -> Result<()> {
        if !self.document_open || target.document != self.document_id {
            self.switch_document(target.document)?;
        }

        self.package(target.document)?.graph(target.graph)?;
        self.open_graph_index(target.graph);
        Ok(())
    }

    /// Opens graph `index` of the active package: the editor shows it with nothing selected.
    pub(crate) fn open_graph_index(&mut self, index: usize) {
        self.graph = index;
        self.open_material_preview();
        self.selection.clear();
        self.annotation_selection = None;
        self.view2d.node = None;
        self.dirty = true;
    }

    /// Gives the open graph a tab when it has none.
    pub(crate) fn add_graph_tab(&mut self) {
        if self.graph_tabs.single_view {
            let active = self.active_graph();
            self.graph_tabs.tabs.retain(|tab| Some(tab.target) == active);
        }

        if let Some(active) = self.active_graph()
            && !self.graph_tabs.tabs.iter().any(|tab| tab.target == active)
            && let Some(tab) = GraphTab::new(active, &self.pkg)
        {
            self.graph_tabs.tabs.push(tab);
        }

        self.graph_tabs.shown = self.active_graph();
    }

    /// Brings the tabs up to date after the packages changed: a tab follows its graph and closes with its graph or
    /// package, and the open graph gets a tab when it has none. When the open graph's tab closed with its graph, the
    /// nearest tab of the same package opens rather than a graph the editor did not show, and the package stays
    /// active, so undo keeps acting on it; when it closed with its package, the tab in its place opens.
    pub(crate) fn sync_graph_tabs(&mut self) {
        let shown = self.graph_tabs.shown;
        let mut kept: Vec<GraphTab> = Vec::with_capacity(self.graph_tabs.tabs.len());

        // Where the shown graph's tab was among the kept tabs, when it closed
        let mut reopen = None;
        for tab in std::mem::take(&mut self.graph_tabs.tabs) {
            let target = tab.target;
            match self.package(target.document).ok().and_then(|package| tab.follow(package)) {
                Some(tab) if !kept.iter().any(|other| other.target == tab.target) => kept.push(tab),
                Some(_) => {}
                None if shown == Some(target) => reopen = Some(kept.len()),
                None => {}
            }
        }

        self.graph_tabs.tabs = kept;

        let Some(active) = self.active_graph() else {
            self.graph_tabs.shown = None;
            return;
        };

        // Prefer a neighbour when deletion reuses the shown index or leaves no active tab
        if let (Some(at), Some(gone)) = (reopen, shown)
            && (active == gone || !self.graph_tabs.tabs.iter().any(|tab| tab.target == active))
        {
            let tabs = &self.graph_tabs.tabs;
            let next = if self.package(gone.document).is_ok() {
                tabs[at..].iter().chain(tabs[..at].iter().rev()).find(|tab| tab.target.document == gone.document)
            } else {
                tabs.get(at).or_else(|| tabs.last())
            };

            if let Some(next) = next.map(|tab| tab.target) {
                let _ = self.show_graph(next);
            }
        }

        self.add_graph_tab();
    }

    /// The graph tabs as `session.inspect` lists them.
    pub(crate) fn inspect_graph_tabs(&self) -> Value {
        let active = self.active_graph();
        let packages = self.open_packages();

        Value::Array(
            self.graph_tabs
                .tabs
                .iter()
                .filter_map(|tab| {
                    let (_, package, _, modified) = packages.iter().find(|entry| entry.0 == tab.target.document)?;
                    let graph = package.graphs.get(tab.target.graph)?;
                    Some(json!({
                        "document": tab.target.document, "graph": tab.target.graph, "name": graph.name, "path": graph.sbs_path(),
                        "active": active == Some(tab.target), "modified": modified,
                    }))
                })
                .collect::<Vec<_>>(),
        )
    }
}

#[cfg(test)]
#[path = "graph_tabs.test.rs"]
mod tests;

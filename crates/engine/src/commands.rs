//! The command registry. Every user-visible action is a command with a stable id; the menus, shortcuts, CLI, control channel and MCP server all dispatch them by id

use serde_json::{Value as J, json};

use materialcraft_core::NodeId;

use crate::{EngineError, Result, Session};

pub type Run = fn(&mut Session, &J) -> Result<J>;
pub type Enabled = fn(&Session) -> std::result::Result<(), String>;

pub struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    /// Menu placement, e.g. `["Edit"]`. Empty = not in menus
    pub menu: &'static [&'static str],
    /// Default shortcut in egui notation (`Ctrl+Shift+E`)
    pub shortcut: Option<&'static str>,
    /// Parameters, for humans and agents
    pub params: &'static str,
    pub enabled: Enabled,
    pub run: Run,
}

pub(crate) fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

pub(crate) fn has_package(s: &Session) -> std::result::Result<(), String> {
    if s.has_package() { Ok(()) } else { Err("no package is open".into()) }
}

pub(crate) fn has_graph(s: &Session) -> std::result::Result<(), String> {
    s.graph().map(|_| ()).map_err(|_| "no graph is open".into())
}

pub(crate) fn has_selection(s: &Session) -> std::result::Result<(), String> {
    has_graph(s)?;
    if s.selection.is_empty() { Err("no node is selected".into()) } else { Ok(()) }
}

#[macro_export]
#[doc(hidden)]
macro_rules! cmd {
    ($id:literal, $label:literal, [$($m:literal),*], $sc:expr, $params:literal, $en:expr, $run:expr) => {
        $crate::commands::CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: $sc, params: $params, enabled: $en, run: $run }
    };
}

pub fn command_specs() -> &'static [CommandSpec] {
    static SPECS: std::sync::OnceLock<Vec<CommandSpec>> = std::sync::OnceLock::new();
    SPECS.get_or_init(|| {
        let mut v = Vec::new();
        v.extend(crate::file_cmds::specs());
        v.extend(crate::resource_commands::specs());
        v.extend(crate::package_commands::specs());
        v.extend(crate::package_file_commands::specs());
        v.extend(crate::package_property_commands::specs());
        v.extend(crate::folder_commands::specs());
        v.extend(crate::folder_property_commands::specs());
        v.extend(crate::explorer_clipboard_commands::specs());
        v.extend(crate::graph_instance_commands::specs());
        v.extend(crate::function_library_commands::specs());
        v.extend(crate::node_library_commands::specs());
        v.extend(crate::node_info_commands::specs());
        v.extend(crate::atomic_sample_commands::specs());
        v.extend(crate::material_cmds::specs());
        v.extend(crate::material_bake::specs());
        v.extend(crate::edit_cmds::specs());
        v.extend(crate::document_history_commands::specs());
        v.extend(crate::library_cache_commands::specs());
        v.push(crate::cook_resources::command());
        v.extend(crate::graph_grid_commands::specs());
        v.extend(crate::embedded_edit_commands::specs());
        v.extend(crate::graph_cmds::specs());
        v.extend(crate::graph_tabs::specs());
        v.extend(crate::graph_search_commands::specs());
        v.extend(crate::graph_search_commands::cleanup_specs());
        v.extend(crate::layered_psd_commands::specs());
        v.extend(crate::exposed_input_commands::specs());
        v.extend(crate::graph_property_commands::specs());
        v.extend(crate::alignment_commands::specs());
        v.extend(crate::annotation_commands::specs());
        v.extend(crate::frame_commands::specs());
        v.extend(crate::function_commands::specs());
        v.extend(crate::function_info_commands::specs());
        v.extend(crate::function_variable_commands::specs());
        v.extend(crate::evaluation_environment_commands::specs());
        v.extend(crate::comment_commands::specs());
        v.extend(crate::pin_commands::specs());
        v.extend(crate::node_cmds::specs());
        v.extend(crate::parameter_function_commands::specs());
        v.extend(crate::node_graph_commands::specs());
        v.extend(crate::pattern_graph_commands::specs());
        v.extend(crate::connection_commands::specs());
        v.extend(crate::image_input_commands::specs());
        v.extend(crate::value_input_commands::specs());
        v.extend(crate::view_cmds::specs());
        v.extend(crate::display_cmds::specs());
        v.extend(crate::view3d_commands::specs());
        v.extend(crate::save_all_commands::specs());
        v.extend(crate::material_preview_commands::specs());
        v.extend(crate::wire_cmds::specs());
        v
    })
}

pub fn find(id: &str) -> Option<&'static CommandSpec> {
    command_specs().iter().find(|c| c.id == id)
}

/// Run a command by id with JSON params (empty params = defaults, never a dialog)
pub fn execute(s: &mut Session, id: &str, params: &J) -> Result<J> {
    let result = run(s, id, params);

    // Whatever the command opened, removed, renamed or restored, the graph tabs follow it
    s.sync_graph_tabs();
    result
}

fn run(s: &mut Session, id: &str, params: &J) -> Result<J> {
    let spec = find(id).ok_or_else(|| EngineError::UnknownCommand(id.to_string()))?;
    if matches!(id, "edit.delete" | "edit.deleteRelink") && params.get("wires").is_some_and(|wires| wires.as_array().is_none_or(|wires| !wires.is_empty())) {
        return crate::edit_cmds::delete_with_wires(s, id, params);
    }

    if let Some(result) = crate::selection_commands::execute(s, id, params) {
        return result;
    }

    (spec.enabled)(s).map_err(|why| EngineError::Disabled { cmd: id.to_string(), why })?;
    let result = (spec.run)(s, params)?;
    if !s.selection.is_empty() || s.annotation_selection.is_some_and(|selection| !s.annotation_target.items(s).is_ok_and(|items| selection.exists(&items))) {
        s.annotation_selection = None;
    }

    Ok(result)
}

/// Every command, as JSON (for `commands` listings and MCP)
pub fn list(s: &Session, filter: Option<&str>) -> J {
    let f = filter.map(str::to_ascii_lowercase);
    J::Array(
        command_specs()
            .iter()
            .filter(|c| f.as_ref().is_none_or(|f| c.id.to_ascii_lowercase().contains(f) || c.label.to_ascii_lowercase().contains(f)))
            .map(|c| json!({"id": c.id, "label": c.label, "menu": c.menu, "shortcut": c.shortcut, "params": if crate::selection_commands::supports(c.id) {
                format!("{}; optional function: FunctionGraphTarget or pattern: owner node id, graph: owning graph index; embedded targets use explicit ids; copy returns clip", c.params)
            } else if c.id.starts_with("graph.annotation.") || c.id.starts_with("graph.frame.") || c.id.starts_with("graph.comment.") {
                format!("{}; optional function: FunctionGraphTarget or pattern: owner node id", c.params)
            } else { c.params.to_string() }, "enabled": crate::selection_commands::enabled(s, c.id, &J::Null).unwrap_or_else(|| (c.enabled)(s).is_ok())}))
            .collect(),
    )
}

// Shared parameter parsing for commands

pub(crate) fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

pub(crate) fn f32p(p: &J, key: &str) -> Option<f32> {
    p.get(key).and_then(J::as_f64).map(|v| v as f32).filter(|v| v.is_finite())
}

pub(crate) fn u64p(p: &J, key: &str) -> Option<u64> {
    p.get(key).and_then(|v| v.as_u64().or_else(|| v.as_f64().filter(|f| f.is_finite() && *f >= 0.0).map(|f| f.round() as u64)))
}

pub(crate) fn i64p(p: &J, key: &str) -> Option<i64> {
    p.get(key).and_then(|v| v.as_i64().or_else(|| v.as_f64().filter(|f| f.is_finite()).map(|f| f.round() as i64)))
}

pub(crate) fn boolp(p: &J, key: &str) -> Option<bool> {
    p.get(key).and_then(J::as_bool)
}

pub(crate) fn strp<'a>(p: &'a J, key: &str) -> Option<&'a str> {
    p.get(key).and_then(J::as_str)
}

/// A node id param (`key`), defaulting to the last selected node
pub(crate) fn node_param(s: &Session, cmd: &str, p: &J, key: &str) -> Result<NodeId> {
    let id = match (u64p(p, key), p.get(key).is_some_and(|v| !v.is_null())) {
        (Some(id), _) => NodeId(id),
        (None, true) => return Err(bad(cmd, format!("invalid `{key}`"))),
        (None, false) => *s.selection.last().ok_or_else(|| bad(cmd, format!("no node selected and no `{key}` given")))?,
    };

    s.graph()?.node(id).map_err(|_| bad(cmd, format!("no node {}", id.0)))?;
    Ok(id)
}

/// A list of node ids (`ids`), defaulting to the selection
pub(crate) fn ids_param(s: &Session, cmd: &str, p: &J) -> Result<Vec<NodeId>> {
    let ids: Vec<NodeId> = match p.get("ids").filter(|v| !v.is_null()) {
        Some(J::Array(a)) => a.iter().map(|v| v.as_u64().map(NodeId).ok_or_else(|| bad(cmd, "invalid entry in `ids`"))).collect::<Result<_>>()?,
        Some(_) => return Err(bad(cmd, "invalid `ids`")),
        None => match (u64p(p, "id"), p.get("id").is_some_and(|v| !v.is_null())) {
            (Some(id), _) => vec![NodeId(id)],
            (None, true) => return Err(bad(cmd, "invalid `id`")),
            (None, false) => s.selection.clone(),
        },
    };

    let g = s.graph()?;
    if let [id] = ids.as_slice() {
        g.node(*id).map_err(|_| bad(cmd, format!("no node {}", id.0)))?;
    } else if !ids.is_empty() {
        let present: std::collections::BTreeSet<_> = g.nodes.iter().map(|node| node.id).collect();
        if let Some(id) = ids.iter().find(|id| !present.contains(id)) {
            return Err(bad(cmd, format!("no node {}", id.0)));
        }
    }

    Ok(ids)
}

/// A 2D point param (`[x, y]`)
pub(crate) fn point(p: &J, key: &str) -> Option<[f32; 2]> {
    let a = p.get(key)?.as_array()?;
    let x = a.first()?.as_f64()? as f32;
    let y = a.get(1)?.as_f64()? as f32;
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

/// Snap only requested positions so unrelated edits preserve off-grid coordinates.
pub(crate) fn snap_at(session: &Session, parameters: &J, at: [f32; 2]) -> [f32; 2] {
    crate::graph_grid::snap_position(at, session.snap_grid(boolp(parameters, "snapToGrid").unwrap_or(false)))
}

/// Automation requests are separate undo steps unless the caller explicitly groups a gesture
pub fn execute_request(session: &mut Session, id: &str, params: &J) -> Result<J> {
    let merged = params.get("merge").and_then(J::as_bool) == Some(true);
    if !merged {
        session.finish_edit();
    }
    let result = execute(session, id, params);
    if !merged {
        session.finish_edit();
    }
    result
}

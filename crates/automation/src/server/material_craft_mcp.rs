use super::{Backend, parameter::*};
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock as Content};
use rmcp::{ErrorData as McpError, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use serde::Serialize;
use serde_json::{Value, json};

use crate::budgets::{MAX_PNG_SIDE, check_png, fit_png, json_text};
use crate::headless::batch_reply;
use crate::live::{Live, LiveConfig, Target};
use crate::security::MAX_BATCH_STEPS;
use crate::workspace::authorize_command;
use crate::{AutomationError, BridgeClient, Headless, bad};

/// Where one tool call runs, found once per call ([`MaterialCraftMcp::on`]). A call made of several
/// requests (a batch) keeps it, so a live session that finds the app gone halfway doesn't finish the
/// call in another session.
#[derive(Clone)]
enum On {
    /// An in-process session; `folders` is its `agent_folders` answer.
    Session(Arc<Mutex<Headless>>, Option<Value>),
    /// An app started with `--control`: path tools are refused here, the app has no folders.
    Bridge(Arc<BridgeClient>),
    /// The open window's agent server: the window holds requests to the agent folders itself.
    Window(Arc<BridgeClient>),
}

#[derive(Clone)]
pub struct MaterialCraftMcp {
    backend: Arc<Backend>,
    tool_router: ToolRouter<Self>,
}

fn ok_json(v: &Value) -> CallToolResult {
    match json_text(v) {
        Ok(text) => CallToolResult::success(vec![Content::text(text)]),
        Err(e) => fail(e),
    }
}

fn fail(e: impl std::fmt::Display) -> CallToolResult {
    CallToolResult::error(vec![Content::text(e.to_string())])
}

fn to_result(r: Result<Value, AutomationError>) -> Result<CallToolResult, McpError> {
    Ok(match r {
        Ok(v) => ok_json(&v),
        Err(e) => fail(e),
    })
}

/// An image reply `{base64, mime, width, height}` (render, view or window screenshot; a window screenshot also
/// carries `pixels_per_point`), whose `base64` is a PNG, as image content.
fn image_result(r: Result<Value, AutomationError>, note: &str, refit: bool) -> Result<CallToolResult, McpError> {
    let png = r.and_then(|v| {
        let b64 = v.get("base64").and_then(Value::as_str).ok_or_else(|| AutomationError::Other("the reply has no PNG".into()))?;
        if !refit {
            check_png(b64.len() / 4 * 3)?;
            return Ok(b64.to_string());
        }
        let bytes = base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| AutomationError::Other(format!("bad PNG data: {e}")))?;
        Ok(base64::engine::general_purpose::STANDARD.encode(fit_png(bytes, MAX_PNG_SIDE)?))
    });
    Ok(match png {
        Ok(b64) => CallToolResult::success(vec![Content::image(b64, "image/png"), Content::text(note.to_string())]),
        Err(e) => fail(e),
    })
}

fn params<T: Serialize>(p: &T) -> Value {
    serde_json::to_value(p).unwrap_or(Value::Null)
}

impl MaterialCraftMcp {
    pub fn headless(h: Headless) -> Self {
        Self::with_backend(Backend::Headless(Arc::new(Mutex::new(h))))
    }

    pub fn bridge(client: BridgeClient) -> Self {
        Self::with_backend(Backend::Bridge(Arc::new(client)))
    }

    /// Plain `mcp` with the suite's `AI-MCP` flag: the open window while agents may use it,
    /// otherwise headless ([`crate::live`]).
    pub fn live(config: LiveConfig) -> Self {
        Self::with_backend(Backend::Live(Arc::new(Live::new(config))))
    }

    pub fn with_backend(backend: Backend) -> Self {
        MaterialCraftMcp { backend: Arc::new(backend), tool_router: Self::tool_router() }
    }

    /// Serve MCP on stdin/stdout until the client disconnects
    pub async fn serve_stdio(self) -> Result<(), AutomationError> {
        let running = self.serve(rmcp::transport::stdio()).await.map_err(|e| AutomationError::Other(format!("MCP start: {e}")))?;
        running.waiting().await.map_err(|e| AutomationError::Other(e.to_string()))?;
        Ok(())
    }

    /// Where the next call runs. A live session looks for the app first (or applies the closed-app
    /// choice); its error tells the agent what to do.
    async fn on(&self) -> Result<On, AutomationError> {
        match &*self.backend {
            Backend::Headless(h) => Ok(On::Session(h.clone(), None)),
            Backend::Bridge(b) => Ok(On::Bridge(b.clone())),
            Backend::Live(live) => match live.resolve().await.map_err(AutomationError::Other)? {
                Target::Window(b) => Ok(On::Window(b)),
                Target::Headless(h) => Ok(On::Session(h.session.clone(), Some(h.folders.clone()))),
            },
        }
    }

    /// One control-channel method on the backend
    async fn call(&self, method: &str, p: Value) -> Result<Value, AutomationError> {
        let on = self.on().await?;
        self.call_on(&on, method, p).await
    }

    /// One control-channel method where `on` says
    async fn call_on(&self, on: &On, method: &str, p: Value) -> Result<Value, AutomationError> {
        match on {
            On::Session(h, _) => {
                let (h, m) = (h.clone(), method.to_string());
                // Edits run on snapshots (`Session::edit`), so a panicking command leaves the session consistent: keep serving after a poisoned lock
                tokio::task::spawn_blocking(move || h.lock().unwrap_or_else(PoisonError::into_inner).handle(&m, &p))
                    .await
                    .unwrap_or_else(|_| Err(AutomationError::Other(format!("internal error in `{method}`"))))
            }
            // The window refuses host paths and opens and saves files in the agent folders itself.
            On::Window(b) => match method {
                "command.batch" | "render" => {
                    Err(bad(format!("`{method}` runs without a window; in the open window use command_run, view_screenshot and ui_screenshot")))
                }
                _ => b.call(method, p).await,
            },
            On::Bridge(b) => match method {
                "command.run" => {
                    let id = p.get("id").and_then(Value::as_str).unwrap_or_default();
                    authorize_command(id, p.get("params").unwrap_or(&Value::Null))?;
                    b.call(method, p).await
                }
                "package.save" if p.get("path").is_none() => b.call("ui.menu.invoke", json!({"id": "file.save"})).await,
                "package.save" | "package.open" | "bitmap.import" | "outputs.export" | "material.export" | "command.batch" | "render" => {
                    Err(bad(format!("`{method}` with paths works in headless mode only: the running app reads and writes its own files (use ui_menu_invoke)")))
                }
                _ => b.call(method, p).await,
            },
        }
    }

    async fn run(&self, id: &str, p: Value) -> Result<Value, AutomationError> {
        self.call("command.run", json!({"id": id, "params": p})).await
    }

    async fn bridge_only(&self, method: &str, p: Value) -> Result<Value, AutomationError> {
        match self.on().await? {
            on @ (On::Bridge(_) | On::Window(_)) => self.call_on(&on, method, p).await,
            On::Session(..) => Err(bad(self.no_window(method))),
        }
    }

    /// Why a tool that needs the open window has none in this session.
    fn no_window(&self, method: &str) -> String {
        match &*self.backend {
            Backend::Live(_) => format!(
                "`{method}` needs the open MaterialCraft window, and this MCP session works without one: the ArtCraft Launcher's AI agents \
                 switch doesn't let agents use MaterialCraft, or MaterialCraft was closed and Edit › Preferences › AI Agents › When \
                 MaterialCraft Is Closed is set to work without a window (or `--when-closed headless`). The session stays without a window; \
                 start a new MCP session once MaterialCraft is open (headless renders: view_render)"
            ),
            _ => format!(
                "`{method}` needs the open MaterialCraft window: turn on ArtCraft Launcher › Settings › AI agents for MaterialCraft and run \
                 plain `materialcraft-cli mcp` (without --headless; headless renders: view_render)"
            ),
        }
    }

    /// `agent_folders`: the folders this session opens and saves files in.
    async fn folders(&self) -> Result<Value, AutomationError> {
        match self.on().await? {
            On::Window(b) => b.call(crate::agents::FOLDERS_METHOD, json!({})).await,
            On::Session(_, Some(folders)) => Ok(folders),
            On::Session(_, None) | On::Bridge(_) => Ok(json!({
                "read_folder": null,
                "write_folder": null,
                "note": "This session has no agent folders: its file tools use the folders it was started with (--automation-read-root, --automation-write-root), or none.",
            })),
        }
    }
}

// --------------------------------------------------------------------------------------------- Tools

#[tool_router]
impl MaterialCraftMcp {
    #[tool(description = "The whole session as JSON: package, graphs, the open graph's nodes (definition, parameters, base \
        parameters, ports, cook errors, timings, mean values), connections, frames, comments, pins, exposed inputs, views and history.")]
    async fn session_inspect(&self) -> Result<CallToolResult, McpError> {
        to_result(self.call("session.inspect", json!({})).await)
    }

    #[tool(description = "List engine commands: id, label, menu path, shortcut, params doc and whether it can run now.")]
    async fn command_list(&self, Parameters(p): Parameters<FilterParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("command.list", params(&p)).await)
    }

    #[tool(description = "Run an engine command by id with JSON params (see command_list). Runs with defaults, never opens a \
        dialog. Commands given host paths are disabled: use package_open, package_save, bitmap_import and outputs_export.")]
    async fn command_run(&self, Parameters(p): Parameters<RunParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("command.run", params(&p)).await)
    }

    #[tool(description = "Run several commands in order: steps [{id, params}]. Stops at the first error. Returns {completed, \
        results, failed: {index, id, error} | null}; a failed batch is a tool error.")]
    async fn command_batch(&self, Parameters(p): Parameters<BatchParams>) -> Result<CallToolResult, McpError> {
        if p.steps.len() > MAX_BATCH_STEPS {
            return Ok(fail(format!("at most {MAX_BATCH_STEPS} steps per batch")));
        }
        let on = match self.on().await {
            Ok(on) => on,
            Err(e) => return Ok(fail(e)),
        };
        let reply = if !matches!(on, On::Session(..)) {
            let mut results = Vec::new();
            let mut failed = None;
            for (i, s) in p.steps.iter().enumerate() {
                match self.call_on(&on, "command.run", params(s)).await {
                    Ok(v) => results.push(v),
                    Err(e) => {
                        failed = Some((i, s.id.as_str(), e.to_string()));
                        break;
                    }
                }
            }
            batch_reply(results, failed)
        } else {
            match self.call_on(&on, "command.batch", params(&p)).await {
                Ok(v) => v,
                Err(e) => return Ok(fail(e)),
            }
        };
        Ok(if reply["failed"].is_null() { ok_json(&reply) } else { fail(json_text(&reply).unwrap_or_else(|e| e.to_string())) })
    }

    #[tool(description = "The node library: every node's id, label, category, input and output ports and parameters (id, \
        default, range, enum options). Filter by text or category.")]
    async fn library_list(&self, Parameters(p): Parameters<LibraryParams>) -> Result<CallToolResult, McpError> {
        to_result(self.run("library.list", params(&p)).await)
    }

    #[tool(description = "Create a graph using a template from graph.templates, a function or a blank package.")]
    async fn graph_new(&self, Parameters(p): Parameters<NewGraphParams>) -> Result<CallToolResult, McpError> {
        to_result(self.run("file.new", params(&p)).await)
    }

    #[tool(description = "Add a node to the open graph (optionally wired from another node's output). Returns {id}.")]
    async fn node_add(&self, Parameters(p): Parameters<NodeAddParams>) -> Result<CallToolResult, McpError> {
        to_result(self.run("graph.node.add", params(&p)).await)
    }

    #[tool(description = "Wire an output port of one node into an input port of another (replacing what fed that input).")]
    async fn node_connect(&self, Parameters(p): Parameters<ConnectParams>) -> Result<CallToolResult, McpError> {
        to_result(self.run("graph.connect", params(&p)).await)
    }

    #[tool(description = "Set one parameter of a node.")]
    async fn node_param(&self, Parameters(p): Parameters<ParamSetParams>) -> Result<CallToolResult, McpError> {
        to_result(self.run("graph.node.param", params(&p)).await)
    }

    #[tool(
        description = "Open a .mcraft or .sbs package (path relative to the read root; in the open window, to the agent read folder that agent_folders names). Returns the session; `package.warnings` lists unsupported content (missing nodes are kept as placeholders)."
    )]
    async fn package_open(&self, Parameters(p): Parameters<PathParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("package.open", params(&p)).await)
    }

    #[tool(
        description = "Save the package (path relative to the write root; omit to save to its own file). New paths default to .mcraft. Use .sbs for XML with adjacent resources/. In the open window, paths are relative to the agent write folder (agent_folders), and saving without a path saves the package's own file only when it is in that folder. With the deprecated bridge, saving without a path runs File > Save and returns an error while a dialog or prompt blocks it."
    )]
    async fn package_save(&self, Parameters(p): Parameters<SaveParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("package.save", params(&p)).await)
    }

    #[tool(description = "Embed an image (path relative to the read root) as a bitmap resource. Returns its name, for a \
        `bitmap` node's `resource` parameter.")]
    async fn bitmap_import(&self, Parameters(p): Parameters<BitmapParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("bitmap.import", params(&p)).await)
    }

    #[tool(description = "Cook a graph at full size and write every output (base color, normal, roughness, …) into a folder \
        relative to the write root. Returns the written files.")]
    async fn outputs_export(&self, Parameters(p): Parameters<ExportParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("outputs.export", params(&p)).await)
    }

    #[tool(
        description = "Publish one root graph and its source dependencies as a procedural v3 .mcmat below the write root. Use outputs_export to bake with parameter values, image inputs and a requested size."
    )]
    async fn material_export(&self, Parameters(p): Parameters<MaterialExportParams>) -> Result<CallToolResult, McpError> {
        to_result(self.call("material.export", params(&p)).await)
    }

    #[tool(description = "Headless: render the material on the 3D view's scene, or a node's output (view 2d), as a PNG up to \
        2048 px a side. In the open window use view_screenshot.")]
    async fn view_render(&self, Parameters(p): Parameters<RenderParams>) -> Result<CallToolResult, McpError> {
        let note = format!("render {}", params(&p));
        image_result(self.call("render", params(&p)).await, &note, false)
    }

    #[tool(description = "Open window (or bridge): PNG of the live app's 3D or 2D view.")]
    async fn view_screenshot(&self, Parameters(p): Parameters<ScreenshotParams>) -> Result<CallToolResult, McpError> {
        image_result(self.bridge_only("view.screenshot", params(&p)).await, "screenshot of an app view", true)
    }

    #[tool(description = "Open window (or bridge): PNG of the whole app window (downscaled to 2048 px a side at most).")]
    async fn ui_screenshot(&self) -> Result<CallToolResult, McpError> {
        image_result(self.bridge_only("ui.screenshot", json!({})).await, "screenshot of the app window", true)
    }

    #[tool(description = "Open window (or bridge): the app's UI state (panels, windows, graph view camera, node rectangles on screen, toasts).")]
    async fn ui_inspect(&self) -> Result<CallToolResult, McpError> {
        to_result(self.bridge_only("ui.inspect", json!({})).await)
    }

    #[tool(
        description = "Open window (or bridge): activate a menu item by id like a click (may open a window); returns an error while a dialog or prompt blocks it. ui.menu.list lists ids and which are enabled."
    )]
    async fn ui_menu_invoke(&self, Parameters(p): Parameters<MenuParams>) -> Result<CallToolResult, McpError> {
        to_result(self.bridge_only("ui.menu.invoke", params(&p)).await)
    }

    #[tool(description = "Open window (or bridge): synthesize mouse, keyboard and text input in the app window (clicks, drags between \
        node ports, scrolling, shortcuts, typing). Positions are window points (see ui_inspect for node rectangles).")]
    async fn ui_input(&self, Parameters(p): Parameters<InputParams>) -> Result<CallToolResult, McpError> {
        to_result(self.bridge_only("ui.input", params(&p)).await)
    }

    #[tool(description = "Where MaterialCraft opens and saves files for agents. Put files MaterialCraft should open in read_folder \
        (or a folder below it) and find what it saves in write_folder; the file tools take forward-slash paths relative to them. \
        Both are usually MaterialCraft's agent folder in Documents/ArtCraft/Agents; the person may have set others in Edit > \
        Preferences > AI Agents. null means there is no such folder now. `confined` says that MaterialCraft refuses paths outside them.")]
    async fn agent_folders(&self) -> Result<CallToolResult, McpError> {
        to_result(self.folders().await)
    }
}

#[tool_handler(
    router = self.tool_router,
    name = "materialcraft",
    instructions = "MaterialCraft procedural material designer. A package holds graphs of nodes; each graph's output nodes \
        (usages baseColor, normal, roughness, metallic, height, ambientOcclusion) make a PBR material. Start with graph_new \
        (discover choices with graph.templates) or package_open, browse nodes with library_list, build with node_add / node_connect \
        / node_param (or command_run/command_batch for anything else: command_list), check your work with session_inspect and \
        view_render (3d, or 2d for one node), then package_save, outputs_export or material_export. Undo: command_run edit.undo. \
        `agent_folders` tells where to put files for MaterialCraft and where it saves; with the open app the `ui_*` and \
        `view_screenshot` tools show its window."
)]
impl ServerHandler for MaterialCraftMcp {}

#[cfg(test)]
#[path = "live_tests.rs"]
mod live_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headless::Filesystem;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_panic_does_not_wedge_the_session() {
        let mcp = MaterialCraftMcp::headless(Headless::new(materialcraft_engine::sample_session(), Filesystem::Denied));
        let Backend::Headless(h) = &*mcp.backend else { panic!("headless") };
        let h2 = h.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _g = h2.lock().unwrap();
            panic!("boom")
        })
        .await;
        assert!(mcp.call("session.inspect", json!({})).await.is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn material_export_tool_writes_through_the_workspace_only() {
        let directory = tempfile::tempdir().unwrap();
        let write_root = directory.path().join("workspace");
        std::fs::create_dir(&write_root).unwrap();
        let args = || Parameters(MaterialExportParams { path: "m".into(), graph: None });

        let denied = MaterialCraftMcp::headless(Headless::new(materialcraft_engine::sample_session(), Filesystem::Denied));
        assert_eq!(denied.material_export(args()).await.unwrap().is_error, Some(true));

        let ws = crate::AuthorizedWorkspace::new(None, Some(&write_root)).unwrap();
        let mcp = MaterialCraftMcp::headless(Headless::new(materialcraft_engine::sample_session(), Filesystem::Workspace(ws)));
        assert_eq!(mcp.material_export(args()).await.unwrap().is_error, Some(false));
        assert!(write_root.join("m.mcmat").is_file());

        let escape = Parameters(MaterialExportParams { path: "../m.mcmat".into(), graph: None });
        assert_eq!(mcp.material_export(escape).await.unwrap().is_error, Some(true));
        assert!(!directory.path().join("m.mcmat").exists());
    }

    /// Every sub-schema must be a JSON object. Claude Desktop's proxy rejects a boolean schema
    /// (`"items": true`) and drops the whole server (issue 146)
    fn boolean_schema_paths(v: &Value, path: &str, out: &mut Vec<String>) {
        const SCHEMA_VALUED: [&str; 4] = ["items", "additionalProperties", "not", "contains"];
        const SCHEMA_ARRAYS: [&str; 4] = ["anyOf", "oneOf", "allOf", "prefixItems"];
        const SCHEMA_MAPS: [&str; 3] = ["properties", "$defs", "patternProperties"];
        let Some(obj) = v.as_object() else { return };
        for key in SCHEMA_VALUED {
            match obj.get(key) {
                Some(Value::Bool(_)) => out.push(format!("{path}/{key}")),
                Some(child) => boolean_schema_paths(child, &format!("{path}/{key}"), out),
                None => {}
            }
        }
        for key in SCHEMA_ARRAYS {
            for (i, child) in obj.get(key).and_then(Value::as_array).into_iter().flatten().enumerate() {
                match child {
                    Value::Bool(_) => out.push(format!("{path}/{key}/{i}")),
                    _ => boolean_schema_paths(child, &format!("{path}/{key}/{i}"), out),
                }
            }
        }
        for key in SCHEMA_MAPS {
            for (name, child) in obj.get(key).and_then(Value::as_object).into_iter().flatten() {
                match child {
                    Value::Bool(_) => out.push(format!("{path}/{key}/{name}")),
                    _ => boolean_schema_paths(child, &format!("{path}/{key}/{name}"), out),
                }
            }
        }
    }

    #[test]
    fn tool_schemas_contain_no_boolean_sub_schemas() {
        let tools = MaterialCraftMcp::tool_router().list_all();
        assert!(!tools.is_empty());
        let mut found = Vec::new();
        for tool in &tools {
            let schema = Value::Object((*tool.input_schema).clone());
            boolean_schema_paths(&schema, &tool.name, &mut found);
        }
        assert!(found.is_empty(), "boolean sub-schemas break Claude Desktop: {found:?}");
    }

    #[test]
    fn node_add_describes_the_optional_source_connection() {
        let tools = MaterialCraftMcp::tool_router().list_all();
        let tool = tools.iter().find(|tool| tool.name == "node_add").unwrap();
        let schema = &tool.input_schema;
        let connection = &schema["properties"]["connectFrom"];

        assert_eq!(schema["required"], json!(["def"]));
        assert_eq!(connection["type"], "object");
        assert_eq!(connection["required"], json!(["node"]));
        assert_eq!(connection["properties"]["node"]["type"], "integer");
        assert_eq!(connection["properties"]["node"]["minimum"], 0);
        assert_eq!(connection["properties"]["port"]["type"], "string");
        assert_eq!(connection["properties"]["port"]["default"], "output");
    }

    #[test]
    fn oversized_replies_become_errors() {
        let r = ok_json(&json!("x".repeat(crate::budgets::MAX_RESPONSE_BYTES)));
        assert_eq!(r.is_error, Some(true));
    }
}

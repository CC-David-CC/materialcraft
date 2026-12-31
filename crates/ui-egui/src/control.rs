//! The JSON control channel: agents drive the running app with the same commands as the menus,
//! inspect session and UI state, invoke menu items, synthesize mouse and keyboard input and take
//! screenshots.
//!
//! The transport and the channel are the framework's (`craft_automation`): [`poll`] runs the
//! requests in the logic phase and [`ui_pass`] issues captures and answers input waiters at the
//! end of each pass. The framework's methods come first (`ui.click`, `ui.focus`, `ui.move`,
//! `ui.wheel`, `ui.key`, `ui.type`, `ui.release`, `ui.drop`, `ui.dialog.*`, `ui.screenshot`), then
//! the app's table below, then the control hooks (`crate::control_hooks`). `ui.click` and `ui.focus` also take the
//! target forms the earlier app took (`production_target`).
//!
//! The app's methods (params as JSON objects):
//! - `command.run {id, params?}`: run an engine command (programmatic: never opens a dialog).
//! - `command.list {filter?}`: every command with params docs and enabled state.
//! - `session.inspect`: package, graph, nodes, wires, parameters, cook results, views, history.
//! - `ui.inspect {query?, role?, focused?, limit?}`: the on-screen widgets (the framework's
//!   access tree, filtered by those keys) and the UI state (panels, windows, graph camera, node
//!   rectangles and ports on screen, the shown toasts, the held unsaved-changes prompt).
//! - `ui.menu.list` / `ui.menu.invoke {id}`: the menu catalog; behave like a menu click, so behind
//!   a dialog or prompt an item lists as disabled and invoking it returns an error, except the
//!   commands [`crate::shell::modality::Modality::allows`] lets through.
//! - `ui.set {...}`: merge fields into the UI state (e.g. `{"prefs": {"snapToGrid": false}}`).
//! - `ui.input {events}`: event descriptions run as the framework's input methods (see
//!   [`parse_events`]); replies once the input is processed.
//! - `view.screenshot {view?: "3d"|"2d"}`: PNG of a view, `{base64, mime, width, height}`.
//!   The legacy `png` alias is included when both copies fit the transport.
//! - `ui.resize {width, height}`: the window's inner size in points.
//!
//! Requests from agents (the ArtCraft Launcher's switch, [`crate::agents`]) also have
//! `agent.folders` and the file tools' methods (`package.open`, `package.save`, `bitmap.import`,
//! `outputs.export`, `material.export`), which open and save files only below the agent folders;
//! host paths, menu items that write the package's own file and UI state that names files are
//! refused for them, also for the clicks and shortcuts their `ui.input` makes ([`handle_agent`]).

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine as _;
use craft_automation::control::Reply;
use craft_automation::synthetic::{self, Click, KeyPress, Move, Release, Wheel};
use craft_automation::{access, dialogs, screenshot};
use craft_theme::variant::Tone;
use craft_ui::runtime::commands::{ClipItem, ClipboardHandle};
use craft_ui::runtime::egui::access::{AccessTree, Declared, NodeKey, name};
use craft_ui::runtime::env::WindowKey;
use craft_ui::runtime::motion;
use craft_ui::runtime::windows::WindowHost;
use craft_ui::shell::WindowDialogs;
use egui::{Pos2, ViewportId, pos2, vec2};
use serde_json::{Map, Value, json};

use crate::MaterialCraftApp;

/// Why `ui.screenshot {path}` is refused: the desktop app takes no automation root, so it has no folder it may
/// write a capture to; captures come back inline.
const NO_WRITE_ROOT: &str = "ui.screenshot writes no file: this app has no automation write root";

/// The `ui.inspect` keys the framework's widget listing reads ([`access::inspect`] refuses any other).
const WIDGET_FILTERS: [&str; 4] = ["query", "role", "focused", "limit"];

/// Each pending capture or mesh request needs its own token.
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

fn ok(result: Value) -> Value {
    // Move large captures and widget lists into the envelope
    let mut reply = json!({"ok": true});
    reply["result"] = result;
    reply
}

fn err(e: impl std::fmt::Display) -> Value {
    json!({ "ok": false, "error": e.to_string() })
}

/// The logic phase of the control channel: collects finished screenshots and runs every request the channel
/// holds. The logic phase runs once per frame, before its passes, so a frame that runs a second pass takes no
/// request twice.
pub fn poll(app: &mut MaterialCraftApp, ctx: &egui::Context) {
    let host = WindowHost::of(ctx);
    let settle = screenshot::settle_ms(ctx.global_style().animation_time);
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(agents) = app.agents.as_mut() {
            agents.sync(ctx);
        }

        crate::view3d::MeshExport::poll(app, ctx);
    }

    let mut ran = false;
    if let Some(mut channel) = app.control.take() {
        // Captures belong to the window, independently of the active package
        channel.captures.note_windows(&host, None);
        let finished = channel.captures.drain(motion::now(), None);
        channel.finish_captures(finished, &mut refuse_write);
        while let Some(request) = channel.next_request() {
            let reply = dispatch(
                app,
                ctx,
                &host,
                &request.method,
                &request.params,
                #[cfg(not(target_arch = "wasm32"))]
                None,
            );
            channel.settle(request, reply, None, settle);
            ran = true;
        }
        app.control = Some(channel);
    }

    // The agent link also serves windows started without `--control`
    ran |= poll_agents(app, ctx, &host, settle);
    if ran {
        ctx.request_repaint();
    }
}

/// The UI phase of the control channel, at the end of each pass's UI: counts the pass toward screenshot settling,
/// issues the captures that are due, and answers the input waiters whose input the pass consumed. A pass egui runs
/// again counts nothing toward settling, as its picture never shows; the input waiters are polled on every pass,
/// as the framework reads which pass consumed the input from the host.
pub(crate) fn ui_pass(app: &mut MaterialCraftApp, ctx: &egui::Context) {
    let host = WindowHost::of(ctx);
    if let Some(channel) = app.control.as_mut() {
        channel_pass(channel, ctx, &host);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(channel) = app.agents.as_mut().and_then(crate::agents::Agents::channel_mut) {
        channel_pass(channel, ctx, &host);
    }
}

/// [`ui_pass`] for one channel.
fn channel_pass(channel: &mut craft_automation::ControlChannel, ctx: &egui::Context, host: &WindowHost) {
    if !craft_ui::runtime::frame::will_rerun(ctx) {
        channel.captures.note_pass();
        let expired = channel.captures.issue(host, motion::now(), None);
        channel.finish_captures(expired, &mut refuse_write);
    }
    channel.poll_input(host);
    // An issued capture arrives with a later frame, so the app keeps painting until every capture is answered.
    if channel.captures.any_unissued() || channel.captures.any_pending() {
        ctx.request_repaint();
    }
}

/// The agent link's requests of this frame, each run under the agent folders' rules ([`dispatch_agent`]); whether
/// any ran.
#[cfg(not(target_arch = "wasm32"))]
fn poll_agents(app: &mut MaterialCraftApp, ctx: &egui::Context, host: &WindowHost, settle: f64) -> bool {
    let Some(agents) = app.agents.as_mut() else { return false };

    // Only an active scope can authorize an agent request
    let Some((mut channel, scope)) = agents.take_channel() else { return false };
    channel.captures.note_windows(host, None);
    let finished = channel.captures.drain(motion::now(), None);
    channel.finish_captures(finished, &mut refuse_write);
    let mut ran = false;
    while let Some(mut request) = channel.next_request() {
        let reply = dispatch_agent(app, ctx, host, &mut request, &scope);
        channel.settle(request, reply, None, settle);
        ran = true;
    }
    if let Some(agents) = app.agents.as_mut() {
        agents.put_channel(channel);
    }
    ran
}

#[cfg(target_arch = "wasm32")]
fn poll_agents(_: &mut MaterialCraftApp, _: &egui::Context, _: &WindowHost, _: f64) -> bool {
    false
}

/// An agent's request through the agent link: the agent folders' file tools and the window's methods, with what could
/// reach files outside the agent folders refused ([`handle_agent`]). The input it queues runs as agent-driven
/// ([`MaterialCraftApp::agent_driven`]) until it has all run, and its window captures are fitted to what the agent
/// link's server sends.
#[cfg(not(target_arch = "wasm32"))]
fn dispatch_agent(
    app: &mut MaterialCraftApp,
    ctx: &egui::Context,
    host: &WindowHost,
    request: &mut craft_automation::ControlRequest,
    scope: &std::sync::Arc<crate::agents::AgentScope>,
) -> Reply {
    let (method, params) = (request.method.clone(), request.params.clone());
    if let Some(reply) = agent_only(app, &method, &params, scope) {
        return Reply::Done(reply);
    }

    app.agent_request = true;
    let reply = dispatch(app, ctx, host, &method, &params, Some(scope));
    app.agent_request = false;

    match reply {
        Reply::AfterInput => app.agent_input = true,
        Reply::Screenshot { .. } => request.reply = fitted_replies(request.reply.clone()),
        _ => {}
    }
    reply
}

/// The reply channel a window capture for an agent answers through: the capture comes back downscaled to the side an
/// agent's reply may have (the agent link's server sends at most 8 MiB per reply) before it reaches `reply`.
#[cfg(not(target_arch = "wasm32"))]
fn fitted_replies(reply: std::sync::mpsc::Sender<Value>) -> std::sync::mpsc::Sender<Value> {
    let (fitted, answers) = std::sync::mpsc::channel::<Value>();

    // Dropping a pending capture closes the channel and ends the worker
    std::thread::spawn(move || {
        if let Ok(answer) = answers.recv() {
            let _ = reply.send(fit_capture(answer));
        }
    });
    fitted
}

/// An inline PNG reply (`result.base64`, `width`, `height`) downscaled to [`materialcraft_automation::budgets::MAX_PNG_SIDE`].
#[cfg(not(target_arch = "wasm32"))]
fn fit_capture(mut answer: Value) -> Value {
    use materialcraft_automation::budgets::{MAX_PNG_SIDE, fit_png};
    let Some(payload) = answer.get_mut("result").and_then(|result| result.get_mut("base64")) else { return answer };
    let Some(png) = payload.as_str().and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).ok()) else { return answer };

    // Release the original base64 before decoding the full window into pixels
    *payload = Value::Null;
    let png = match fit_png(png, MAX_PNG_SIDE) {
        Ok(png) => png,
        Err(error) => return err(error),
    };

    // The PNG header stores big-endian dimensions after the IHDR tag
    const WIDTH_OFFSET: usize = 16;
    const HEIGHT_OFFSET: usize = 20;
    let dimension = |offset: usize| png.get(offset..offset + 4).and_then(|bytes| bytes.try_into().ok()).map(u32::from_be_bytes);
    let dimensions = dimension(WIDTH_OFFSET).zip(dimension(HEIGHT_OFFSET));

    *payload = Value::String(base64::engine::general_purpose::STANDARD.encode(png));
    if let Some((width, height)) = dimensions {
        let result = &mut answer["result"];
        result["width"] = json!(width);
        result["height"] = json!(height);
    }

    answer
}

/// The file tools' methods: an agent opens and saves files only below its agent folders.
#[cfg(not(target_arch = "wasm32"))]
const AGENT_FILE_METHODS: [&str; 5] = ["package.open", "package.save", "bitmap.import", "outputs.export", "material.export"];

/// Menu items that write a package's own file, or hand it to another program, without asking where.
#[cfg(not(target_arch = "wasm32"))]
const WRITES_OWN_FILE: [&str; 3] = ["file.save", "file.saveAll", "file.sendToTextureCraft"];

/// UI state that names files and folders on this computer (the recent list, the Export window's
/// destinations): an agent's `ui.set` may not change it.
#[cfg(not(target_arch = "wasm32"))]
const NAMES_FILES: [&str; 3] = ["recent", "export", "exportDraft"];

/// What only an agent's request has, or is refused: the agent folders, the file tools, and the refusals of what could
/// reach files outside the agent folders. `None` for a request the window's methods take as they take the person's.
#[cfg(not(target_arch = "wasm32"))]
fn agent_only(app: &mut MaterialCraftApp, method: &str, params: &Value, scope: &crate::agents::AgentScope) -> Option<Value> {
    let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
    let refused = match method {
        materialcraft_automation::agents::FOLDERS_METHOD => return Some(ok(materialcraft_automation::agents::folders_answer(&scope.folders))),
        m if AGENT_FILE_METHODS.contains(&m) => return Some(agent_files(app, m, params, scope).map_or_else(err, ok)),
        "command.run" => materialcraft_automation::workspace::authorize_command(id, params.get("params").unwrap_or(&Value::Null)).err().map(|e| e.to_string()),
        "ui.menu.invoke" if WRITES_OWN_FILE.contains(&id) => Some(format!(
            "`{id}` writes a package's own file, which may be outside the agent folders: use package_save with a path relative to the write folder (agent_folders)"
        )),
        "ui.set" => NAMES_FILES.iter().find(|key| params.get(**key).is_some()).map(|key| {
            format!("agents can't set `{key}`: it names files and folders on this computer; use the file tools with paths relative to the agent folders (agent_folders)")
        }),
        _ => None,
    };
    refused.map(err)
}

/// An agent's request to the app's methods: what [`agent_only`] answers, else [`handle`] run as agent-driven. The
/// input methods and window captures go through the agent link's channel instead ([`dispatch_agent`]).
#[cfg(not(target_arch = "wasm32"))]
pub fn handle_agent(app: &mut MaterialCraftApp, ctx: &egui::Context, method: &str, params: &Value, scope: &crate::agents::AgentScope) -> Value {
    if let Some(reply) = agent_only(app, method, params, scope) {
        return reply;
    }

    app.agent_request = true;
    let reply = handle(app, ctx, method, params);
    app.agent_request = false;
    reply
}

/// A file tool's method on the window's package, with file access only below the agent folders: the
/// headless session's own code ([`materialcraft_automation::Headless`]) runs on the window's session
/// for this one request.
#[cfg(not(target_arch = "wasm32"))]
fn agent_files(app: &mut MaterialCraftApp, method: &str, params: &Value, scope: &crate::agents::AgentScope) -> Result<Value, String> {
    let mut params = params.clone();
    match method {
        // The package's own file, when it is in the write folder
        "package.save" if params.get("path").is_none_or(Value::is_null) => {
            let own = app
                .session
                .file_identity(app.session.document_id)
                .ok_or("the package has no file yet: give `path`, relative to the write folder (agent_folders)")?;
            let inside = scope
                .workspace
                .relative_save_name(std::path::Path::new(own))
                .ok_or("the package's own file is outside the folder agents can save to: give `path`, relative to the write folder (agent_folders)")?;
            params["path"] = json!(inside);
        }
        // A package the window already has open from the read folder is brought forward, not opened twice
        "package.open" => {
            // Resolve through the same read capability as a fresh open, including aliases of the configured folder.
            if let Some(path) = params.get("path").and_then(Value::as_str)
                && let Ok(full) = scope.workspace.document_path(path)
                && let Some(identity) = full.to_str()
                && let Some((document, ..)) = app.session.open_packages().into_iter().find(|entry| app.session.file_identity(entry.0) == Some(identity))
            {
                if document != app.session.document_id {
                    app.run("package.activate", json!({"document": document})).ok_or("the package is no longer open")?;
                }
                return Ok(materialcraft_engine::inspect::session(&app.session, None));
            }
        }
        _ => {}
    }
    // What the person typed into a graph or folder field that still has focus belongs in what the agent saves
    crate::edit_commit::flush_pending_text(app);

    // The confined reader switches documents outside app.run, so preserve pinned views as in File > Open
    let previous_document = app.session.has_package().then_some(app.session.document_id);
    let before = if method == "package.open" { crate::graph::view_tabs::before_edit(app, "file.open") } else { None };
    let spare = app.agent_spare.take().unwrap_or_else(|| materialcraft_engine::Session::new(Default::default()));
    let session = std::mem::replace(&mut app.session, spare);
    let mut headless = materialcraft_automation::Headless::confined(session, scope.workspace.clone());
    let result = headless.handle(method, &params);
    app.agent_spare = Some(std::mem::replace(&mut app.session, headless.into_session()));
    let result = result.map_err(|e| e.to_string())?;
    // The window uses the same resolved identity for its title and subsequent Save.
    if matches!(method, "package.open" | "package.save") {
        app.session.use_resolved_file_path();
    }
    match method {
        "package.open" => {
            app.ui.frame_all = true;
            app.toast(format!("{} {}", crate::i18n::tr("An AI agent opened"), app.session.path.clone().unwrap_or_default()), false);
            app.after_command("file.open", &params, &result, previous_document, before);
        }
        "package.save" => app.toast(format!("{} {}", crate::i18n::tr("An AI agent saved"), app.session.path.clone().unwrap_or_default()), false),
        _ => {}
    }
    // The views and thumbnails follow what the agent opened or imported
    if matches!(method, "package.open" | "bitmap.import") {
        app.session.dirty = true;
    }
    Ok(result)
}

/// Agents in the open window: where the link stands (`port`, `starting`, `launchFlags`, `error`), the suite's
/// `AI-MCP` flag and whether agents may use the window now (the launcher's switch, or Let AI agents use this window
/// without the flag); `null` without a link.
#[cfg(not(target_arch = "wasm32"))]
fn agents_state(app: &MaterialCraftApp) -> Value {
    app.agents.as_ref().map_or(Value::Null, crate::agents::Agents::inspect)
}

#[cfg(target_arch = "wasm32")]
fn agents_state(_: &MaterialCraftApp) -> Value {
    Value::Null
}

/// The app's file authority for captures: it has no automation root, so every write is refused.
fn refuse_write(_path: &str, _png: &[u8]) -> Result<(), String> {
    Err(NO_WRITE_ROOT.to_owned())
}

/// The reply to one request: the framework's screenshot, input and dialog methods, `ui.input`, the app's table,
/// then the control hooks.
fn dispatch(
    app: &mut MaterialCraftApp,
    ctx: &egui::Context,
    host: &WindowHost,
    method: &str,
    params: &Value,
    #[cfg(not(target_arch = "wasm32"))] agent: Option<&std::sync::Arc<crate::agents::AgentScope>>,
) -> Reply {
    #[cfg(not(target_arch = "wasm32"))]
    if method == "command.run"
        && let Some(id @ ("view.3d.exportGeometry" | "view.3d.exportLayers" | "view.3d.createResource")) = params.get("id").and_then(Value::as_str)
    {
        let job = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        let arguments = params.get("params").unwrap_or(&Value::Null);
        let deferred = crate::cook::guard("mesh request", || {
            crate::edit_commit::flush_pending_text(app);
            crate::view3d::MeshExport::defer(app, ctx, id, Some((job, arguments)), agent).map_err(str::to_owned)
        });
        match deferred {
            Ok(true) => return Reply::AfterJob(job),
            Err(message) => return Reply::Done(err(message)),
            Ok(false) => {}
        }
    }

    // No canvas maps document coordinates yet
    let documents = |_: usize, _: Pos2| -> Option<Pos2> { None };
    match method {
        "ui.screenshot" => return screenshot_request(params),
        "ui.input" => {
            let Some(list) = params.get("events").and_then(Value::as_array) else {
                return Reply::from_result(Err("`events` (an array) is required".into()));
            };

            let queued = parse_events(list).and_then(|calls| {
                // Validate the whole input sequence before queuing its first event
                calls.iter().try_for_each(|(method, params)| {
                    synthetic::input_method(method, params, host, ViewportId::ROOT, &documents)
                        .unwrap_or_else(|| Err(format!("`{method}` is not an input method")))
                })
            });
            return after_input(queued);
        }
        _ => {}
    }
    let read_as_production;
    let params = if matches!(method, "ui.click" | "ui.focus") {
        match production_target(method, params, host) {
            Ok(read) => read_as_production = read,
            Err(e) => return Reply::from_result(Err(e)),
        }
        &read_as_production
    } else {
        params
    };
    if let Some(queued) = synthetic::input_method(method, params, host, ViewportId::ROOT, &documents) {
        return after_input(queued);
    }

    if let Some(result) = WindowDialogs::of(ctx, &WindowKey::main()).with(|dialog_host| dialogs::dialog_method(dialog_host, ctx, method, params)) {
        return Reply::from_result(result);
    }

    if let Some(reply) = app_method(app, ctx, method, params) {
        return Reply::Done(reply);
    }

    crate::control_hooks::handle(app, ctx, method, params).unwrap_or_else(|| Reply::Done(err(format!("unknown method `{method}`"))))
}

/// `ui.click` and `ui.focus` params as the framework reads them, from the target forms the production app took:
/// `{label|id, index?}`, also wrapped in `target`. A label the framework's own lookup takes as it is stays a label.
/// Otherwise the label names the `index`th widget (default the first) in reading order, as production picked it: the
/// enabled widgets that take the action, else any widget with that name, else with that description, else one an open
/// modal hides. A click then presses the pointer at its centre, as production's click did; a focus names its id.
fn production_target(method: &str, params: &Value, host: &WindowHost) -> Result<Value, String> {
    let Some(mut p) = params.as_object().cloned() else { return Ok(params.clone()) };
    if let Some(Value::Object(target)) = p.get("target").cloned() {
        p.remove("target");
        p.extend(target);
    }
    let index = match p.remove("index") {
        None => None,
        Some(index) => Some(index.as_u64().ok_or("`index` must be a whole number")? as usize),
    };
    let (Some(label), Some(tree)) = (p.get("label").and_then(Value::as_str).map(str::to_owned), host.access_tree_view(ViewportId::ROOT)) else {
        return Ok(Value::Object(p));
    };
    let label = label.as_str();
    let action = if method == "ui.click" { Declared::Click } else { Declared::Focus };
    if index.is_none() && access::resolve(&tree, &access::NodeTarget::Label(label.to_owned()), action).is_ok() {
        return Ok(Value::Object(p));
    }
    let Some(key) = labelled(&tree, label, action, index.is_some()).get(index.unwrap_or(0)).copied() else {
        // No widget has that name at all: the framework's lookup says so in its own words.
        return match index {
            Some(index) => Err(format!("no widget labelled {label:?} at index {index}")),
            None => Ok(Value::Object(p)),
        };
    };
    p.remove("label");
    if method == "ui.focus" {
        p.insert("id".into(), json!(key.raw().to_string()));
    } else {
        let centre = tree.bounds_of(key).ok_or_else(|| format!("the widget labelled {label:?} has no place on the screen"))?.center();
        p.insert("x".into(), json!(centre.x));
        p.insert("y".into(), json!(centre.y));
    }
    Ok(Value::Object(p))
}

/// The widgets named `label` (ignoring case and surrounding space) in reading order. `counted` (a request with an
/// `index`): every one the tree has, shown or behind an open modal, as production's tree listed them. Otherwise the
/// first group that has any: the shown, enabled ones that take `action`; any shown one; the shown ones it describes;
/// the shown ones that take `action` and whose name holds it (a card whose name joins its description); the ones an
/// open modal hides.
fn labelled(tree: &AccessTree, label: &str, action: Declared, counted: bool) -> Vec<NodeKey> {
    let plain = |text: &str| {
        let text = text.trim();
        text.strip_suffix(':').unwrap_or(text).trim().to_lowercase()
    };
    let label = plain(label);
    let reported: HashSet<NodeKey> = tree.keys().into_iter().collect();
    let (mut order, mut walked) = (Vec::new(), HashSet::new());
    let mut pending: Vec<NodeKey> = tree.root_key().into_iter().collect();
    while let Some(key) = pending.pop() {
        if walked.insert(key) {
            order.push(key);
            pending.extend(tree.children_of(key).into_iter().rev());
        }
    }
    let is = |text: Option<&str>| text.is_some_and(|text| plain(text) == label);
    if counted {
        return order.into_iter().filter(|key| is(name(tree, *key))).collect();
    }
    let named = |key: NodeKey| reported.contains(&key) && is(name(tree, key));
    let takes = |key: NodeKey| reported.contains(&key) && !tree.is_disabled_key(key) && tree.declares_key(key, action);
    let groups: [&dyn Fn(NodeKey) -> bool; 5] = [
        &|key| named(key) && takes(key),
        &named,
        &|key| reported.contains(&key) && is(tree.description_of(key)),
        &|key| takes(key) && name(tree, key).is_some_and(|name| plain(name).contains(&label)),
        &|key| !reported.contains(&key) && is(name(tree, key)),
    ];
    groups.iter().map(|wanted| order.iter().copied().filter(|key| wanted(*key)).collect::<Vec<_>>()).find(|found| !found.is_empty()).unwrap_or_default()
}

/// The reply to queued input: once the app has processed it, or the error that queued none.
fn after_input(queued: Result<(), String>) -> Reply {
    match queued {
        Ok(()) => Reply::AfterInput,
        Err(e) => Reply::from_result(Err(e)),
    }
}

/// `ui.screenshot {region?}`: the main window, answered inline once the capture settles.
fn screenshot_request(params: &Value) -> Reply {
    match screenshot::ScreenshotParams::from_params(params) {
        Ok(capture) if capture.path.is_some() => Reply::from_result(Err(NO_WRITE_ROOT.to_owned())),
        Ok(capture) => Reply::screenshot(NEXT_TOKEN.fetch_add(1, Ordering::Relaxed), capture, ViewportId::ROOT),
        Err(e) => Reply::from_result(Err(e)),
    }
}

fn point(v: &Value, key: &str) -> Option<Pos2> {
    let a = v.get(key)?.as_array()?;
    let (x, y) = (a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32);
    (x.is_finite() && y.is_finite()).then(|| pos2(x, y))
}

/// The framework's name for the event's `button`.
fn button(v: &Value) -> &'static str {
    match v.get("button").and_then(Value::as_str) {
        Some("right" | "secondary") => "right",
        Some("middle") => "middle",
        _ => "left",
    }
}

/// The framework's modifier flags for the event's `modifiers` names.
fn modifiers(v: &Value) -> Value {
    let mut m = Map::new();
    for k in v.get("modifiers").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        let flag = match k.to_ascii_lowercase().as_str() {
            // A shortcut's Ctrl is Command on macOS, where the real Control key is a different chord; the
            // framework's `command` is Command on macOS and Ctrl elsewhere
            "ctrl" | "control" | "cmd" | "command" | "meta" => "command",
            "shift" => "shift",
            "alt" | "option" => "alt",
            _ => continue,
        };
        m.insert(flag.into(), Value::Bool(true));
    }
    Value::Object(m)
}

/// Checks `params` as the framework's input method `method` reads them.
fn check_input(method: &str, params: &Value) -> Result<(), String> {
    match method {
        "ui.click" => Click::from_params(params).map(drop),
        "ui.move" => Move::from_params(params).map(drop),
        "ui.wheel" => Wheel::from_params(params).map(drop),
        "ui.key" => KeyPress::from_params(params).map(drop),
        "ui.release" => Release::from_params(params).map(drop),
        // `ui.type` takes any string, which the event's `text` already is.
        _ => Ok(()),
    }
}

/// The framework input calls (method and params) a list of event descriptions equals, in order: `move` is a
/// `ui.move`, `down` a held `ui.click` and `up` a `ui.release`, `click` a `ui.click` and `doubleClick` two, `drag`
/// a held press, `steps` moves and a release, `scroll` a `ui.wheel`, `key` a `ui.key` and `text` a `ui.type`. Each
/// call is checked as the framework reads it, so a bad event refuses the whole list before any input is queued.
pub fn parse_events(list: &[Value]) -> Result<Vec<(String, Value)>, String> {
    const MAX_INPUT_CALLS: usize = 10_000;
    let mut calls = Vec::new();
    for (i, e) in list.iter().enumerate() {
        let ty = e.get("type").and_then(Value::as_str).ok_or(format!("event {i}: `type` is required"))?;
        let mods = modifiers(e);
        let need = |k: &str| point(e, k).ok_or(format!("event {i} ({ty}): `{k}` [x, y] is required"));
        let event: Vec<(&str, Value)> = match ty {
            "move" => {
                let pos = need("pos")?;
                vec![("ui.move", json!({"x": pos.x, "y": pos.y, "modifiers": mods}))]
            }
            "down" => {
                let pos = need("pos")?;
                vec![("ui.click", json!({"x": pos.x, "y": pos.y, "button": button(e), "hold": true, "modifiers": mods}))]
            }
            "up" => {
                let pos = need("pos")?;
                vec![("ui.release", json!({"x": pos.x, "y": pos.y, "button": button(e)}))]
            }
            "click" | "doubleClick" => {
                let pos = need("pos")?;
                let times = if ty == "click" { 1 } else { 2 };
                vec![("ui.click", json!({"x": pos.x, "y": pos.y, "button": button(e), "modifiers": mods})); times]
            }
            "drag" => {
                let (from, to) = (need("from")?, need("to")?);
                let steps = e.get("steps").and_then(Value::as_u64).unwrap_or(8).clamp(1, 120) as usize;
                let mut drag = vec![("ui.click", json!({"x": from.x, "y": from.y, "button": button(e), "hold": true, "modifiers": mods}))];
                for s in 1..=steps {
                    let at = from + (to - from) * (s as f32 / steps as f32);
                    drag.push(("ui.move", json!({"x": at.x, "y": at.y, "modifiers": mods})));
                }
                drag.push(("ui.release", json!({"x": to.x, "y": to.y, "button": button(e)})));
                drag
            }
            "scroll" => {
                let pos = need("pos")?;
                let d = point(e, "delta").unwrap_or(pos2(0.0, -120.0));
                vec![("ui.wheel", json!({"x": pos.x, "y": pos.y, "dx": d.x, "dy": d.y, "modifiers": mods}))]
            }
            "key" => {
                let name = e.get("key").and_then(Value::as_str).ok_or(format!("event {i} (key): `key` is required"))?;
                vec![("ui.key", json!({"key": name, "modifiers": mods}))]
            }
            "text" => {
                let t = e.get("text").and_then(Value::as_str).ok_or(format!("event {i} (text): `text` is required"))?;
                vec![("ui.type", json!({"text": t}))]
            }
            other => return Err(format!("event {i}: unknown type `{other}`")),
        };
        for (method, params) in event {
            check_input(method, &params).map_err(|e| format!("event {i} ({ty}): {e}"))?;
            calls.push((method.to_owned(), params));
        }

        if calls.len() > MAX_INPUT_CALLS {
            return Err("too many input events".into());
        }
    }

    Ok(calls)
}

/// Recursive JSON merge: objects merge key by key, anything else in `patch` replaces `dst`.
fn merge_json(dst: &mut Value, patch: &Value) {
    match (dst, patch) {
        (Value::Object(d), Value::Object(p)) => {
            for (k, v) in p {
                match d.get_mut(k) {
                    Some(slot) => merge_json(slot, v),
                    None => {
                        d.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (slot, v) => *slot = v.clone(),
    }
}

/// Runs one method of the app's table and returns its `{ok, result}` or `{ok, error}` reply; a method the table
/// does not have is an error. A panic inside the method is an error reply and resets the cook state.
pub fn handle(app: &mut MaterialCraftApp, ctx: &egui::Context, method: &str, p: &Value) -> Value {
    app_method(app, ctx, method, p).unwrap_or_else(|| err(format!("unknown method `{method}`")))
}

/// [`handle`]'s table behind the panic guard; `None` for a method it does not have.
fn app_method(app: &mut MaterialCraftApp, ctx: &egui::Context, method: &str, p: &Value) -> Option<Value> {
    match crate::cook::guard("control request", || Ok(handle_inner(app, ctx, method, p))) {
        Ok(v) => v,
        Err(e) => {
            app.session.dirty = false;
            Some(err(e))
        }
    }
}

fn handle_inner(app: &mut MaterialCraftApp, ctx: &egui::Context, method: &str, p: &Value) -> Option<Value> {
    Some(match method {
        "ping" => ok(json!("pong")),
        "ui.resize" => {
            const MIN_WINDOW_POINTS: f64 = 640.0;
            const MAX_WINDOW_POINTS: f64 = 7680.0;
            let size = |key: &str| {
                p.get(key).and_then(Value::as_f64).filter(|value| value.is_finite()).map(|value| value.clamp(MIN_WINDOW_POINTS, MAX_WINDOW_POINTS) as f32)
            };

            match (size("width"), size("height")) {
                (Some(w), Some(h)) => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(w, h)));
                    ok(Value::Null)
                }
                _ => err("`width` and `height` (points, 640..7680) are required"),
            }
        }
        "command.run" => {
            let Some(id) = p.get("id").and_then(Value::as_str) else { return Some(err("`id` is required")) };
            let params = p.get("params").cloned().unwrap_or(Value::Null);

            // Commit held text before a command can move its target
            crate::edit_commit::flush_pending_text(app);
            if let Some(result) = crate::graph::view_tabs::run(app, id, &params) {
                return Some(match result {
                    Ok(value) => ok(value),
                    Err(error) => err(error),
                });
            }

            if matches!(id, "view.3d.saveRender" | "view.3d.exportGeometry" | "view.3d.exportLayers" | "view.3d.createResource" | "view.2d.copyImage") {
                return Some(displayed_command(app, ctx, id, &params));
            }

            let view_before_edit = crate::graph::view_tabs::before_edit(app, id);
            let pinned_before = crate::history::before_pinned_edit(app, &params);
            let previous_document = app.session.has_package().then_some(app.session.document_id);
            match crate::cook::guard("command request", || {
                Ok(crate::view2d::with_background(app, id, &params, |session| {
                    materialcraft_engine::commands::execute_request(session, id, &params).map_err(|error| error.to_string())
                }))
            }) {
                Ok(Ok(v)) => {
                    app.after_command(id, &params, &v, previous_document, view_before_edit);
                    crate::history::after_pinned_edit(app, pinned_before);
                    app.show_pattern_selection(id, &params, &v);
                    ok(v)
                }
                Ok(Err(e)) => err(e),
                Err(e) => {
                    app.session.dirty = false;
                    err(e)
                }
            }
        }
        "command.list" => {
            let mut commands = materialcraft_engine::commands::list(&app.session, p.get("filter").and_then(Value::as_str));
            if let Some(rows) = commands.as_array_mut() {
                for row in rows {
                    if let Some(enabled) = row["id"].as_str().and_then(|id| crate::graph::view_tabs::enabled(app, id)) {
                        row["enabled"] = json!(enabled);
                    }
                }
            }
            ok(commands)
        }
        "session.inspect" => {
            match crate::cook::guard("session.inspect", || {
                app.session.cook_if_dirty();
                if app.session.graph().is_err() {
                    return Err(format!("invalid graph {}", app.session.graph));
                }

                let mut inspection = materialcraft_engine::inspect::session(&app.session, None);
                inspection["graphTabs"] = crate::graph::view_tabs::inspect(app);
                Ok(inspection)
            }) {
                Ok(v) => ok(v),
                Err(e) => {
                    app.session.dirty = false;
                    err(e)
                }
            }
        }
        "ui.inspect" => inspect(app, ctx, p),
        "ui.menu.list" => ok(crate::menus::list(app, ctx)),
        "ui.menu.invoke" => {
            let Some(id) = p.get("id").and_then(Value::as_str) else { return Some(err("`id` is required")) };
            if !crate::menus::implemented(id) {
                return Some(err(format!("menu item `{id}` is not implemented")));
            }

            let modality = crate::shell::modality::Modality::capture(app, ctx);
            if let crate::shell::modality::Modality::Blocked(blocker) = modality
                && !modality.allows(id)
            {
                return Some(err(format!("menu item `{id}` cannot run while {} is open", blocker.name())));
            }

            crate::menus::invoke(app, ctx, id);
            ok(Value::Null)
        }
        "ui.set" => {
            // Apply hook keys separately after merging the state
            let mut patch = p.clone();
            let keys = match crate::control_hooks::SetKeys::take(&mut patch).and_then(|keys| keys.validate_view(app)) {
                Ok(keys) => keys,
                Err(e) => return Some(err(e)),
            };

            let brightness = patch.get_mut("prefs").and_then(Value::as_object_mut).and_then(|prefs| prefs.remove("brightness"));
            let mut cur = serde_json::to_value(&app.ui).unwrap_or(Value::Null);
            if patch.is_object() {
                merge_json(&mut cur, &patch);
            }

            match serde_json::from_value::<crate::state::UiState>(cur) {
                Ok(mut ui) => {
                    if patch.get("shortcutOverrides").is_some() && !ui.shortcut_overrides.load_notes().is_empty() {
                        return Some(err("shortcutOverrides contains entries that could not be loaded"));
                    }

                    if !ui.graph_camera.projects() {
                        return Some(err("graph camera pan exceeds the drawing coordinate range"));
                    }

                    let click = ui
                        .shortcut_overrides
                        .iter()
                        .find_map(|(command, keys)| Some((command, keys.iter().find(|key| crate::material_craft_app::is_click(key))?)));
                    if let Some((command, key)) = click {
                        return Some(err(format!("shortcutOverrides.{command}: `{key}` is a mouse press, and these shortcuts take keys")));
                    }

                    ui.graph_camera = ui.graph_camera.sanitized();
                    ui.image_camera = ui.image_camera.sanitized();
                    if let Some(level) = brightness {
                        crate::settings::apply_brightness(&mut ui, level);
                    }

                    // Keep the unsaved draft while Preferences stays open
                    let (was_open, preferences) = (app.ui.windows.preferences, std::mem::take(&mut app.ui.preferences));
                    app.ui = ui;
                    if app.ui.windows.preferences {
                        app.ui.preferences = preferences;
                    } else if was_open {
                        crate::preferences::discard(app);
                    }
                    keys.apply(app);

                    // Apply history, grid, cache and camera preferences immediately
                    app.apply_prefs();
                    ok(Value::Null)
                }
                Err(e) => err(format!("invalid UI state: {e}")),
            }
        }
        "view.screenshot" => {
            let shown = if p.get("view").and_then(Value::as_str) == Some("2d") {
                app.view2d.screenshot_pixels()
            } else {
                match app.view3d.read_frame() {
                    Ok(frame) => frame,
                    Err(message) => return Some(err(message)),
                }
            };

            let Some((width, height, pixels)) = shown else { return Some(err("that view has not drawn anything yet")) };
            match view_capture(width, height, &pixels, app.agent_request) {
                Ok(image) => ok(image),
                Err(e) => err(format!("could not encode the view: {e}")),
            }
        }
        _ => return None,
    })
}

/// Prefer the displayed resolution over a second copy of the PNG. Leave room for
/// the request id, dimensions and JSON envelope in the desktop server's reply.
fn view_capture(width: u32, height: u32, pixels: &[u8], agent: bool) -> Result<Value, String> {
    const ENVELOPE_BYTES: usize = 1024;
    const PAYLOAD: usize = craft_automation::protocol::MAX_RESPONSE_BYTES - ENVELOPE_BYTES;

    if width == 0 || height == 0 {
        return Err("empty view".into());
    }

    let source = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(width, height, pixels).ok_or("invalid view dimensions")?;
    let longest = width.max(height);
    let (mut side, byte_limit) = match agent {
        #[cfg(not(target_arch = "wasm32"))]
        true => {
            use materialcraft_automation::budgets::{MAX_PNG_BYTES, MAX_PNG_SIDE};
            (longest.min(MAX_PNG_SIDE), MAX_PNG_BYTES)
        }
        _ => (longest, PAYLOAD / 4 * 3),
    };

    loop {
        let scaled = |n: u32| (u64::from(n) * u64::from(side) / u64::from(longest)).max(1) as u32;
        let (output_width, output_height) = (scaled(width), scaled(height));
        let resized = (side < longest).then(|| image::imageops::thumbnail(&source, output_width, output_height));
        let rgba = resized.as_ref().map_or(pixels, |image| image.as_raw().as_slice());
        let png = screenshot::encode_png(output_width as usize, output_height as usize, rgba)?;

        if png.len() <= byte_limit {
            drop(resized);
            let encoded = base64::engine::general_purpose::STANDARD.encode(png);
            let mut result = json!({"mime": "image/png", "width": output_width, "height": output_height});
            if side < longest {
                result["sourceWidth"] = json!(width);
                result["sourceHeight"] = json!(height);
            }
            if encoded.len() <= PAYLOAD / 2 {
                result["png"] = Value::String(encoded.clone());
            }
            result["base64"] = Value::String(encoded);
            return Ok(result);
        }

        if side == 1 {
            return Err("view exceeds the reply limit".into());
        }

        // Estimate area from compressed size and shrink the longest edge by at least a tenth
        const MAX_RETRY_SCALE: f64 = 0.9;
        let scale = (byte_limit as f64 / png.len() as f64).sqrt().min(MAX_RETRY_SCALE);
        side = (f64::from(side) * scale).max(1.0) as u32;
    }
}

/// Popups come after the dock contents in tree order. With a large Library even the
/// first menu item can fall outside the default page. Keep explicit limits unchanged.
fn inspected_widgets(host: &WindowHost, ctx: &egui::Context, params: &Value) -> Result<Value, String> {
    use craft_ui::runtime::overlay;
    let mut filters: Map<String, Value> =
        params.as_object().into_iter().flatten().filter(|(key, _)| WIDGET_FILTERS.contains(&key.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();

    // A single role has uniform priority and a focused query can return at most one widget
    let prioritize_menu = filters.get("limit").is_none_or(Value::is_null)
        && filters.get("role").is_none_or(Value::is_null)
        && filters.get("focused").and_then(Value::as_bool) != Some(true)
        && overlay::top(ctx).and_then(|id| overlay::entry(ctx, id)).is_some_and(|entry| entry.keys == craft_behavior::OwnerClass::Menu);

    if prioritize_menu {
        filters.insert("limit".into(), json!(u64::MAX));
    }

    let mut result = access::inspect(host, ViewportId::ROOT, &Value::Object(filters))?;
    if prioritize_menu
        && let Some(widgets) = result["widgets"].as_array_mut()
        && widgets.len() > access::DEFAULT_LIMIT as usize
    {
        widgets.sort_by_key(|widget| !widget["role"].as_str().is_some_and(|role| role.starts_with("Menu")));
        widgets.truncate(access::DEFAULT_LIMIT as usize);
        result["truncated"] = Value::Bool(true);
    }

    Ok(result)
}

/// `ui.inspect`: the framework's widget listing (when the window has an access tree), the app's state, then the
/// control hooks' fields.
fn inspect(app: &mut MaterialCraftApp, ctx: &egui::Context, p: &Value) -> Value {
    let mut reply = Map::new();
    let host = WindowHost::of(ctx);

    // The accessibility tree exists only after the first frame
    if host.access_tree_view(ViewportId::ROOT).is_some() {
        match inspected_widgets(&host, ctx, p) {
            Ok(Value::Object(widgets)) => reply.extend(widgets),
            Ok(_) => {}
            Err(e) => return err(e),
        }
    }

    let shown: &MaterialCraftApp = app;
    let rect = |r: egui::Rect| json!([r.min.x, r.min.y, r.width(), r.height()]);
    let target = crate::graph::editor_target::EditorTarget::resolve(shown);
    let toasts = craft_ui::runtime::toast::cards(ctx, &WindowKey::main());

    let fields = json!({
        "state": shown.ui,
        "unsaved": crate::unsaved::held(shown),
        "graphView": rect(shown.graph.view),
        "graphTabs": crate::graph::view_tabs::inspect(shown),
        "selection": shown.session.selection,
        "inspectedNode": shown.graph.inspected_node,
        "inspectedGraph": shown.inspected_graph.map(|target| json!({"document": target.document, "graph": target.graph})),
        "inspectedPackage": shown.inspected_package,
        "inspectedFolder": shown.inspected_folder.as_ref().map(|(document, path)| json!({"document": document, "folder": path})),
        "inspectedResource": shown.inspected_resource.as_ref().map(|(document, name)| json!({"document": document, "name": name})),
        "subgraph": match target {
            crate::graph::editor_target::EditorTarget::Function => shown.function_editor.as_ref()
                .map(|editor| json!({"kind": "function", "graph": shown.session.graph, "node": editor.node, "target": editor.command_target(), "selection": editor.selection, "selectedWires": editor.selected_wire_refs(shown), "inspectedNode": editor.inspected_node})),
            crate::graph::editor_target::EditorTarget::Pattern => shown.pattern_editor.as_ref()
                .map(|editor| json!({"kind": "pattern", "graph": editor.graph, "node": editor.node.0, "selection": editor.selection, "selectedWires": editor.selected_wire_refs(shown), "inspectedNode": editor.inspected_node})),
            crate::graph::editor_target::EditorTarget::Material => None,
        },
        "annotationSelection": shown.session.annotation_selection,
        "annotationTarget": shown.session.annotation_target,
        "fps": shown.fps,
        "uiMs": shown.ui_ms,
        "cooking": shown.cooker.busy(),
        "cookProgress": crate::cook::progress(shown).map(|p| json!({"parentSize": p.size, "completedNodes": p.count(), "totalNodes": p.total})),
        "render3dMs": shown.view3d.render_ms,
        "render3dBackend": shown.view3d.backend(),
        "render3dBusy": shown.view3d.busy(),
        "render3dFrames": shown.view3d.renders,
        "render3dGpuFrames": shown.view3d.gpu_renders,
        "toasts": toasts.iter().map(|card| json!({
            "text": card.toast.message.as_str(),
            "error": card.toast.tone == Tone::Bad,
        })).collect::<Vec<_>>(),
        "dialogs": WindowDialogs::of(ctx, &WindowKey::main()).with(|dialog_host| dialogs::inspect(dialog_host)),
        "agents": agents_state(shown),
    });
    if let Value::Object(fields) = fields {
        reply.extend(fields);
    }

    // Insert completed arrays directly so json! never serializes their elements twice
    for (name, items) in [("pins", &shown.graph.pins), ("frames", &shown.graph.frames), ("comments", &shown.graph.comments)] {
        let entries = items.iter().map(|(id, bounds)| json!({"id": id, "rect": rect(*bounds)})).collect();
        reply.insert(name.into(), Value::Array(entries));
    }

    let nodes = shown.graph.rects.iter().map(|(id, bounds)| json!({"id": id.0, "rect": rect(*bounds)})).collect();
    let ports = shown
        .graph
        .ports
        .iter()
        .map(|port| {
            json!({
                "node": port.node.0,
                "port": port.port,
                "label": port.label,
                "output": port.output,
                "pos": [port.pos.x, port.pos.y],
            })
        })
        .collect();
    reply.insert("nodes".into(), Value::Array(nodes));
    reply.insert("ports".into(), Value::Array(ports));

    crate::control_hooks::inspect(app, ctx, &mut reply);
    ok(Value::Object(reply))
}

/// Give a programmatic command the same currently displayed bytes the toolbar or dialog uses
fn displayed_command(app: &mut MaterialCraftApp, ctx: &egui::Context, id: &str, params: &Value) -> Value {
    use materialcraft_engine::DisplaySnapshot;

    let snapshot = match id {
        "view.3d.saveRender" => match app.view3d.read_frame() {
            Ok(frame) => frame.map(|(width, height, pixels)| DisplaySnapshot::render(width, height, pixels)),
            Err(message) => return err(message),
        },
        "view.3d.exportGeometry" | "view.3d.exportLayers" => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let snapshot = if id == "view.3d.exportLayers" {
                    crate::view3d::displayed_layers(app)
                } else {
                    crate::view3d::displayed_mesh(app).map(DisplaySnapshot::geometry)
                };
                match snapshot {
                    Ok(snapshot) => Some(snapshot),
                    Err(message) => return err(message),
                }
            }
            #[cfg(target_arch = "wasm32")]
            {
                return err("exporting geometry by path needs the desktop app");
            }
        }
        "view.3d.createResource" => match crate::view3d::displayed_mesh(app) {
            Ok(mesh) => Some(DisplaySnapshot::geometry(mesh)),
            Err(message) => return err(message),
        },
        "view.2d.copyImage" => match crate::view2d::copy_snapshot(app) {
            Ok(snapshot) => snapshot,
            Err(message) => return err(message),
        },
        _ => return err(format!("unknown display command `{id}`")),
    };

    let Some(snapshot) = snapshot else { return err("that view has not drawn anything yet") };

    run_displayed(app, ctx, id, params, snapshot)
}

/// Execute the same command for immediate and worker-prepared display snapshots.
pub(crate) fn run_displayed(
    app: &mut MaterialCraftApp,
    ctx: &egui::Context,
    id: &str,
    params: &Value,
    snapshot: materialcraft_engine::DisplaySnapshot,
) -> Value {
    use materialcraft_engine::DisplaySnapshot;

    app.session.begin_display_handoff(snapshot);
    let result = crate::cook::guard("command request", || {
        Ok(materialcraft_engine::commands::execute_request(&mut app.session, id, params).map_err(|error| error.to_string()))
    });
    let output = app.session.finish_display_handoff();

    match result {
        Ok(Ok(value)) if id == "view.2d.copyImage" => {
            let Some((width, height, pixels, premultiplied)) = output.and_then(DisplaySnapshot::into_image) else {
                return err("the copy command returned no displayed image");
            };

            let size = [width as usize, height as usize];
            let image =
                if premultiplied { egui::ColorImage::from_rgba_premultiplied(size, &pixels) } else { egui::ColorImage::from_rgba_unmultiplied(size, &pixels) };
            match ClipboardHandle::of(ctx).offer(&[ClipItem::Image(std::sync::Arc::new(image))]) {
                Ok(_) => ok(value),
                Err(error) => err(format!("could not copy the image: {error}")),
            }
        }
        Ok(Ok(value)) => ok(value),
        Ok(Err(error)) | Err(error) => err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_host::{PickRequest, ScriptedFiles};

    #[test]
    fn input_events_become_frames() {
        let calls = |event: Value| parse_events(&[event]).unwrap();
        let methods = |calls: &[(String, Value)]| calls.iter().map(|(method, _)| method.clone()).collect::<Vec<_>>();

        // A click carries its own move to the point; a double click therefore gives more calls than a click.
        let click = calls(json!({"type": "click", "pos": [10, 20]}));
        let double = calls(json!({"type": "doubleClick", "pos": [10, 20]}));
        assert!(double.len() > click.len(), "{double:?}");
        assert!(methods(&double).iter().all(|method| method == "ui.click"), "{double:?}");

        // A drag holds its press over the moves and releases at the end.
        let drag = calls(json!({"type": "drag", "from": [0, 0], "to": [100, 0], "steps": 4}));
        let (first, rest) = drag.split_first().unwrap();
        let (last, moves) = rest.split_last().unwrap();
        assert_eq!((first.0.as_str(), &first.1["hold"]), ("ui.click", &json!(true)), "{drag:?}");
        assert_eq!(last.0, "ui.release", "{drag:?}");
        assert!(!moves.is_empty() && methods(moves).iter().all(|method| method == "ui.move"), "{drag:?}");
        let xs: Vec<f64> = moves.iter().filter_map(|(_, params)| params["x"].as_f64()).collect();
        assert!(xs.windows(2).all(|pair| pair[0] < pair[1]), "the moves head for `to`: {xs:?}");

        assert_eq!(methods(&calls(json!({"type": "key", "key": "Space"}))), ["ui.key"]);
        assert_eq!(methods(&calls(json!({"type": "text", "text": "blur"}))), ["ui.type"]);
        assert_eq!(methods(&calls(json!({"type": "scroll", "pos": [5, 5], "delta": [0, -60]}))), ["ui.wheel"]);

        assert!(parse_events(&[json!({"type": "key", "key": "NoSuchKey"})]).is_err());
        assert!(parse_events(&[json!({"type": "click"})]).is_err());
        assert!(parse_events(&[json!({"pos": [1, 2]})]).is_err());
        assert!(parse_events(&vec![json!({"type": "text", "text": "a"}); 10_001]).is_err());
    }

    fn app() -> MaterialCraftApp {
        MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::state::UiState::default())
    }

    /// Opens the unsaved-changes prompt as a user's Quit does: an edit leaves unsaved work, then the guard holds the
    /// quit for the prompt.
    fn hold_quit(app: &mut MaterialCraftApp, ctx: &egui::Context) {
        let edit = handle(app, ctx, "command.run", &json!({"id": "graph.rename", "params": {"name": "Held"}}));
        assert_eq!(edit["ok"], json!(true), "{edit}");
        assert!(app.session.modified);
        crate::unsaved::guard(app, crate::unsaved::Guarded::Quit);
        assert_eq!(crate::unsaved::held(app), Some(&crate::unsaved::Guarded::Quit));
    }

    /// `reply` is a refusal that names `blocker`, the one input is blocked behind.
    fn assert_refused_behind(reply: &Value, blocker: crate::shell::modality::Blocker, app: &MaterialCraftApp, ctx: &egui::Context) {
        assert_eq!(crate::shell::modality::Modality::capture(app, ctx), crate::shell::modality::Modality::Blocked(blocker));
        assert_eq!(reply["ok"], json!(false), "{reply}");
        assert!(reply["error"].as_str().is_some_and(|error| error.contains(blocker.name())), "{reply}");
    }

    #[test]
    fn a_menu_item_returns_an_error_behind_a_dialog() {
        let mut app = app();
        let ctx = egui::Context::default();
        hold_quit(&mut app, &ctx);

        let reply = handle(&mut app, &ctx, "ui.menu.invoke", &json!({"id": "ui.export"}));
        assert_refused_behind(&reply, crate::shell::modality::Blocker::UnsavedPrompt, &app, &ctx);
        assert!(!app.ui.windows.export);

        let list = handle(&mut app, &ctx, "ui.menu.list", &json!({}));
        assert!(list["result"].as_array().unwrap().iter().all(|item| item["enabled"] == json!(false)), "{list}");

        app.unsaved = None;
        let reply = handle(&mut app, &ctx, "ui.menu.invoke", &json!({"id": "ui.export"}));
        assert_eq!(reply["ok"], json!(true), "{reply}");
        assert!(app.ui.windows.export);
    }

    #[test]
    fn shortcuts_open_only_in_preferences_and_closing_it_frees_the_menus() {
        let mut app = app();
        let ctx = egui::Context::default();
        let list = handle(&mut app, &ctx, "ui.menu.list", &json!({}));

        assert!(list["result"].as_array().unwrap().iter().all(|item| item["id"] != "ui.help.shortcuts"));
        let removed = handle(&mut app, &ctx, "ui.menu.invoke", &json!({"id": "ui.help.shortcuts"}));

        assert_eq!(removed["ok"], json!(false), "{removed}");

        let page = handle(&mut app, &ctx, "ui.set", &json!({"preferencesPage": "shortcuts"}));

        assert_eq!(page["ok"], json!(true), "{page}");
        let open = handle(&mut app, &ctx, "ui.menu.invoke", &json!({"id": "ui.preferences"}));

        assert_eq!(open["ok"], json!(true), "{open}");
        assert_eq!(app.ui.preferences_page, "shortcuts");
        assert!(app.ui.windows.preferences);
        let reply = handle(&mut app, &ctx, "ui.menu.invoke", &json!({"id": "ui.export"}));
        assert_refused_behind(&reply, crate::shell::modality::Blocker::Dialog, &app, &ctx);

        let close = handle(&mut app, &ctx, "ui.set", &json!({"windows": {"preferences": false}}));

        assert_eq!(close["ok"], json!(true), "{close}");
        let reply = handle(&mut app, &ctx, "ui.menu.invoke", &json!({"id": "ui.export"}));

        assert_eq!(reply["ok"], json!(true), "{reply}");
    }

    #[test]
    fn a_menu_item_reports_the_blocker_behind_a_file_dialog_or_an_update_window() {
        let ctx = egui::Context::default();
        let mut behind_dialog = app();
        // A held service keeps the pick open, as a dialog on screen is.
        let files = std::sync::Arc::new(ScriptedFiles::held());
        behind_dialog.host = std::sync::Arc::new(behind_dialog.host.with_files(files.clone()));
        crate::native_dialogs::ask(&mut behind_dialog, PickRequest::open("document"), crate::native_dialogs::Then::OpenPackage);
        assert_eq!(files.requests().len(), 1);

        let open = handle(&mut behind_dialog, &ctx, "ui.menu.invoke", &json!({"id": "file.open"}));
        assert_eq!(open["ok"], json!(true), "{open}");
        assert_eq!(files.requests().len(), 1, "Open behind an open file dialog asks for no second pick");
        let reply = handle(&mut behind_dialog, &ctx, "ui.menu.invoke", &json!({"id": "file.save"}));
        assert_refused_behind(&reply, crate::shell::modality::Blocker::FileDialog, &behind_dialog, &ctx);
        let list = handle(&mut behind_dialog, &ctx, "ui.menu.list", &json!({}));
        let open = list["result"].as_array().unwrap().iter().find(|item| item["id"] == json!("file.open")).unwrap();
        assert_eq!(open["enabled"], json!(true), "{list}");

        let mut behind_update = app();
        crate::updates_ui::open_prompt_for_test(&mut behind_update);
        let reply = handle(&mut behind_update, &ctx, "ui.menu.invoke", &json!({"id": "ui.export"}));
        assert_refused_behind(&reply, crate::shell::modality::Blocker::Update, &behind_update, &ctx);
        assert!(!behind_update.ui.windows.export);
    }

    /// A click target in production's forms names one widget: a label several widgets share is the first in reading
    /// order, `index` counts on from it, `target` wraps the same fields, and an index past the widgets is refused.
    #[test]
    fn production_click_targets_pick_one_widget_in_reading_order() {
        let mut harness = egui_kittest::Harness::builder().with_size(vec2(1800.0, 1700.0)).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
            let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
            crate::view3d::inspect(&mut app, crate::view3d::Subject::Lights);
            app
        });
        WindowHost::of(&harness.ctx).keep_access_tree();
        harness.run_steps(4);
        let host = WindowHost::of(&harness.ctx);
        let tree = host.access_tree_view(ViewportId::ROOT).expect("a kept tree");
        let label = "Created";
        let lights = labelled(&tree, label, Declared::Click, false);
        let counted = labelled(&tree, label, Declared::Click, true);
        assert!(lights.len() > 1, "the lights have identically named creation controls");
        let pressed = |params: Value| {
            let read = production_target("ui.click", &params, &host).expect("a target");
            assert!(read.get("label").is_none() && read.get("index").is_none() && read.get("target").is_none(), "{read}");
            pos2(read["x"].as_f64().expect("x") as f32, read["y"].as_f64().expect("y") as f32)
        };
        let bounds = |key: NodeKey| tree.bounds_of(key).expect("bounds");
        assert!(bounds(lights[0]).contains(pressed(json!({"label": label}))));
        assert!(bounds(counted[1]).contains(pressed(json!({"target": {"label": label, "index": 1}}))));
        assert!(production_target("ui.click", &json!({"label": label, "index": counted.len()}), &host).is_err());
    }

    #[test]
    fn command_run_stays_available_behind_a_dialog() {
        let mut app = app();
        let ctx = egui::Context::default();
        hold_quit(&mut app, &ctx);
        let reply = handle(&mut app, &ctx, "command.run", &json!({"id": "edit.selectAll"}));
        assert_eq!(reply["ok"], json!(true), "{reply}");
        assert_eq!(crate::unsaved::held(&app), Some(&crate::unsaved::Guarded::Quit));
    }

    #[test]
    fn ui_set_merges_nested_objects_instead_of_resetting_siblings() {
        let mut app = app();
        let ctx = egui::Context::default();
        app.ui.prefs.ui_scale = 1.5;
        app.ui.prefs.autosave_minutes = 9;
        let r = handle(&mut app, &ctx, "ui.set", &json!({"prefs": {"snapToGrid": false}}));
        assert_eq!(r["ok"], json!(true), "{r}");
        assert!(!app.ui.prefs.snap_to_grid);
        assert_eq!(app.ui.prefs.ui_scale, 1.5);
        assert_eq!(app.ui.prefs.autosave_minutes, 9);
    }

    /// A mouse press among the shortcuts runs nothing, so it must not replace a command's keys.
    #[test]
    fn mouse_presses_stay_out_of_the_shortcuts() {
        let mut app = app();
        let ctx = egui::Context::default();
        let reply = handle(&mut app, &ctx, "ui.set", &json!({"shortcutOverrides": {"ui.newGraph": ["Cmd+Shift+K"]}}));
        assert_eq!(reply["ok"], json!(true), "{reply}");
        let reply = handle(&mut app, &ctx, "ui.set", &json!({"shortcutOverrides": {"ui.newGraph": ["Shift+MMB"]}, "prefs": {"autosaveMinutes": 7}}));
        assert!(reply["error"].as_str().is_some_and(|error| error.contains("ui.newGraph") && error.contains("Shift+MMB")), "{reply}");
        assert_eq!(app.ui.shortcut_overrides.get("ui.newGraph"), Some(&["Cmd+Shift+K".to_owned()][..]));
        assert_ne!(app.ui.prefs.autosave_minutes, 7);

        // A settings file keeps its keys, and a command with only mouse presses gets its default keys
        app.ui.shortcut_overrides.insert("ui.newGraph", vec!["Shift+MMB".into()]);
        app.ui.shortcut_overrides.insert("ui.newFunctionGraph", vec!["Shift+MMB".into(), "Cmd+Shift+K".into()]);
        app.ui.shortcut_overrides.insert("edit.paste", Vec::new());
        app.apply_prefs();
        let shortcuts: Vec<_> = app.ui.shortcut_overrides.iter().map(|(command, keys)| (command, keys.join(", "))).collect();
        assert_eq!(shortcuts, [("edit.paste", String::new()), ("ui.newFunctionGraph", "Cmd+Shift+K".to_owned())]);
    }

    #[test]
    fn ui_set_refuses_shortcut_patches_with_dropped_bindings() {
        let mut app = app();
        let ctx = egui::Context::default();
        app.ui.shortcut_overrides.insert("ui.newGraph", vec!["Cmd+Shift+K".into()]);
        app.ui.prefs.autosave_minutes = 9;
        let original = serde_json::to_value(&app.ui).unwrap();
        let mut keys = vec!["Cmd+N"; craft_keymap::MAX_BINDINGS];
        keys.push("Shift+MMB");

        for overrides in [json!({"ui.newGraph": keys}), json!([{"command": "ui.newGraph", "keys": keys}])] {
            let reply = handle(&mut app, &ctx, "ui.set", &json!({"shortcutOverrides": overrides, "prefs": {"autosaveMinutes": 7}}));
            assert!(reply["error"].as_str().is_some_and(|error| error.contains("shortcutOverrides")), "{reply}");
            assert_eq!(serde_json::to_value(&app.ui).unwrap(), original);
        }
    }

    #[test]
    fn ui_set_takes_the_old_brightness_levels() {
        let mut app = app();
        let ctx = egui::Context::default();
        let before = app.ui.prefs.appearance.clone();
        let r = handle(&mut app, &ctx, "ui.set", &json!({"prefs": {"brightness": "light"}}));
        assert_eq!(r["ok"], json!(true), "{r}");
        let (theme, mode) = crate::theme::Brightness::Light.choice();
        assert_eq!((app.ui.prefs.appearance.theme.as_ref(), app.ui.prefs.appearance.mode.as_ref()), (Some(&theme), Some(&mode)));
        assert_ne!(app.ui.prefs.appearance, before, "light is not the default level");
    }

    /// `ui.set` takes the saved accent names. An unknown name restores the theme's own indicator next frame.
    #[test]
    fn ui_set_takes_an_accent_and_the_frame_shows_it() {
        let ctx = egui::Context::default();
        MaterialCraftApp::install_headless_runtime(&ctx, None).expect("runtime");
        let fill = |app: &mut MaterialCraftApp| {
            eframe::App::raw_input_hook(app, &ctx, &mut egui::RawInput::default());
            let mut seen = None;
            ctx.run_ui(egui::RawInput::default(), |ui| {
                seen = Some(craft_ui::runtime::env::Env::of(ui).tokens.tokens().color(craft_theme::ColorToken::AccentIndicator));
            })
            .textures_delta
            .clear();
            seen.expect("a pass ran")
        };
        let mut app = app();
        let theme_color = fill(&mut app);
        let r = handle(&mut app, &ctx, "ui.set", &json!({"prefs": {"accent": "copper"}}));
        assert_eq!(r["ok"], json!(true), "{r}");
        assert_eq!(app.ui.prefs.accent, crate::theme::Accent::Copper);
        assert_ne!(fill(&mut app), theme_color, "the copper accent reached the frame");
        handle(&mut app, &ctx, "ui.set", &json!({"prefs": {"accent": "sepia"}}));
        assert_eq!(fill(&mut app), theme_color, "an unknown accent shows the theme's own");
    }

    /// Guards `ui.set` on engine-backed preferences (review on #347): the engine takes the new grid size at once,
    /// without a Preferences Apply.
    #[test]
    fn ui_set_applies_engine_backed_preferences() {
        let mut app = app();
        let ctx = egui::Context::default();
        let reply = handle(&mut app, &ctx, "ui.set", &json!({"prefs": {"gridSize": 48}}));
        assert_eq!(reply["ok"], json!(true), "{reply}");
        assert_eq!(app.session.grid_size, 48);
    }

    #[test]
    fn cache_commands_and_saved_preferences_stay_in_sync() {
        let mut app = app();
        let ctx = egui::Context::default();
        let reply = handle(&mut app, &ctx, "command.run", &json!({"id": "library.cache.configure", "params": {"diskMib": 256, "maxPreviews": 8000}}));

        assert_eq!(reply["ok"], json!(true), "{reply}");

        app.apply_prefs();

        assert_eq!(app.ui.prefs.library_cache, app.session.library_cache_prefs);
        assert_eq!(app.ui.prefs.library_cache.disk_mib, 256);

        let saved: crate::UiState = serde_json::from_value(serde_json::to_value(&app.ui).unwrap()).unwrap();
        let mut restored = MaterialCraftApp::headless(materialcraft_engine::sample_session(), saved);

        assert_eq!(restored.session.library_cache_prefs, app.session.library_cache_prefs);

        let reply = handle(&mut restored, &ctx, "ui.set", &json!({"prefs": {"libraryCache": {"diskMib": 32}}}));

        assert_eq!(reply["ok"], json!(true), "{reply}");

        restored.apply_prefs();

        assert_eq!(restored.session.library_cache_prefs.disk_mib, 32);
        assert_eq!(restored.session.library_cache_prefs.max_previews, 8000);

        let reply = handle(&mut restored, &ctx, "command.run", &json!({"id": "library.cache.clear"}));

        assert_eq!(reply["ok"], json!(true), "{reply}");
        assert_eq!(restored.session.library_cache_clear_epoch, 1);
    }

    #[test]
    fn cook_controls_restore_the_budget_and_route_through_the_session() {
        let mut app = app();
        let ctx = egui::Context::default();
        let update = json!({"id":"session.resources","params":{"cacheMib":0,"gpuFilters":false}});
        let reply = handle(&mut app, &ctx, "command.run", &update);
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(app.ui.prefs.cook_resources, app.session.cook_resources);
        let saved: crate::UiState = serde_json::from_value(serde_json::to_value(&app.ui).unwrap()).unwrap();
        let mut restored = MaterialCraftApp::headless(materialcraft_engine::sample_session(), saved);
        restored.session.graph_mut().unwrap().size = [5; 2];
        restored.session.cook();
        assert!(restored.session.blur_executor.is_none());
        assert!(restored.session.cache.lock().unwrap().is_empty());

        let reply = handle(&mut restored, &ctx, "ui.set", &json!({"prefs":{"cookResources":{"cacheMib":16}}}));
        assert_eq!(reply["ok"], true, "{reply}");
        restored.session.cook();
        assert!(!restored.session.cache.lock().unwrap().is_empty());
        assert!(!restored.session.cook_resources.gpu_filters);
    }

    #[test]
    fn ui_set_clamps_camera_zoom() {
        let mut app = app();
        let ctx = egui::Context::default();
        let r = handle(&mut app, &ctx, "ui.set", &json!({"graphCamera": {"zoom": 0.0}, "imageCamera": {"zoom": 0.0, "fit": false}}));
        assert_eq!(r["ok"], json!(true), "{r}");
        assert!(app.ui.graph_camera.zoom > 0.0);
        assert!(app.ui.image_camera.zoom > 0.0);
        let c = &app.ui.graph_camera;
        assert!((c.pan[0] + 100.0 / f64::from(c.zoom)).is_finite());
    }

    #[test]
    fn session_inspect_panic_returns_error_and_resets_cook_state() {
        let mut app = app();
        let ctx = egui::Context::default();
        app.session.graph_mut().unwrap().size = [6; 2];
        app.session.cook();
        let valid_graph = app.session.graph;
        app.session.graph = app.session.graph.wrapping_add(1_000);
        app.session.dirty = true;
        let r = handle(&mut app, &ctx, "session.inspect", &json!({}));
        assert_eq!(r["ok"], json!(false), "{r}");
        assert!(!app.session.dirty, "cook state not reset after panic: dirty={}", app.session.dirty);
        app.session.graph = valid_graph;
        let r = handle(&mut app, &ctx, "session.inspect", &json!({}));
        assert_eq!(r["ok"], json!(true), "{r}");
    }

    /// The whole app with a control channel attached, as `--control` attaches one, and the sender a client writes to.
    fn channel_harness() -> (egui_kittest::Harness<'static, MaterialCraftApp>, std::sync::mpsc::Sender<craft_automation::ControlRequest>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = app();
        app.control = Some(craft_automation::ControlChannel::new(rx));
        let mut harness = egui_kittest::Harness::builder().with_size(vec2(1440.0, 900.0)).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
            app
        });
        WindowHost::of(&harness.ctx).keep_access_tree();
        harness.run_steps(4);
        (harness, tx)
    }

    /// Sends one request through the channel and steps frames until its reply arrives.
    fn request(
        harness: &mut egui_kittest::Harness<'static, MaterialCraftApp>,
        tx: &std::sync::mpsc::Sender<craft_automation::ControlRequest>,
        method: &str,
        params: Value,
    ) -> Value {
        let (request, reply) = craft_automation::ControlRequest::new(method, params);
        tx.send(request).expect("the channel is open");
        for _ in 0..30 {
            harness.step();
            if let Ok(value) = reply.try_recv() {
                return value;
            }
        }
        panic!("no reply to {method}");
    }

    fn refused(reply: &Value, says: &str) {
        assert_eq!(reply["ok"], json!(false), "{reply}");
        assert!(reply["error"].as_str().is_some_and(|error| error.contains(says)), "expected `{says}`: {reply}");
    }

    #[test]
    fn graph_tab_shortcuts_and_control_ids_follow_the_saved_graph_across_deletions() {
        let (mut h, tx) = channel_harness();
        for name in ["Draft", "Middle", "Detail"] {
            h.state_mut().run("file.new", json!({"template": "empty", "name": name})).unwrap();
        }

        let detail = h.state().session.graph;
        let inspected = request(&mut h, &tx, "ui.inspect", json!({"limit": 1}));
        let rows = inspected["result"]["graphTabs"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        let original = rows[0]["id"].as_u64().unwrap();
        let opened = request(&mut h, &tx, "ui.graph.openTab", json!({"breadcrumb": 0}));
        let other = opened["result"]["tab"].as_u64().unwrap();
        assert_ne!(original, other);
        let run = |h: &mut egui_kittest::Harness<'static, MaterialCraftApp>, id: &str, params: Value| {
            let reply = request(h, &tx, "command.run", json!({"id": id, "params": params}));
            assert_eq!(reply["ok"], true, "{reply}");
            reply["result"].clone()
        };
        run(&mut h, "graph.open", json!({"graph": "Middle"}));
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::PageUp);
        h.run_steps(3);

        assert_eq!(h.state().session.graph().unwrap().name, "Detail");
        let activated = request(&mut h, &tx, "ui.graph.activateTab", json!({"tab": other}));
        assert_eq!(activated["result"]["tab"], other);
        assert_eq!(h.state().session.graph().unwrap().name, "Middle");

        run(&mut h, "graph.delete", json!({"graph": "Draft"}));
        let inspected = request(&mut h, &tx, "ui.inspect", json!({"limit": 1}));
        let rows = inspected["result"]["graphTabs"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        let saved = rows.iter().find(|row| row["id"] == original).unwrap();
        assert_eq!(saved["name"], "Detail");
        assert_eq!(saved["rootGraph"], detail - 1);
        assert_eq!(saved["active"], false);
        assert_eq!(run(&mut h, "graph.tab.next", json!({}))["tab"], original);
        assert_eq!(h.state().session.graph().unwrap().name, "Detail");
        assert_eq!(run(&mut h, "graph.tab.previous", json!({}))["tab"], other);

        let duplicate = request(&mut h, &tx, "ui.graph.openTab", json!({}))["result"]["tab"].as_u64().unwrap();
        run(&mut h, "graph.tab.close", json!({"tab": other}));
        assert_eq!(h.state().session.graph().unwrap().name, "Middle");
        run(&mut h, "graph.delete", json!({"graph": detail - 1}));
        let inspected = request(&mut h, &tx, "session.inspect", json!({}));
        let remaining = inspected["result"]["graphTabs"].as_array().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0]["id"], duplicate);
        assert_eq!(remaining[0]["active"], true);
        refused(&request(&mut h, &tx, "ui.graph.activateTab", json!({"tab": original})), "");
        refused(&request(&mut h, &tx, "command.run", json!({"id": "graph.tab.close"})), "last tab");
    }

    /// Requests sent over the channel run in the logic phase and are answered: the app's table, the framework's input
    /// methods once their input ran, and the hooks; bad params are refused with a reason.
    #[test]
    fn the_channel_answers_every_kind_of_request() {
        let (mut h, tx) = channel_harness();
        assert_eq!(request(&mut h, &tx, "ping", json!({}))["result"], json!("pong"));
        refused(&request(&mut h, &tx, "no.such.method", json!({})), "unknown method `no.such.method`");

        refused(&request(&mut h, &tx, "ui.screenshot", json!({"path": "capture.png"})), NO_WRITE_ROOT);
        refused(&request(&mut h, &tx, "ui.screenshot", json!({"region": "everything"})), "");

        refused(&request(&mut h, &tx, "ui.input", json!({})), "`events` (an array)");
        refused(&request(&mut h, &tx, "ui.input", json!({"events": [{"type": "move"}]})), "`pos` [x, y]");
        refused(&request(&mut h, &tx, "ui.input", json!({"events": [{"type": "move", "pos": [1, 1]}, {"type": "teleport"}]})), "");
        let events = json!({"events": [
            {"type": "move", "pos": [700, 450]},
            {"type": "down", "pos": [700, 450], "button": "right", "modifiers": ["ctrl", "Shift", "option", "hyper"]},
            {"type": "up", "pos": [700, 450], "button": "right"},
            {"type": "key", "key": "Escape"},
        ]});
        assert_eq!(request(&mut h, &tx, "ui.input", events)["ok"], json!(true));

        assert_eq!(request(&mut h, &tx, "ui.move", json!({"x": 10, "y": 10}))["ok"], json!(true));
        refused(&request(&mut h, &tx, "ui.click", json!({"label": "Scene", "index": "first"})), "`index` must be a whole number");
        refused(&request(&mut h, &tx, "ui.click", json!({"target": {"label": "Scene", "index": 9999}})), "at index 9999");
        refused(&request(&mut h, &tx, "ui.click", json!({"label": "No widget has this name"})), "");
        assert_eq!(request(&mut h, &tx, "ui.focus", json!({"label": "Scene", "index": 0}))["ok"], json!(true));
        h.key_press(egui::Key::Escape);
        h.run_steps(2);

        refused(&request(&mut h, &tx, "ui.toast", json!({})), "`text`");
        assert_eq!(request(&mut h, &tx, "ui.toast", json!({"text": "From the channel"}))["ok"], json!(true));
        let shown = request(&mut h, &tx, "ui.inspect", json!({"query": "From the channel"}));
        assert!(shown["result"]["count"].as_u64().is_some_and(|count| count > 0), "the toast is on screen: {shown}");
        refused(&request(&mut h, &tx, "ui.inspect", json!({"limit": "many"})), "");

        refused(&request(&mut h, &tx, "ui.resize", json!({"width": 800})), "`width` and `height`");
        assert_eq!(request(&mut h, &tx, "ui.resize", json!({"width": 1200, "height": 800}))["ok"], json!(true));
        refused(&request(&mut h, &tx, "command.run", json!({})), "`id` is required");
        refused(&request(&mut h, &tx, "command.run", json!({"id": "no.such.command"})), "");
        refused(&request(&mut h, &tx, "ui.menu.invoke", json!({})), "`id` is required");
        refused(&request(&mut h, &tx, "ui.menu.invoke", json!({"id": "no.such.item"})), "is not implemented");
        refused(&request(&mut h, &tx, "ui.set", json!({"prefs": {"uiScale": "huge"}})), "invalid UI state");
        refused(&request(&mut h, &tx, "ui.set", json!({"cookHold": 1})), "`cookHold`");
        assert!(h.state().control.is_some(), "the channel stays attached");
    }

    /// `view.screenshot` encodes what a view last showed, and refuses a view that has drawn nothing.
    #[test]
    fn view_screenshot_encodes_the_shown_pixels() {
        let mut app = app();
        let ctx = egui::Context::default();
        refused(&handle(&mut app, &ctx, "view.screenshot", &json!({"view": "2d"})), "has not drawn anything");
        refused(&handle(&mut app, &ctx, "command.run", &json!({"id": "view.2d.copyImage"})), "has not drawn anything");
        app.view3d.shown = Some((2, 1, std::sync::Arc::new(vec![255, 0, 0, 255, 0, 255, 0, 255])));
        let reply = handle(&mut app, &ctx, "view.screenshot", &json!({}));
        assert_eq!(reply["result"]["mime"], json!("image/png"), "{reply}");
        assert_eq!((reply["result"]["width"].as_u64(), reply["result"]["height"].as_u64()), (Some(2), Some(1)));
        let png = base64::engine::general_purpose::STANDARD.decode(reply["result"]["base64"].as_str().expect("base64")).expect("decodes");
        assert!(png.starts_with(b"\x89PNG"));
        assert_eq!(reply["result"]["png"], reply["result"]["base64"], "the original `png` key stays for existing clients");
        let save = handle(&mut app, &ctx, "command.run", &json!({"id": "view.3d.saveRender"}));
        assert_eq!(save["ok"], json!(false), "saving needs a path: {save}");
    }

    #[test]
    fn large_view_captures_fit_the_desktop_reply() {
        use craft_automation::protocol::{MAX_RESPONSE_BYTES, write_reply};

        let mut app = app();
        let ctx = egui::Context::default();
        for (width, height, resize) in [(1280, 960, false), (2048, 1024, true)] {
            let mut seed = 1u32;
            let pixels = (0..width * height * 4)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 24) as u8
                })
                .collect();
            app.view3d.shown = Some((width, height, std::sync::Arc::new(pixels)));

            let reply = handle(&mut app, &ctx, "view.screenshot", &json!({}));
            let mut wire = Vec::new();
            write_reply(&mut wire, &reply, MAX_RESPONSE_BYTES).unwrap();

            let sent: Value = serde_json::from_slice(&wire).unwrap();
            assert_eq!(sent["ok"], true, "capture of {width} by {height} exceeded the wire budget");
            let result = &sent["result"];
            let bytes = base64::engine::general_purpose::STANDARD.decode(result["base64"].as_str().unwrap()).unwrap();
            let image = image::load_from_memory(&bytes).unwrap();
            assert_eq!(result["width"], image.width());
            assert_eq!(result["height"], image.height());
            if resize {
                assert!(image.width() < width);
                assert!(image.width().abs_diff(2 * image.height()) <= 1);
                assert_eq!(result["sourceWidth"], width);
                assert_eq!(result["sourceHeight"], height);
            } else {
                assert_eq!((image.width(), image.height()), (width, height));
                assert!(result.get("png").is_none());
            }
        }
    }

    /// An agent's `view.screenshot` is fitted to the side an agent's reply may have, both copies of the picture
    /// (review on #347).
    #[test]
    fn an_agents_view_screenshot_is_downscaled() {
        use materialcraft_automation::budgets::MAX_PNG_SIDE;

        let ctx = egui::Context::default();
        let host = WindowHost::of(&ctx);
        let scope = crate::agents::AgentScope::new(craft_control::agents::AgentFolders::default(), None).unwrap();
        let mut app = app();
        let side = MAX_PNG_SIDE + 512;
        app.view3d.shown = Some((side, 4, std::sync::Arc::new(vec![200; side as usize * 4 * 4])));
        let (mut request, _answers) = craft_automation::ControlRequest::new("view.screenshot", json!({}));

        let Reply::Done(answer) = dispatch_agent(&mut app, &ctx, &host, &mut request, &std::sync::Arc::new(scope)) else {
            panic!("the capture is answered at once")
        };

        let result = &answer["result"];
        assert!(result["width"].as_u64().is_some_and(|width| width <= u64::from(MAX_PNG_SIDE)), "{answer}");
        assert_eq!(result["png"], result["base64"], "the original `png` key follows the fitted picture");
    }
}

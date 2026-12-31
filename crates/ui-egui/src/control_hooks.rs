//! The control channel's capture hooks: methods that drive the app into a state a look comparison captures, or
//! report what is on screen. Each reaches its state through the app's own functions or the library's synthetic input
//! and changes no behaviour. `ui.click` and `ui.focus` are the library's methods, not hooks.
//!
//! Methods (params as JSON objects):
//! - `ui.toast {text, error?}`: post a toast as the app does.
//! - `ui.update.status {status, version?, message?}`: show an updater outcome without the network (desktop only).
//! - `ui.explorer.select {target}`: select an Explorer row (an `ExplorerTarget`; no `document` is the active one).
//! - `ui.explorer.menu {target, open?, pick?}`: open the row's context menu by a secondary click, then move to the
//!   submenu labelled `open` once it has drawn; or run the row-menu command `pick`.
//! - `ui.explorer.rename {target, name?}`: select the row, press F2 and type `name`; a following `ui.inspect` reads
//!   the editor's text.
//! - `ui.properties.parameterMenu {id, param, base?, menu?}`: open a parameter's actions menu, or with
//!   `menu: "inheritance"` a base parameter's inheritance menu.
//! - `ui.properties.expose {id, param, identifier?, label?, group?, description?, open?}`: open the Expose
//!   Parameter dialog with fields filled and, for `open: "group"`, its Group list open.
//! - `ui.library.select {entry, menu?}`: select a library entry, and open its context menu.
//! - `ui.library.filter {open}`: open or close the Library filter popup.
//! - `ui.graph.openFunction {node, parameter, base?}`: open a parameter's function editor; with the FX-Map editor
//!   open, `node` is the pattern node. Omit the node with `base: true` for a material graph's own function.
//! - `ui.drag.hold {graph, document?, pos}`: press on the graph's Explorer row and drag to `pos`, held.
//! - `ui.drag.release {drop?}`: release it there (`drop`, default true) or cancel it with Escape.
//! - `ui.set` keys: `preferencesPage`, `cookHold`, `view3d {sceneBrowser, tool, navigationTool, selectionTool, displayToolsHidden, selected,
//!   inspected}`.
//! - `ui.inspect` adds `wires`, `nodeSearch`,
//!   `view3d`, `view2dImage`, `view3dPicture`, `preferencesPage`, `cookHold`, `librarySelected`, `drag` and
//!   `hookErrors`.

use craft_automation::{access, control::Reply, synthetic};
use craft_ui::runtime::windows::WindowHost;
use egui::{Rect, ViewportId};
use serde_json::{Map, Value, json};

use crate::MaterialCraftApp;
use crate::explorer::ExplorerTarget;
use crate::i18n::tr;
use crate::view3d::{Subject, Tool};

/// A request to open a parameter's menu, left for the owning panel to serve on its next show.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ParameterMenu {
    /// The node whose parameter it is.
    pub node: materialcraft_engine::core::NodeId,
    /// The parameter's id.
    pub param: String,
    /// The menu of the base value.
    pub base: bool,
    /// The menu of the inheritance setting.
    pub inheritance: bool,
}

/// The graph a `ui.drag.hold` holds, reported by `ui.inspect {drag}` until `ui.drag.release`.
struct HeldDrag {
    document: u64,
    graph: String,
}

/// Input that waits for a control to appear in the access tree: the menu or dialog it belongs to has not drawn yet.
enum Pending {
    /// Move the pointer to the submenu row with this label (`ui.explorer.menu {open}`).
    Hover(String),
    /// Focus the field with this label and open its list with Alt+Down (`ui.properties.expose {open: "group"}`).
    OpenList(String),
}

impl Pending {
    fn label(&self) -> &str {
        match self {
            Pending::Hover(label) | Pending::OpenList(label) => label,
        }
    }

    /// The control the input waits for: a list is the combo box of its name, not the row caption that shares it.
    fn control(&self) -> Value {
        match self {
            Pending::Hover(label) => json!({"name": label}),
            Pending::OpenList(label) => json!({"name": label, "role": "ComboBox"}),
        }
    }
}

/// What the hooks hold between frames: requests and records that live until a pass serves or reports them.
#[derive(Default)]
pub(crate) struct Hooks {
    /// A parameter menu a panel has to open; the panel clears it once the menu reports closed.
    pub(crate) parameter_menu: Option<ParameterMenu>,
    /// A library filter request (`Some(true)`: open the popup); the Library clears it once the popup reports closed.
    pub(crate) library_filter: Option<bool>,
    /// Set by the Properties panel in a pass it binds `parameter_menu`; `after_draw` reports a request no pass bound.
    pub(crate) parameter_menu_shown: bool,
    /// Set by the Library in a pass it binds `library_filter`; `after_draw` reports a request no pass bound.
    pub(crate) library_filter_shown: bool,
    drag: Option<HeldDrag>,
    pending: Option<Pending>,
    /// Requests that did not land, for the next `ui.inspect`.
    errors: Vec<String>,
}

const NO_ITEM: &str = "no open package has that Explorer item";

const TOOLS: [(Tool, &str); 2] = [(Tool::Camera, "camera"), (Tool::Light, "light")];

const SUBJECTS: [(Subject, &str); 10] = [
    (Subject::Scene, "scene"),
    (Subject::Point(0), "light1"),
    (Subject::Point(1), "light2"),
    (Subject::Ambient, "ambient"),
    (Subject::Mesh, "mesh"),
    (Subject::Material, "material"),
    (Subject::Lights, "lights"),
    (Subject::Camera, "camera"),
    (Subject::Environment, "environment"),
    (Subject::Renderer, "renderer"),
];

fn tool_name(tool: Tool) -> &'static str {
    TOOLS.iter().find(|(t, _)| *t == tool).map_or("camera", |(_, name)| *name)
}

fn parse_navigation_tool(value: &Value) -> Option<Tool> {
    let name = value.as_str()?;
    TOOLS.iter().find(|(_, id)| *id == name).map(|(tool, _)| *tool)
}

/// The `ui.set` keys of state that is not saved with the UI, read off the patch before it merges.
#[derive(Default)]
pub(crate) struct SetKeys {
    page: Option<String>,
    cook_hold: Option<bool>,
    scene_browser: Option<bool>,
    tool: Option<Tool>,
    selection_tool: Option<bool>,
    display_tools_hidden: Option<bool>,
    selected: Option<bool>,
    inspected: Option<Option<Subject>>,
    material_index: Option<usize>,
}

impl SetKeys {
    /// Takes the hook keys out of `patch`, or says why one is not valid; a refused patch applies nothing.
    pub(crate) fn take(patch: &mut Value) -> Result<SetKeys, String> {
        let Some(patch) = patch.as_object_mut() else { return Ok(SetKeys::default()) };
        let flag = |value: &Value, key: &str| value.as_bool().ok_or(format!("`{key}` must be true or false"));
        let mut keys = SetKeys::default();
        if let Some(page) = patch.remove("preferencesPage") {
            let name = page.as_str().filter(|name| crate::preferences::PAGES.contains(name));
            keys.page = Some(name.ok_or(format!("unknown preferencesPage `{page}`"))?.to_owned());
        }
        if let Some(hold) = patch.remove("cookHold") {
            keys.cook_hold = Some(flag(&hold, "cookHold")?);
        }
        if let Some(mut view) = patch.remove("view3d") {
            let view = view.as_object_mut().ok_or("`view3d` must be an object")?;

            // Independent fields override either part of the legacy tool selection
            if let Some(value) = view.remove("tool") {
                let select = value.as_str() == Some("select");
                keys.selection_tool = Some(select);
                if !select {
                    keys.tool = Some(parse_navigation_tool(&value).ok_or(format!("unknown view3d tool `{value}` (camera, light, select)"))?);
                }
            }
            for (key, value) in view {
                match key.as_str() {
                    "sceneBrowser" => keys.scene_browser = Some(flag(value, key)?),
                    "displayToolsHidden" => keys.display_tools_hidden = Some(flag(value, key)?),
                    "selected" => keys.selected = Some(flag(value, key)?),
                    "selectionTool" => keys.selection_tool = Some(flag(value, key)?),
                    "navigationTool" => keys.tool = Some(parse_navigation_tool(value).ok_or(format!("unknown navigation tool `{value}` (camera, light)"))?),
                    "materialIndex" => keys.material_index = Some(value.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or("invalid materialIndex")?),
                    "inspected" if value.is_null() => keys.inspected = Some(None),
                    "inspected" => {
                        let name = value.as_str().unwrap_or_default();
                        let subject = SUBJECTS.iter().find(|(_, subject)| *subject == name).map(|(subject, _)| *subject).or_else(|| {
                            let id = name.strip_prefix("material.")?;
                            let parameter = materialcraft_engine::geom::view::MaterialParameter::of(id)?;
                            Subject::input_label(parameter).map(|_| Subject::MaterialInput(parameter.id))
                        });
                        keys.inspected = Some(Some(
                            subject.ok_or(format!("unknown view3d inspected `{value}` (scene, mesh, material, material.<input>, lights, ambient, light1, light2, camera, environment, renderer, null)"))?,
                        ));
                    }
                    other => return Err(format!("unknown view3d key `{other}`")),
                }
            }
        }
        Ok(keys)
    }

    pub(crate) fn validate_view(self, app: &MaterialCraftApp) -> Result<Self, String> {
        let slot = self.material_index.unwrap_or(app.view3d.material_index);
        let view = &crate::view3d::material_view(app);
        if slot > view.materials.len() {
            return Err("unknown materialIndex".into());
        }
        if self.inspected.flatten().is_some_and(|subject| !subject.valid_input(view, slot)) {
            return Err("material input is not available on this shader".into());
        }
        Ok(self)
    }

    /// Applies the keys to `app`.
    pub(crate) fn apply(self, app: &mut MaterialCraftApp) {
        if let Some(page) = self.page {
            app.ui.preferences_page = page;
        }
        if let Some(hold) = self.cook_hold {
            app.cooker.hold = hold;
        }
        let view = &mut app.view3d;
        if let Some(open) = self.scene_browser {
            view.scene_browser = open;
        }
        if let Some(tool) = self.tool {
            view.tool = tool;
        }
        if let Some(on) = self.selection_tool {
            view.selection_tool = on;
        }
        if let Some(hidden) = self.display_tools_hidden {
            view.display_tools_hidden = hidden;
        }
        if let Some(selected) = self.selected {
            view.set_selected(selected);
        }
        if let Some(index) = self.material_index {
            view.material_index = index;
            app.reconcile_scene("ui.set", &Value::Null, false);
        }
        match self.inspected {
            Some(Some(subject)) => crate::view3d::inspect(app, subject),
            Some(None) => crate::view3d::uninspect(app),
            None => {}
        }
    }
}

/// Queues the library's synthetic input `method` in the main window, validated as a client's request would be.
fn input(ctx: &egui::Context, method: &str, params: Value) -> Result<(), String> {
    let host = WindowHost::of(ctx);
    synthetic::input_method(method, &params, &host, ViewportId::ROOT, &|_, _| None)
        .unwrap_or_else(|| Err(format!("`{method}` is not a synthetic input method")))
}

/// The rect of the control `control` (`{name, role?, within?}`) in the main window's last settled access tree.
fn rect_of(ctx: &egui::Context, control: &Value) -> Result<Rect, String> {
    access::Target::from_params(control)?.rect(&WindowHost::of(ctx), ViewportId::ROOT)
}

/// The library's rect form, as its `widgets` listing writes it.
fn rect_json(rect: Rect) -> Value {
    json!([rect.min.x, rect.min.y, rect.max.x, rect.max.y])
}

/// The rect of the canvas named `name` (an image surface), with what `inner` computes inside it; null when the
/// canvas is not on screen.
fn canvas(ctx: &egui::Context, name: &str, inner: impl FnOnce(Rect) -> Value) -> Value {
    match rect_of(ctx, &json!({"name": tr(name), "role": "Image"})) {
        Ok(area) => inner(area),
        Err(_) => Value::Null,
    }
}

/// A target without `document` names the active document, so a states file need not know document ids, which keep
/// counting up as packages close and open.
fn explorer_target(app: &MaterialCraftApp, p: &Value) -> Result<ExplorerTarget, String> {
    let mut target = p.get("target").cloned().unwrap_or(Value::Null);
    if let Some(fields) = target.as_object_mut() {
        fields.entry("document").or_insert_with(|| json!(app.session.document_id));
    }
    serde_json::from_value(target)
        .map_err(|error| format!("`target` must be an Explorer target such as {{\"kind\": \"graph\", \"document\": 0, \"index\": 0}}: {error}"))
}

/// The `control` target of the Explorer row of `target`: its name inside the Explorer panel.
fn explorer_row(app: &MaterialCraftApp, target: &ExplorerTarget) -> Result<Value, String> {
    if !crate::explorer::exists(app, target) {
        return Err(NO_ITEM.into());
    }

    let name = match target {
        // Match the displayed file name including its unsaved mark
        ExplorerTarget::Package { document } => app
            .session
            .open_packages()
            .into_iter()
            .find(|(open, ..)| open == document)
            .map(|(_, package, path, modified)| crate::explorer::package_row_name(package, path, modified)),
        _ => target.name(app.session.package(target.document()).map_err(|error| error.to_string())?),
    }
    .ok_or(NO_ITEM)?;
    Ok(json!({"name": name, "within": tr("Explorer")}))
}

/// Leaves `pending` for `step`, reporting one it replaces that never drew.
fn wait_for(app: &mut MaterialCraftApp, pending: Pending) {
    if let Some(old) = app.hooks.pending.replace(pending) {
        app.hooks.errors.push(format!("`{}` never drew before the next request", old.label()));
    }
}

/// The fields the hooks add to `ui.inspect`; it drains the errors they collected.
pub(crate) fn inspect(app: &mut MaterialCraftApp, ctx: &egui::Context, into: &mut Map<String, Value>) {
    let wires = app.graph.wires.iter().map(|((to, port), points)| json!({"to": to.0, "toPort": port, "points": points.map(|p| [p.x, p.y])})).collect();
    into.insert("wires".into(), Value::Array(wires));
    into.insert("nodeSearch".into(), json!(crate::graph::search::inspect(app, ctx)));

    let view = &app.view3d;
    let inspected = crate::view3d::inspected(app).and_then(|subject| match subject {
        Subject::MaterialInput(id) => Some(format!("material.{id}")),
        _ => SUBJECTS.iter().find(|(s, _)| *s == subject).map(|(_, name)| name.to_string()),
    });
    into.insert(
        "view3d".into(),
        json!({
            "sceneBrowser": view.scene_browser,
            "tool": if view.selection_tool { "select" } else { tool_name(view.tool) },
            "navigationTool": tool_name(view.tool),
            "selectionTool": view.selection_tool,
            "displayToolsHidden": view.display_tools_hidden,
            "selected": view.selected,
            "inspected": inspected,
            "materialIndex": app.view3d.material_index,
            "materialMapLimit": view.material_map_limit,
        }),
    );
    into.insert(
        "view2dImage".into(),
        canvas(ctx, "2D view", |area| json!({"area": rect_json(area), "image": crate::view2d::image_rect(app, area).map(rect_json)})),
    );
    into.insert(
        "view3dPicture".into(),
        canvas(ctx, "3D view", |area| json!({"area": rect_json(area), "shown": rect_json(crate::view3d::picture_rect(app, area))})),
    );
    into.insert("preferencesPage".into(), json!(app.ui.preferences_page));
    into.insert("cookHold".into(), json!(app.cooker.hold));
    into.insert("librarySelected".into(), json!(app.ui.library_selected));
    into.insert("drag".into(), json!(app.hooks.drag.as_ref().map(|drag| json!({"document": drag.document, "graph": drag.graph}))));

    let mut errors = std::mem::take(&mut app.hooks.errors);
    if let Some(pending) = &app.hooks.pending {
        errors.push(format!("`{}` has not drawn yet", pending.label()));
    }
    into.insert("hookErrors".into(), json!(errors));
}

/// Answers a hook method, or `None` when `method` is not one of them. A hook that queued input answers
/// [`Reply::AfterInput`], so its reply goes out once that input has run.
pub(crate) fn handle(app: &mut MaterialCraftApp, ctx: &egui::Context, method: &str, p: &Value) -> Option<Reply> {
    let answer = match method {
        "ui.toast" => toast(app, p),
        "ui.update.status" => update_status(app, p),
        "ui.explorer.select" => explorer_select(app, p),
        "ui.explorer.menu" => explorer_menu(app, ctx, p),
        "ui.explorer.rename" => explorer_rename(app, ctx, p),
        "ui.properties.parameterMenu" => parameter_menu(app, p),
        "ui.properties.expose" => expose(app, p),
        "ui.library.select" => library_select(app, ctx, p),
        "ui.library.filter" => match p.get("open").and_then(Value::as_bool) {
            Some(open) => {
                app.hooks.library_filter = Some(open);
                Ok(Some(Value::Null))
            }
            None => Err("`open` (true or false) is required".into()),
        },
        "ui.graph.openFunction" => open_function(app, p),
        "ui.graph.openTab" | "ui.graph.activateTab" => crate::graph::view_tabs::ui_command(app, ctx, method, p)?.map(Some),
        "ui.panel.titleAction" => crate::docking::title_actions::request(app, p).map(Some),
        "ui.drag.hold" => drag_hold(app, ctx, p),
        "ui.drag.release" => drag_release(app, ctx, p),
        _ => return None,
    };

    // Queued input defers the reply
    Some(match answer {
        Ok(Some(value)) => Reply::from_result(Ok(value)),
        Ok(None) => Reply::AfterInput,
        Err(error) => Reply::from_result(Err(error)),
    })
}

/// What a hook answers: a value now, `None` once its queued input has run, or why it was refused.
type Answer = Result<Option<Value>, String>;

fn toast(app: &mut MaterialCraftApp, p: &Value) -> Answer {
    let text = p.get("text").and_then(Value::as_str).ok_or("`text` is required")?;
    app.toast(text, p.get("error").and_then(Value::as_bool).unwrap_or(false));
    Ok(Some(Value::Null))
}

#[cfg(not(target_arch = "wasm32"))]
fn update_status(app: &mut MaterialCraftApp, p: &Value) -> Answer {
    let status = p.get("status").and_then(Value::as_str).ok_or("`status` is required")?;
    let text = |key: &str| p.get(key).and_then(Value::as_str);
    crate::updates_ui::scripted_status(app, status, text("version"), text("message"))?;
    Ok(Some(Value::Null))
}

#[cfg(target_arch = "wasm32")]
fn update_status(_: &mut MaterialCraftApp, _: &Value) -> Answer {
    Err("the browser build has no updater".into())
}

fn explorer_select(app: &mut MaterialCraftApp, p: &Value) -> Answer {
    let target = explorer_target(app, p)?;
    if !crate::explorer::exists(app, &target) {
        return Err(NO_ITEM.into());
    }
    crate::explorer::select(app, target);
    Ok(Some(Value::Null))
}

fn explorer_menu(app: &mut MaterialCraftApp, ctx: &egui::Context, p: &Value) -> Answer {
    let target = explorer_target(app, p)?;
    if let Some(command) = p.get("pick").and_then(Value::as_str) {
        if !crate::explorer::exists(app, &target) {
            return Err(NO_ITEM.into());
        }

        crate::explorer::invoke(app, ctx, target, command)?;
        return Ok(Some(Value::Null));
    }

    let row = explorer_row(app, &target)?;
    input(ctx, "ui.click", json!({"control": row, "button": "secondary"}))?;
    if let Some(label) = p.get("open").and_then(Value::as_str) {
        wait_for(app, Pending::Hover(tr(label).to_owned()));
    }

    Ok(None)
}

fn explorer_rename(app: &mut MaterialCraftApp, ctx: &egui::Context, p: &Value) -> Answer {
    let target = explorer_target(app, p)?;
    if !matches!(target, ExplorerTarget::Graph { .. } | ExplorerTarget::Folder { .. }) {
        return Err("only graphs and folders are renamed".into());
    }
    let row = explorer_row(app, &target)?;
    crate::explorer::select(app, target);
    // A click on the row gives the list the keyboard focus, where F2 starts the rename.
    input(ctx, "ui.click", json!({"control": row}))?;
    input(ctx, "ui.key", json!({"key": "F2"}))?;
    if let Some(name) = p.get("name").and_then(Value::as_str) {
        input(ctx, "ui.key", json!({"key": "A", "command": true}))?;
        input(ctx, "ui.type", json!({"text": name}))?;
    }
    Ok(None)
}

/// The `id` (a node) and `param` fields the Properties hooks share.
fn node_param(p: &Value) -> Result<(materialcraft_engine::core::NodeId, &str), String> {
    match (p.get("id").and_then(Value::as_u64), p.get("param").and_then(Value::as_str)) {
        (Some(node), Some(param)) => Ok((materialcraft_engine::core::NodeId(node), param)),
        _ => Err("`id` (a node) and `param` are required".into()),
    }
}

fn parameter_menu(app: &mut MaterialCraftApp, p: &Value) -> Answer {
    let (node, param) = node_param(p)?;
    let inheritance = match p.get("menu").and_then(Value::as_str) {
        None | Some("actions") => false,
        Some("inheritance") => true,
        Some(other) => return Err(format!("unknown menu `{other}` (actions, inheritance)")),
    };
    let base = inheritance || p.get("base").and_then(Value::as_bool).unwrap_or(false);
    app.hooks.parameter_menu = Some(ParameterMenu { node, param: param.to_owned(), base, inheritance });
    Ok(Some(json!({"opens": "next frame; a menu the Properties panel does not draw is listed in ui.inspect hookErrors"})))
}

fn expose(app: &mut MaterialCraftApp, p: &Value) -> Answer {
    let (node, param) = node_param(p)?;
    let open_groups = match p.get("open").and_then(Value::as_str) {
        None => false,
        Some("group") => true,
        Some(other) => return Err(format!("unknown list `{other}` (group)")),
    };
    crate::properties::expose(app, node, param)?;
    let text = |key: &str| p.get(key).and_then(Value::as_str);
    let dialog = app.expose_parameter_dialog.as_mut().ok_or("the Expose Parameter dialog did not open")?;
    dialog.preset_fields(text("identifier"), text("label"), text("group"), text("description"));
    if !open_groups {
        return Ok(Some(Value::Null));
    }
    // The Group field appears in the access tree after the dialog's first draw.
    wait_for(app, Pending::OpenList(tr("Group").to_owned()));
    Ok(Some(json!({"opens": "once the dialog has drawn; a list that does not open is listed in ui.inspect hookErrors"})))
}

fn library_select(app: &mut MaterialCraftApp, ctx: &egui::Context, p: &Value) -> Answer {
    let id = p.get("entry").and_then(Value::as_str).ok_or("`entry` (a library entry id) is required")?;
    let entries = crate::library::entries(app);
    let label = entries.iter().find(|entry| entry.id == id).map(|entry| entry.label.clone()).ok_or(format!("the library has no entry `{id}`"))?;
    app.ui.library_selected = Some(id.to_owned());
    if !p.get("menu").and_then(Value::as_bool).unwrap_or(false) {
        return Ok(Some(Value::Null));
    }
    let name = library_tile_name(ctx, &label)?;
    input(ctx, "ui.click", json!({"control": {"name": name, "role": "ListItem"}, "button": "secondary"}))?;
    Ok(None)
}

/// The accessible name of the library entry `label`: a list row or a tile, whose name carries its badges after the
/// label ("Blur, Favorite").
fn library_tile_name(ctx: &egui::Context, label: &str) -> Result<String, String> {
    let tree = WindowHost::of(ctx).access_tree(ViewportId::ROOT).ok_or(access::NO_TREE)?;
    let badged = format!("{label}, ");
    let mut found = tree.keys().into_iter().filter_map(|key| {
        let node = access::describe(&tree, key);
        let name = node["name"].as_str().filter(|name| *name == label || name.starts_with(&badged))?;
        (node["role"] == "ListItem").then(|| name.to_owned())
    });
    match (found.next(), found.next()) {
        (Some(name), None) => Ok(name),
        (None, _) => Err(format!("{}: name `{label}` role `ListItem`", access::NO_CONTROL)),
        (Some(_), Some(_)) => Err(format!("{}: name `{label}` role `ListItem`", access::AMBIGUOUS)),
    }
}

fn open_function(app: &mut MaterialCraftApp, p: &Value) -> Answer {
    if p.get("node").is_none() && p.get("base").and_then(Value::as_bool) == Some(true) {
        use materialcraft_engine::{FunctionGraphTarget, GraphTarget, core::BaseParameter};
        let host = GraphTarget::resolve(&app.session, p).map_err(|error| error.to_string())?;
        let parameter = p.get("parameter").and_then(Value::as_str).and_then(BaseParameter::named).ok_or("choose randomseed or outputsize")?;
        let target = FunctionGraphTarget::GraphBase { parameter };
        host.get(&app.session).and_then(|graph| target.in_graph(graph)).map_err(|error| error.to_string())?;
        crate::graph::subgraph_navigation::open_graph_base(app, host, parameter);
        if GraphTarget::active(&app.session) != host || app.function_editor.as_ref().and_then(|editor| editor.command_target()) != Some(target) {
            return Err("the graph base function editor did not open".into());
        }
        return Ok(Some(Value::Null));
    }
    let (Some(node), Some(parameter)) = (p.get("node").and_then(Value::as_u64), p.get("parameter").and_then(Value::as_str)) else {
        return Err("`node` and `parameter` are required".into());
    };
    if let Some(editor) = &app.pattern_editor {
        let pattern_node = u32::try_from(node).map_err(|_| "`node` must be a pattern node of the open FX-Map")?;
        let owner = editor.node;
        let target = crate::function::FunctionTarget::Pattern { node: pattern_node, parameter: parameter.to_owned() };
        crate::graph::subgraph_navigation::open_function(app, owner, target);
        app.reconcile_editors();
        return if app.function_editor.is_some() { Ok(Some(Value::Null)) } else { Err("that pattern parameter holds no function".into()) };
    }
    let base = p.get("base").and_then(Value::as_bool).unwrap_or(false);
    match app.run("graph.node.function.edit", json!({"id": node, "param": parameter, "base": base})) {
        Some(_) if app.function_editor.is_some() => Ok(Some(Value::Null)),
        Some(_) => Err("the parameter's function editor did not open".into()),
        None => Err("the parameter has no function to edit (see the toast)".into()),
    }
}

fn drag_hold(app: &mut MaterialCraftApp, ctx: &egui::Context, p: &Value) -> Answer {
    let Some([x, y]) = p.get("pos").and_then(Value::as_array).and_then(|a| Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?])) else {
        return Err("`pos` [x, y] is required".into());
    };
    let document = p.get("document").and_then(Value::as_u64).unwrap_or(app.session.document_id);
    let package = app.session.package(document).map_err(|_| format!("no open package {document}"))?;
    let found = match p.get("graph") {
        Some(Value::Number(index)) => index.as_u64().and_then(|index| usize::try_from(index).ok()).and_then(|index| Some((index, package.graphs.get(index)?))),
        Some(Value::String(name)) => package.graph_by_name(name),
        _ => return Err("`graph` (an index or a name) is required".into()),
    };
    let (index, graph) = found.ok_or("the package has no such graph")?;
    let graph = graph.sbs_path();
    let row = explorer_row(app, &ExplorerTarget::Graph { document, index })?;
    input(ctx, "ui.click", json!({"control": row, "hold": true}))?;
    input(ctx, "ui.move", json!({"x": x, "y": y}))?;
    app.hooks.drag = Some(HeldDrag { document, graph });
    Ok(None)
}

fn drag_release(app: &mut MaterialCraftApp, ctx: &egui::Context, p: &Value) -> Answer {
    if app.hooks.drag.is_none() {
        return Err("no drag is held".into());
    }
    if !p.get("drop").and_then(Value::as_bool).unwrap_or(true) {
        input(ctx, "ui.key", json!({"key": "Escape"}))?;
    }
    input(ctx, "ui.release", json!({"button": "left"}))?;
    app.hooks.drag = None;
    Ok(None)
}

/// Once per frame in the logic phase: serves the pending input that waits for its control. It reads the access tree
/// the window host kept from the last settled pass, never the frame's input, so a frame's second pass changes
/// nothing; it waits while queued input has not all run, since the tree before that is the one without the menu.
pub(crate) fn step(app: &mut MaterialCraftApp, ctx: &egui::Context) {
    let Some((label, control)) = app.hooks.pending.as_ref().map(|pending| (pending.label().to_owned(), pending.control())) else { return };
    if !WindowHost::of(ctx).injected_idle() {
        return;
    }
    let found = rect_of(ctx, &control);
    // `Target::rect` reports a missing tree or control through the framework's stable error constants.
    if let Err(error) = &found
        && (error.starts_with(access::NO_CONTROL) || error == access::NO_TREE)
    {
        return;
    }
    let Some(pending) = app.hooks.pending.take() else { return };
    let served = found.and_then(|rect| match pending {
        Pending::Hover(_) => input(ctx, "ui.move", json!({"x": rect.center().x, "y": rect.center().y})),
        Pending::OpenList(_) => {
            let tree = WindowHost::of(ctx).access_tree(ViewportId::ROOT).ok_or(access::NO_TREE)?;
            let id = access::Target::from_params(&control)?.find(&tree)?.raw();
            input(ctx, "ui.focus", json!({"id": id}))?;
            input(ctx, "ui.key", json!({"key": "Down", "alt": true}))
        }
    });
    if let Err(error) = served {
        app.hooks.errors.push(format!("`{label}`: {error}"));
    }
}

/// Once after the frame is drawn: a request no panel bound this frame is reported to the hooks' errors and cleared.
pub(crate) fn after_draw(app: &mut MaterialCraftApp) {
    let hooks = &mut app.hooks;
    if !std::mem::take(&mut hooks.parameter_menu_shown)
        && let Some(menu) = hooks.parameter_menu.take()
    {
        hooks.errors.push(format!("ui.properties.parameterMenu: the Properties panel did not draw the menu of {} on node {}", menu.param, menu.node.0));
    }
    if !std::mem::take(&mut hooks.library_filter_shown) && hooks.library_filter.take().is_some() {
        hooks.errors.push("ui.library.filter: the Library panel did not draw its filter button".into());
    }
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;
    use egui_kittest::kittest::{By, NodeT, Queryable};

    use super::*;
    use crate::UiState;

    fn harness() -> Harness<'static, MaterialCraftApp> {
        // A blank graph avoids material preview work during hook tests
        let mut ui = UiState::default();
        ui.library_category = "Graph items".into();
        window(materialcraft_engine::new_session(), ui)
    }

    fn window(session: materialcraft_engine::Session, ui: UiState) -> Harness<'static, MaterialCraftApp> {
        let app = MaterialCraftApp::headless(session, ui);
        let mut harness = Harness::builder().with_size(egui::vec2(1600.0, 960.0)).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
            app
        });
        WindowHost::of(&harness.ctx).keep_access_tree();
        harness.run_steps(4);
        harness
    }

    /// The reply a hook gives: its JSON, or `"afterInput"` when it queued input.
    fn call(harness: &mut Harness<'static, MaterialCraftApp>, method: &str, p: Value) -> Value {
        let ctx = harness.ctx.clone();
        match handle(harness.state_mut(), &ctx, method, &p) {
            Some(Reply::Done(value)) => value,
            Some(Reply::AfterInput) => json!("afterInput"),
            Some(_) => json!("other"),
            None => json!("none"),
        }
    }

    fn refused(reply: &Value, says: &str) {
        assert_eq!(reply["ok"], json!(false), "{reply}");
        assert!(reply["error"].as_str().is_some_and(|error| error.contains(says)), "expected `{says}`: {reply}");
    }

    fn inspected(harness: &mut Harness<'static, MaterialCraftApp>) -> Map<String, Value> {
        let ctx = harness.ctx.clone();
        let mut reply = crate::control::handle(harness.state_mut(), &ctx, "ui.inspect", &json!({}));
        let Value::Object(fields) = reply["result"].take() else { panic!("expected inspection fields") };
        fields
    }

    /// Hostile or missing params are refused with a reason and change nothing.
    #[test]
    fn hooks_refuse_bad_params() {
        let mut h = harness();
        let graph = |index: usize| json!({"target": {"kind": "graph", "index": index}});
        refused(&call(&mut h, "ui.toast", json!({})), "`text`");
        refused(&call(&mut h, "ui.update.status", json!({})), "`status`");
        refused(&call(&mut h, "ui.update.status", json!({"status": "exploded"})), "unknown update status");
        refused(&call(&mut h, "ui.explorer.select", json!({"target": 5})), "Explorer target");
        refused(&call(&mut h, "ui.explorer.select", graph(99)), NO_ITEM);
        refused(&call(&mut h, "ui.explorer.menu", graph(99)), NO_ITEM);
        refused(&call(&mut h, "ui.explorer.menu", json!({"target": {"kind": "graph", "index": 99}, "pick": "graph.rename"})), NO_ITEM);
        refused(&call(&mut h, "ui.explorer.menu", json!({"target": "nope"})), "Explorer target");
        refused(&call(&mut h, "ui.explorer.rename", json!({"target": {"kind": "package"}})), "only graphs and folders");
        refused(&call(&mut h, "ui.explorer.rename", graph(99)), NO_ITEM);
        refused(&call(&mut h, "ui.properties.parameterMenu", json!({"id": "x"})), "`id` (a node) and `param`");
        refused(&call(&mut h, "ui.properties.parameterMenu", json!({"id": 1, "param": "p", "menu": "colour"})), "unknown menu");
        refused(&call(&mut h, "ui.properties.expose", json!({"param": "p"})), "`id` (a node) and `param`");
        refused(&call(&mut h, "ui.properties.expose", json!({"id": 1, "param": "p", "open": "label"})), "unknown list");
        refused(&call(&mut h, "ui.properties.expose", json!({"id": 99_999, "param": "p"})), "");
        refused(&call(&mut h, "ui.library.select", json!({})), "`entry`");
        refused(&call(&mut h, "ui.library.select", json!({"entry": "node:no-such-node"})), "no entry");
        refused(&call(&mut h, "ui.library.filter", json!({"open": "yes"})), "`open`");
        refused(&call(&mut h, "ui.graph.openFunction", json!({"node": 1})), "`node` and `parameter`");
        refused(&call(&mut h, "ui.graph.openFunction", json!({"node": 99_999, "parameter": "function"})), "");
        refused(&call(&mut h, "ui.drag.hold", json!({"graph": 0})), "`pos`");
        refused(&call(&mut h, "ui.drag.hold", json!({"pos": [1, "x"], "graph": 0})), "`pos`");
        refused(&call(&mut h, "ui.drag.hold", json!({"pos": [1, 2]})), "`graph`");
        refused(&call(&mut h, "ui.drag.hold", json!({"pos": [1, 2], "graph": true})), "`graph`");
        refused(&call(&mut h, "ui.drag.hold", json!({"pos": [1, 2], "graph": 99})), "no such graph");
        refused(&call(&mut h, "ui.drag.hold", json!({"pos": [1, 2], "graph": -1})), "no such graph");
        refused(&call(&mut h, "ui.drag.hold", json!({"pos": [1, 2], "graph": "Nope"})), "no such graph");
        refused(&call(&mut h, "ui.drag.hold", json!({"pos": [1, 2], "graph": 0, "document": 999})), "no open package 999");
        refused(&call(&mut h, "ui.drag.release", json!({})), "no drag is held");
        assert_eq!(call(&mut h, "ui.no.such.hook", json!({})), json!("none"));
        let app = h.state();
        assert!(app.hooks.parameter_menu.is_none() && app.hooks.library_filter.is_none() && app.hooks.drag.is_none());
        assert!(app.ui.library_selected.is_none());
        assert!(app.expose_parameter_dialog.is_none());
    }

    /// The direct hooks change the state they name, and `ui.inspect` reports it.
    #[test]
    fn hooks_set_state_and_inspect_reports_it() {
        let mut h = window(materialcraft_engine::new_session(), UiState::default());
        assert_eq!(call(&mut h, "ui.toast", json!({"text": "Hello", "error": true}))["ok"], json!(true));
        assert_eq!(call(&mut h, "ui.update.status", json!({"status": "failed", "message": "offline"}))["ok"], json!(true));
        assert_eq!(call(&mut h, "ui.explorer.select", json!({"target": {"kind": "graph", "index": 0}}))["ok"], json!(true));
        assert_eq!(call(&mut h, "ui.library.select", json!({"entry": "node:blur"}))["ok"], json!(true));
        assert_eq!(h.state().ui.library_selected.as_deref(), Some("node:blur"));
        let reply = call(&mut h, "ui.properties.parameterMenu", json!({"id": 7, "param": "intensity", "menu": "inheritance"}));
        assert_eq!(reply["ok"], json!(true), "{reply}");
        let menu = h.state().hooks.parameter_menu.clone().expect("a request");
        assert_eq!(menu, ParameterMenu { node: materialcraft_engine::core::NodeId(7), param: "intensity".into(), base: true, inheritance: true });
        call(&mut h, "ui.properties.parameterMenu", json!({"id": 7, "param": "intensity", "base": true}));
        assert!(h.state().hooks.parameter_menu.as_ref().is_some_and(|menu| menu.base && !menu.inheritance));
        // No Properties panel draws a menu for node 7, so the frame reports the request and clears it.
        h.run_steps(2);
        assert!(h.state().hooks.parameter_menu.is_none());
        let fields = inspected(&mut h);
        let errors = fields["hookErrors"].as_array().expect("errors").clone();
        assert!(errors.iter().any(|error| error.as_str().is_some_and(|e| e.contains("parameterMenu") && e.contains("node 7"))), "{errors:?}");
        assert!(inspected(&mut h)["hookErrors"].as_array().is_some_and(Vec::is_empty), "inspect drains the errors");
        assert_eq!(fields["librarySelected"], json!("node:blur"));
        assert_eq!(fields["drag"], Value::Null);
        assert!(fields["widgets"].is_array(), "{:?}", fields["widgets"]);
        assert_eq!(fields["view3d"]["tool"], json!(tool_name(h.state().view3d.tool)));
        for key in ["wires", "nodeSearch", "view2dImage", "view3dPicture", "preferencesPage", "cookHold"] {
            assert!(fields.contains_key(key), "{key}");
        }
    }

    /// The library filter request opens the Library's filter popup, whose rows toggle the filters; closing it clears
    /// the request.
    #[test]
    fn library_filter_hook_opens_the_filter_menu() {
        let mut h = window(materialcraft_engine::new_session(), UiState::default());
        assert_eq!(call(&mut h, "ui.library.filter", json!({"open": true}))["ok"], json!(true));
        h.run_steps(3);
        assert!(inspected(&mut h)["hookErrors"].as_array().is_some_and(Vec::is_empty));
        let missing = h.state().ui.library_show_missing;
        h.get_by_label("Show nodes not in MaterialCraft yet").click();
        h.run_steps(3);
        assert_ne!(h.state().ui.library_show_missing, missing);
        call(&mut h, "ui.library.filter", json!({"open": false}));
        h.run_steps(3);
        assert!(h.state().hooks.library_filter.is_none());
    }

    /// `ui.set` hook keys are validated before anything merges and apply after.
    #[test]
    fn set_keys_validate_then_apply() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default());
        let ctx = egui::Context::default();
        let set = |app: &mut MaterialCraftApp, patch: Value| crate::control::handle(app, &ctx, "ui.set", &patch);
        for (patch, says) in [
            (json!({"preferencesPage": "Nowhere"}), "unknown preferencesPage"),
            (json!({"preferencesPage": 3}), "unknown preferencesPage"),
            (json!({"cookHold": "yes"}), "`cookHold` must be true or false"),
            (json!({"view3d": []}), "`view3d` must be an object"),
            (json!({"view3d": {"sceneBrowser": 1}}), "`sceneBrowser` must be"),
            (json!({"view3d": {"tool": "laser"}}), "unknown view3d tool"),
            (json!({"view3d": {"tool": 2}}), "unknown view3d tool"),
            (json!({"view3d": {"inspected": "teapot"}}), "unknown view3d inspected"),
            (json!({"view3d": {"zoom": 2}}), "unknown view3d key `zoom`"),
            (json!({"cookHold": true, "view3d": {"selected": "no"}}), "`selected` must be"),
        ] {
            let reply = set(&mut app, patch.clone());
            refused(&reply, says);
            assert!(!app.cooker.hold, "a refused patch applies nothing: {patch}");
        }
        let page = crate::preferences::PAGES[1];
        let reply = set(
            &mut app,
            json!({"preferencesPage": page, "cookHold": true, "view3d": {"sceneBrowser": true, "tool": "light", "displayToolsHidden": true, "selected": true, "inspected": "lights"}}),
        );
        assert_eq!(reply["ok"], json!(true), "{reply}");
        assert_eq!(app.ui.preferences_page, page);
        assert!(app.cooker.hold);
        let view = &app.view3d;
        assert!(view.scene_browser && view.display_tools_hidden && view.selected);
        assert_eq!(tool_name(view.tool), "light");
        assert_eq!(crate::view3d::inspected(&app), Some(Subject::Lights));
        assert_eq!(set(&mut app, json!({"cookHold": false, "view3d": {"inspected": null, "tool": "select"}}))["ok"], json!(true));
        assert!(!app.cooker.hold);
        assert!(app.view3d.selection_tool);
        assert_eq!(tool_name(app.view3d.tool), "light");
        assert_eq!(crate::view3d::inspected(&app), None);

        // Non-object patches have no hook keys
        assert!(SetKeys::take(&mut json!(5)).is_ok());
    }

    #[test]
    fn inspection_follows_a_channel_on_its_material_and_refuses_missing_targets() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let ctx = egui::Context::default();
        let set = |app: &mut MaterialCraftApp, slot: usize, subject: &str| {
            crate::control::handle(app, &ctx, "ui.set", &json!({"view3d":{"materialIndex":slot,"inspected":subject}}))
        };
        app.run("view.3d.material.add", json!({"name":"Paint"})).unwrap();
        assert_eq!(set(&mut app, 1, "material.geometryNormal")["ok"], true);
        assert_eq!(crate::view3d::inspected(&app), Some(Subject::MaterialInput("geometryNormal")));
        assert_eq!(app.view3d.material_index, 1);
        refused(&set(&mut app, 2, "material.baseColor"), "unknown materialIndex");
        assert_eq!(app.view3d.material_index, 1);
        app.run("view.3d", json!({"materialIndex":1,"shader":"unlit"})).unwrap();
        assert_eq!(crate::view3d::inspected(&app), Some(Subject::Material));
        refused(&set(&mut app, 1, "material.geometryNormal"), "material input is not available");
        assert_eq!(set(&mut app, 0, "material.geometryNormal")["ok"], true);
        assert_eq!(crate::control::handle(&mut app, &ctx, "ui.set", &json!({"view3d":{"materialIndex":1}}))["ok"], true);
        assert_eq!(crate::view3d::inspected(&app), Some(Subject::Material));
        assert_eq!(set(&mut app, 1, "light2")["ok"], true);
        assert_eq!(crate::view3d::inspected(&app), Some(Subject::Point(1)));
        app.run("view.3d", json!({"light2":{"enabled":false}})).unwrap();
        assert_eq!(crate::view3d::inspected(&app), Some(Subject::Point(1)));
    }

    /// A held drag from a graph's Explorer row is reported until it is released or cancelled.
    #[test]
    fn drag_hold_is_reported_until_released() {
        let mut h = harness();
        for drop in [false, true] {
            let name = h.state().session.graph().expect("graph").name.clone();
            assert_eq!(call(&mut h, "ui.drag.hold", json!({"graph": name, "pos": [800, 400]})), json!("afterInput"));
            h.run_steps(3);
            let drag = inspected(&mut h)["drag"].clone();
            assert_eq!(drag["document"], json!(h.state().session.document_id), "{drag}");
            assert!(drag["graph"].is_string(), "{drag}");
            assert_eq!(call(&mut h, "ui.drag.release", json!({"drop": drop})), json!("afterInput"));
            h.run_steps(3);
            assert!(h.state().hooks.drag.is_none());
        }
    }

    #[test]
    fn explorer_creation_selects_the_graph_in_the_chosen_package() {
        let mut h = harness();
        let first = h.state().session.document_id;
        h.state_mut().run("file.newPackage", json!({"name":"Destination"})).unwrap();
        let destination = h.state().session.document_id;
        h.state_mut().run("file.newPackage", json!({"name":"Active"})).unwrap();
        let active = h.state().session.document_id;
        let target = json!({"kind":"package","document":first});
        let action = json!({"target":target,"pick":"ui.newGraph"});
        call(&mut h, "ui.explorer.select", json!({"target":target}));
        h.run_steps(3);

        assert_eq!(call(&mut h, "ui.explorer.menu", action.clone())["ok"], true);
        h.run_steps(4);
        assert_eq!(h.state().ui.new_graph_package, Some(first));
        assert_eq!(h.state().session.document_id, active);
        h.key_press(egui::Key::Escape);
        h.run_steps(4);

        assert_eq!(h.state().session.document_id, active);
        assert_eq!(h.state().ui.explorer.selected, Some(ExplorerTarget::Package { document: first }));
        assert!(!h.state().ui.windows.new_graph);

        assert_eq!(call(&mut h, "ui.explorer.menu", action)["ok"], true);
        h.state_mut().ui.new_graph_package = Some(destination);
        h.run_steps(4);
        button(&h, "Create").click();
        h.run_steps(5);

        let app = h.state();
        assert!(!app.ui.windows.new_graph);
        assert_eq!(app.session.document_id, destination);
        assert_eq!(app.ui.explorer.selected, Some(ExplorerTarget::Graph { document: destination, index: app.session.graph }));
        assert!(crate::explorer::inactive_package_save(app).is_none());
    }

    #[test]
    fn inspection_prioritizes_open_menus_only_for_the_default_page() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.ui.windows.home = false;
        let mut h = Harness::builder()
            .with_size(egui::vec2(1600.0, 960.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
                WindowHost::of(ctx).keep_access_tree();
            })
            .build_ui_state(
                |ui, app| {
                    app.step(&ui.ctx().clone());

                    // Fill the first page before the popup is drawn
                    let mut rows = ui.new_child(egui::UiBuilder::new().id_salt("rows"));
                    for index in 0..access::DEFAULT_LIMIT {
                        rows.label(format!("Row {index}"));
                    }

                    app.draw(ui);
                },
                app,
            );
        h.run_steps(4);
        let ctx = h.ctx.clone();
        let target = json!({"kind":"package"});
        assert_eq!(call(&mut h, "ui.explorer.menu", json!({"target":target})), json!("afterInput"));
        h.run_steps(4);

        let inspect =
            |h: &mut Harness<'static, MaterialCraftApp>, params: Value| crate::control::handle(h.state_mut(), &ctx, "ui.inspect", &params)["result"].take();
        let default = inspect(&mut h, json!({}));
        let null_limit = inspect(&mut h, json!({"limit":null}));
        let explicit = inspect(&mut h, json!({"limit":access::DEFAULT_LIMIT}));
        let labels = inspect(&mut h, json!({"role":"Label"}));

        assert_eq!(default["truncated"], true);
        assert_eq!(default["count"], explicit["count"]);
        assert_eq!(default["widgets"].as_array().unwrap().len() as u64, access::DEFAULT_LIMIT);
        assert!(default["widgets"] == null_limit["widgets"]);
        assert!(default["widgets"][0]["role"].as_str().unwrap().starts_with("Menu"));
        let tree = access::inspect(&WindowHost::of(&ctx), ViewportId::ROOT, &json!({})).unwrap();
        assert!(explicit["widgets"] == tree["widgets"]);

        let filtered = access::inspect(&WindowHost::of(&ctx), ViewportId::ROOT, &json!({"role":"Label"})).unwrap();
        assert!(labels["widgets"] == filtered["widgets"]);
        assert_eq!(labels["count"], filtered["count"]);
        assert_eq!(labels["truncated"], filtered["truncated"]);
    }

    #[test]
    fn inspection_keeps_the_filtered_widgets_and_their_limit() {
        let mut h = harness();
        let ctx = h.ctx.clone();
        let params = json!({"role":"Button","limit":1});

        let reply = crate::control::handle(h.state_mut(), &ctx, "ui.inspect", &params);

        let result = &reply["result"];
        assert_eq!(result["widgets"].as_array().unwrap().len(), 1);
        assert_eq!(result["widgets"][0]["role"], "Button");
        assert!(result["count"].as_u64().unwrap() > 1);
        assert_eq!(result["truncated"], true);
    }

    /// The Explorer menu hook opens a row's context menu and waits for a submenu row; a request for a row that never
    /// draws is reported, and the next request replaces it with a report.
    #[test]
    fn explorer_menu_waits_for_its_submenu() {
        let mut h = harness();

        // The unsaved mark must still allow a row match
        h.state_mut().run("folder.create", json!({"name": "Folder"})).unwrap();
        h.run_steps(4);
        assert!(h.state().session.modified);

        let target = json!({"kind": "package"});
        assert_eq!(call(&mut h, "ui.explorer.menu", json!({"target": target, "open": "No such submenu"})), json!("afterInput"));
        assert_eq!(call(&mut h, "ui.explorer.menu", json!({"target": target, "open": "Still no such submenu"})), json!("afterInput"));

        let errors = inspected(&mut h)["hookErrors"].clone();
        assert!(errors.to_string().contains("never drew before the next request"), "{errors}");
        assert!(errors.to_string().contains("has not drawn yet"), "{errors}");

        h.run_steps(4);
        assert!(h.state().hooks.pending.is_some(), "a row that never draws stays pending");
        refused(&call(&mut h, "ui.explorer.menu", json!({"target": target, "pick": "no.such.command"})), "");
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
    }

    #[test]
    fn explorer_menu_picks_refuse_save_and_import_for_read_only_packages() {
        let mut h = harness();
        h.state_mut().session.path = Some("sbs://functions.sbs".into());
        let target = json!({"kind": "package"});

        for pick in ["file.save", "file.importBitmap", "file.importVector"] {
            refused(&call(&mut h, "ui.explorer.menu", json!({"target": target, "pick": pick})), "Read-only");
            assert!(h.state().picks.is_empty(), "{pick} opened a dialog");
        }
    }

    #[test]
    fn explorer_materialx_pick_requires_a_material_graph() {
        let mut h = harness();
        h.state_mut().run("file.new", json!({"kind": "function", "name": "Helper", "template": "empty"})).unwrap();
        let function = h.state().session.graph;
        let pick = |index| json!({"target": {"kind": "graph", "index": index}, "pick": crate::menus::EXPLORER_EXPORT_MATERIALX});

        refused(&call(&mut h, "ui.explorer.menu", pick(function)), "material graph");
        assert!(!h.state().ui.windows.export);

        assert_eq!(call(&mut h, "ui.explorer.menu", pick(0))["ok"], true);
        assert!(h.state().ui.windows.export);
        assert_eq!(h.state().ui.export_tab, crate::export::ExportTab::MaterialX);
        assert_eq!(h.state().session.graph, 0);
    }

    fn button<'h>(h: &'h Harness<'static, MaterialCraftApp>, label: &'h str) -> egui_kittest::Node<'h> {
        h.get(By::new().role(egui::accesskit::Role::Button).label(label))
    }

    /// The expose hook opens the Expose Parameter dialog with its fields filled; OK stays disabled while the
    /// identifier breaks a rule, and adds the graph input once it does not.
    #[test]
    fn expose_hook_fills_the_dialog_and_ok_adds_the_input() {
        let mut h = harness();
        let id = h.state_mut().run("graph.node.add", json!({"def": "blur"})).and_then(|added| added["id"].as_u64()).expect("a blur");
        h.run_steps(3);
        let open = |identifier: &str| json!({"id": id, "param": "intensity", "identifier": identifier, "label": "Strength", "group": "Look", "description": "How much"});
        assert_eq!(call(&mut h, "ui.properties.expose", open("bad id"))["ok"], json!(true));
        h.run_steps(4);
        assert!(button(&h, "OK").accesskit_node().is_disabled(), "a bad identifier disables OK");
        assert!(h.query_all_by_label("Use letters, digits and underscores for the identifier.").next().is_some(), "the rule is explained");
        h.state_mut().expose_parameter_dialog.as_mut().expect("the dialog").preset_fields(Some("strength"), None, None, None);
        h.run_steps(3);
        button(&h, "OK").click();
        h.run_steps(4);
        assert!(h.state().expose_parameter_dialog.is_none(), "OK closes the dialog");
        let graph = h.state().session.graph().expect("graph");
        let input = graph.exposed.iter().find(|input| input.id == "strength").expect("the new input");
        assert_eq!((input.label.as_str(), input.group.as_str(), input.description.as_str()), ("Strength", "Look", "How much"));

        // The identifier is taken now; the Group list opens once the dialog has drawn. The first blur's intensity is
        // bound to the input, so a second blur offers its own.
        let id = h.state_mut().run("graph.node.add", json!({"def": "blur"})).and_then(|added| added["id"].as_u64()).expect("a blur");
        let mut again = json!({"id": id, "param": "intensity", "identifier": "strength"});
        again["open"] = json!("group");
        let reply = call(&mut h, "ui.properties.expose", again);
        assert!(reply["result"]["opens"].is_string(), "{reply}");
        h.run_steps(6);
        assert!(h.state().hooks.pending.is_none(), "the Group list request was served");
        assert_eq!(inspected(&mut h)["hookErrors"], json!([]));
        assert!(h.query_all_by_label("An input already uses this identifier.").next().is_some(), "the rule is explained");
        assert!(button(&h, "OK").accesskit_node().is_disabled());
        h.state_mut().expose_parameter_dialog.as_mut().expect("the dialog").preset_fields(Some("strength2"), None, None, None);
        h.run_steps(3);
        button(&h, "Cancel").click();
        h.run_steps(4);
        assert!(h.state().expose_parameter_dialog.is_none(), "Cancel closes the dialog");
        assert!(!h.state().session.graph().expect("graph").exposed.iter().any(|input| input.id == "strength2"));
    }

    /// The library hook selects an entry and opens its context menu, whose rows star the entry and add it.
    #[test]
    fn library_select_hook_opens_the_entry_menu() {
        let mut h = window(materialcraft_engine::new_session(), UiState::default());
        h.state_mut().ui.library_search = "blur".into();
        h.run_steps(3);

        assert_eq!(call(&mut h, "ui.library.select", json!({"entry": "node:blur", "menu": true})), json!("afterInput"));
        h.run_steps(4);

        assert_eq!(h.state().ui.library_selected.as_deref(), Some("node:blur"));

        let nodes = h.state().session.graph().expect("graph").nodes.len();
        h.get(By::new().role(egui::accesskit::Role::MenuItem).label("Add to graph")).click();
        h.run_steps(3);

        assert_eq!(h.state().session.graph().expect("graph").nodes.len(), nodes + 1);

        assert_eq!(call(&mut h, "ui.library.select", json!({"entry": "node:blur", "menu": true})), json!("afterInput"));
        h.run_steps(4);
        h.get(By::new().role(egui::accesskit::Role::MenuItem).label("Add To Favorites")).click();
        h.run_steps(3);

        assert!(h.state().ui.library_favorites.iter().any(|id| id == "node:blur"));

        // The tile now has a Favorite badge in its accessible name. It must still be selectable.
        assert_eq!(call(&mut h, "ui.library.select", json!({"entry": "node:blur", "menu": true})), json!("afterInput"));
    }

    #[test]
    fn open_graph_base_function_hook_refuses_a_missing_driver_without_leaving_the_previous_canvas() {
        use materialcraft_engine::core::{BaseParameter, FunctionGraph, Value};
        let mut h = harness();
        let function = FunctionGraph::constant(Value::Int(7));
        h.state_mut().run("graph.baseFunction", json!({"param":"randomseed","function":function})).unwrap();
        let opened = call(&mut h, "ui.graph.openFunction", json!({"base":true,"parameter":"randomseed"}));
        assert_eq!(opened["ok"], true);
        refused(&call(&mut h, "ui.graph.openFunction", json!({"base":true,"parameter":"outputsize"})), "missing graph outputsize function");
        assert_eq!(h.state().function_editor.as_ref().unwrap().target, crate::function::FunctionTarget::GraphBase(BaseParameter::RandomSeed));
    }

    /// The function hook opens a processor's function editor, and refuses a parameter without one.
    #[test]
    fn open_function_hook_opens_the_editor() {
        let mut h = harness();
        let node = h.state_mut().run("graph.node.add", json!({"def": "blur"})).and_then(|added| added["id"].as_u64()).expect("a blur");
        refused(&call(&mut h, "ui.graph.openFunction", json!({"node": node, "parameter": "intensity"})), "no function to edit");
        assert!(h.state().function_editor.is_none());
        let set = h.state_mut().run("graph.node.function", json!({"id": node, "param": "intensity", "mode": "constant", "value": 0.5}));
        assert!(set.is_some(), "the intensity takes a function");
        let reply = call(&mut h, "ui.graph.openFunction", json!({"node": node, "parameter": "intensity"}));
        assert_eq!(reply["ok"], json!(true), "{reply}");
        assert!(h.state().function_editor.is_some());
    }

    /// With the FX-Map editor open, the function hook names a pattern node; one past `u32` is refused.
    #[test]
    fn open_function_hook_in_the_fx_map_editor() {
        let mut h = window(materialcraft_engine::sample_session(), UiState::default());
        let owner = h.state().session.graph().expect("graph").nodes.iter().find(|node| node.def == "fx_map").expect("an FX-Map").id;
        let graph = h.state().session.graph;
        h.state_mut().pattern_editor = Some(crate::pattern::PatternEditor::new(graph, owner));
        refused(&call(&mut h, "ui.graph.openFunction", json!({"node": u64::MAX, "parameter": "x"})), "pattern node");
        refused(&call(&mut h, "ui.graph.openFunction", json!({"node": 0, "parameter": "no_such_parameter"})), "holds no function");
    }
}

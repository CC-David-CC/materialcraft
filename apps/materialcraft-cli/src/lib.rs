//! Headless MaterialCraft command line: inspect, script, cook, export and render packages, and
//! serve agents over MCP or JSON lines. Never opens a window. `run` is the whole program, so it can
//! be tested in-process as well as through the binary; `materialcraft-cli --help` lists the
//! subcommands. The conventions are RFC-0018's: exit 0, 1 (a command failed) or 2 (a usage error),
//! results on stdout, `error: <message>` on stderr.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod args;
mod error;

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

use clap::CommandFactory;
use materialcraft_automation::agents::{self, WhenAppClosed};
use materialcraft_automation::live::LiveConfig;
use materialcraft_automation::security::{client_token, server_token};
use materialcraft_automation::{AuthorizedWorkspace, BridgeClient, Filesystem, Headless, MaterialCraftMcp, RenderOptions, rpc};
use serde_json::{Value, json};

use args::{
    Assignment, BatchArgs, Cli, Command, CommandsArgs, CookArgs, ExportArgs, GraphArgs, InfoArgs, McpArgs, NewArgs, NodesArgs, PublishArgs, RenderArgs,
    RootArgs, RunArgs, ServeArgs, parse, published,
};
use error::{CliError, unicode};

/// Writes a line. A closed pipe (`materialcraft-cli nodes | head`) is not worth an error: the rest
/// of the output is dropped.
macro_rules! outln {
    ($to:expr, $($arg:tt)*) => {
        drop(writeln!($to, $($arg)*))
    };
}

/// `materialcraft-cli <version> (<commit> <date>)`'s version part.
fn version() -> String {
    let sha = env!("MATERIALCRAFT_BUILD_SHA");
    let short = sha.get(..7).unwrap_or(sha);
    let date = env!("MATERIALCRAFT_BUILD_DATE");
    if short.is_empty() { materialcraft_engine::VERSION.to_string() } else { format!("{} ({short} {date})", materialcraft_engine::VERSION) }
}

/// The command line's clap definition.
pub fn command() -> clap::Command {
    Cli::command().version(version())
}

/// A Launcher-only protocol argument, in either the separate or the `=` form. The Launcher's
/// Nightly protocol belongs to the GUI alone and is refused before any parsing.
fn nightly_protocol_argument(args: &[OsString]) -> Option<String> {
    args.iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .find(|arg| ["--launch-profile", "--profile-root"].iter().any(|flag| arg == flag || arg.starts_with(&format!("{flag}="))))
}

/// Run the CLI on its arguments (without the program name), writing results to `out` and
/// diagnostics to `err`. Returns the process exit code: 0 on success, 1 on failure, 2 for a usage
/// error. Help and the version go to `out`, exit 0. `mcp` and `serve` speak on the process's own
/// stdin and stdout.
pub fn run<I, T>(args: I, out: &mut dyn Write, err: &mut dyn Write) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    if let Some(argument) = nightly_protocol_argument(&args) {
        outln!(err, "error: {argument} is the MaterialCraft Nightly GUI's protocol; this tool has no such channel");
        return 2;
    }

    // Clap also returns help and version requests through its error path
    let cli = match parse(&args) {
        Ok(cli) => cli,
        Err(e) => {
            let written = if e.use_stderr() { write!(&mut *err, "{}", e.render()) } else { write!(&mut *out, "{}", e.render()) };
            return match written {
                Err(write_error) if write_error.kind() != std::io::ErrorKind::BrokenPipe => {
                    outln!(err, "error: {}", CliError::Output(write_error));
                    1
                }
                _ => e.exit_code(),
            };
        }
    };

    match dispatch(cli.command, out, err) {
        Ok(()) => 0,
        Err(e) => {
            outln!(err, "error: {e}");
            1
        }
    }
}

fn dispatch(command: Command, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), CliError> {
    match command {
        Command::Info(a) => info(&a, out),
        Command::Publish(a) => publish(&a, out),
        Command::Commands(a) => commands(&a, out),
        Command::Nodes(a) => nodes(&a, out),
        Command::Run(a) => run_command(&a, out, err),
        Command::Batch(a) => batch(&a, out, err),
        Command::New(a) => new(&a, out),
        Command::Cook(a) => cook(&a, out),
        Command::Export(a) => export(&a, out),
        Command::Render(a) => render(&a, out),
        Command::Mcp(a) => mcp(&a, err),
        Command::Serve(a) => serve(&a, err),
    }
}

/// A headless session on `input` (an .sbs package, or `sample`), with local file access. A single
/// command cooks on the CPU unless MATERIALCRAFT_COMPUTE asks for GPU filters; a batch keeps the
/// engine's default, so its steps share one device.
fn open(input: &Path, batch: bool) -> Result<Headless, CliError> {
    let mut session = Headless::default_session();
    if !batch {
        session.cook_resources.gpu_filters = matches!(std::env::var("MATERIALCRAFT_COMPUTE").as_deref(), Ok("gpu" | "auto"));
    }
    let mut h = Headless::new(session, Filesystem::TrustedLocal);
    if input != Path::new("sample") {
        h.load(unicode(input)?)?;
    }
    Ok(h)
}

/// [`open`], cooking within the FX-Map budget the command was given.
fn open_within(input: &Path, batch: bool, budget: &args::BudgetArgs) -> Result<Headless, CliError> {
    let budget = budget.resolve()?;
    let mut h = open(input, batch)?;
    h.session.pattern_budget = budget;
    Ok(h)
}

/// Writes a result line. A closed pipe drops the rest of the output without failing; any other
/// write error fails the command, since its result never reached the reader.
fn result_line(out: &mut dyn Write, text: &str) -> Result<(), CliError> {
    match writeln!(out, "{text}") {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(CliError::Output(e)),
        _ => Ok(()),
    }
}

fn print(out: &mut dyn Write, v: &Value) -> Result<(), CliError> {
    result_line(out, &serde_json::to_string_pretty(v).unwrap_or_else(|e| format!("{{\"error\": \"{e}\"}}")))
}

/// Open `--graph` and apply every `--set <input>=<value>` (the value is JSON, else a string)
fn select_graph(h: &mut Headless, graph: &GraphArgs, set: &[Assignment]) -> Result<(), CliError> {
    if let Some(g) = graph.value() {
        h.command_run("graph.open", json!({"graph": g}))?;
    }
    for Assignment { id, value } in set {
        let value = serde_json::from_str(value).unwrap_or_else(|_| Value::String(value.clone()));
        h.command_run("graph.exposed.set", json!({"id": id, "value": value})).map_err(|source| CliError::Set { id: id.clone(), source })?;
    }
    Ok(())
}

fn info(a: &InfoArgs, out: &mut dyn Write) -> Result<(), CliError> {
    let mut h = open(&a.input, false)?;
    let report = if published(&a.input) { h.command_run("material.info", Value::Null)? } else { h.inspect() };
    print(out, &report)?;
    Ok(())
}

fn commands(a: &CommandsArgs, out: &mut dyn Write) -> Result<(), CliError> {
    print(out, &open(Path::new("sample"), false)?.command_list(a.filter.as_deref()))?;
    Ok(())
}

fn nodes(a: &NodesArgs, out: &mut dyn Write) -> Result<(), CliError> {
    let mut h = open(Path::new("sample"), false)?;
    print(out, &h.command_run("library.list", json!({"filter": a.filter, "category": a.category}))?)?;
    Ok(())
}

fn save_warnings(reply: &Value, err: &mut dyn Write) {
    for warning in reply["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        outln!(err, "warning: {warning}");
    }
}

fn run_command(args: &RunArgs, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), CliError> {
    let mut headless = open_within(&args.input, false, &args.budget)?;

    print(out, &headless.command_run(&args.id, args.params.clone().unwrap_or(Value::Null))?)?;

    if let Some(path) = &args.output {
        save_warnings(&headless.save(Some(unicode(path)?))?, err);
    }

    Ok(())
}

fn batch(args: &BatchArgs, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), CliError> {
    let text = std::fs::read_to_string(&args.script).map_err(|source| CliError::File { path: args.script.clone(), source })?;
    let script: Value = serde_json::from_str(&text).map_err(CliError::Script)?;
    let (input, steps, save) = match &script {
        Value::Array(steps) => ("sample", steps.as_slice(), None),
        obj => (
            obj.get("open").and_then(Value::as_str).unwrap_or("sample"),
            obj.get("steps").and_then(Value::as_array).map_or(&[][..], Vec::as_slice),
            obj.get("save").and_then(Value::as_str),
        ),
    };

    let mut headless = open_within(Path::new(input), true, &args.budget)?;
    let report = headless.batch(steps);
    print(out, &report)?;
    if !report["failed"].is_null() {
        return Err(CliError::BatchStopped);
    }

    if let Some(path) = save {
        save_warnings(&headless.save(Some(path))?, err);
    }

    Ok(())
}

fn new(a: &NewArgs, out: &mut dyn Write) -> Result<(), CliError> {
    let mut h = open(Path::new("sample"), false)?;
    h.command_run("file.newPackage", json!({"name": a.name.as_deref().unwrap_or("Untitled package"),"empty":true}))?;
    if a.template != "package" {
        h.command_run("file.new", json!({"template": a.template, "size": a.size.unwrap_or(1024), "name": a.name}))?;
    }
    print(out, &h.save(Some(unicode(&a.output)?))?)?;
    Ok(())
}

fn publish(a: &PublishArgs, out: &mut dyn Write) -> Result<(), CliError> {
    let mut h = open(&a.input, false)?;
    print(out, &h.export_material(&json!({"path": unicode(&a.output)?, "graph": a.graph.value()}))?)?;
    Ok(())
}

/// The parameters of `material.cook` and `file.export`: the values, the images and the size.
fn cook_parameters(graph: &GraphArgs, set: &[Assignment], inputs: &[Assignment], size: Option<args::Size>, preset: Option<&str>) -> Value {
    let values: serde_json::Map<String, Value> =
        set.iter().map(|a| (a.id.clone(), serde_json::from_str(&a.value).unwrap_or_else(|_| json!(a.value)))).collect();
    let inputs: serde_json::Map<String, Value> = inputs.iter().map(|a| (a.id.clone(), json!(a.value))).collect();
    json!({"graph": graph.value(), "size": size.map(args::Size::value), "preset": preset, "values": values, "inputs": inputs})
}

fn cook(a: &CookArgs, out: &mut dyn Write) -> Result<(), CliError> {
    let mut h = open_within(&a.input, false, &a.budget)?;

    // A material cooks at its own size because the parser rejects `--full`
    if published(&a.input) || a.size.is_some() || !a.inputs.is_empty() || a.preset.is_some() {
        print(out, &h.command_run("material.cook", cook_parameters(&a.graph, &a.set, &a.inputs, a.size, a.preset.as_deref()))?)?;
    } else {
        select_graph(&mut h, &a.graph, &a.set)?;
        print(out, &h.command_run("graph.cook", json!({"full": a.full}))?)?;
    }

    Ok(())
}

fn export(args: &ExportArgs, out: &mut dyn Write) -> Result<(), CliError> {
    let mut headless = open_within(&args.input, false, &args.budget)?;
    let mut params = cook_parameters(&args.graph, &args.set, &args.inputs, args.size, args.preset.as_deref());

    // Clap requires exactly one of the output directory and `--out`
    let Some(directory) = args.out.as_deref().or(args.dir.as_deref()) else { return Ok(()) };
    if !args.output_id.is_empty() && args.profile == Some(args::Profile::Materialx) {
        let document = directory.join("material.mtlx");
        if document.try_exists().map_err(|source| CliError::File { path: document.clone(), source })? {
            return Err(CliError::ExistingMaterial(document));
        }
    }

    params["dir"] = json!(unicode(directory)?);
    params["format"] = json!(args.format);
    params["depth"] = json!(args.depth);
    params["pattern"] = json!(args.pattern);
    if !args.output_id.is_empty() {
        params["outputs"] = json!(args.output_id);
    }

    if !args.color_space.is_empty() {
        params["colorSpaces"] = Value::Object(args.color_space.iter().map(|entry| (entry.id.clone(), json!(entry.value))).collect());
    }
    params["profile"] = json!(args.profile.map(|profile| profile.name()));
    params["normalFormat"] = json!(args.normal_format.map(|format| format.name()));
    if let Some(scale) = args.displacement_scale.and_then(serde_json::Number::from_f64) {
        params["displacementScale"] = scale.into();
    }

    print(out, &headless.export(&params)?)?;
    Ok(())
}

fn render(a: &RenderArgs, out: &mut dyn Write) -> Result<(), CliError> {
    let mut h = open_within(&a.input, false, &a.budget)?;
    select_graph(&mut h, &a.graph, &a.set)?;
    let options = RenderOptions {
        view: a.view.map(|view| view.name().to_string()),
        width: a.size.map(|s| s.width),
        height: a.size.map(|s| s.height),
        yaw: a.yaw,
        pitch: a.pitch,
        scene: a.scene.clone(),
        node: a.node,
        port: None,
        full: a.full,
        tiling: a.tiling,
        hq: a.hq,
        displacement: a.displacement,
    };
    let rendered = h.render_png(&options)?;
    materialcraft_engine::formats::write_atomic(&a.output, &rendered.png).map_err(|source| CliError::Write { path: a.output.clone(), source })?;
    print(out, &json!({"path": a.output.to_string_lossy(), "width": rendered.width, "height": rendered.height}))?;
    Ok(())
}

/// File access for servers: none without roots, else only below them
fn workspace(roots: &RootArgs) -> Result<Filesystem, CliError> {
    if roots.read_root.is_none() && roots.write_root.is_none() {
        return Ok(Filesystem::Denied);
    }

    Ok(Filesystem::Workspace(AuthorizedWorkspace::new(roots.read_root.as_deref(), roots.write_root.as_deref())?))
}

/// What `--bridge` says on stderr while it still works.
const BRIDGE_DEPRECATED: &str = "materialcraft-cli: `mcp --bridge` is deprecated and goes away in the next release: turn on Edit > Preferences > AI Agents > Let AI agents use this window in MaterialCraft (with the suite's AI-MCP flag, ArtCraft Launcher > Settings > AI agents instead) and run plain `materialcraft-cli mcp`, which finds the open window by itself";

/// `mcp`: `--bridge` (deprecated) drives an app started with `--control`. Otherwise plain `mcp`
/// uses the open window where agents may reach it, which needs the app's settings folder to publish
/// its connection in; `--headless`, or no settings folder, is a session without a window.
fn mcp(a: &McpArgs, err: &mut dyn Write) -> Result<(), CliError> {
    let rt = tokio::runtime::Runtime::new().map_err(CliError::Serve)?;
    let server = if let Some(port) = a.bridge {
        outln!(err, "{BRIDGE_DEPRECATED}");
        MaterialCraftMcp::bridge(BridgeClient::new(port, client_token(port, a.token.clone())?))
    } else {
        let when_closed = a.when_closed.as_deref().and_then(WhenAppClosed::parse);
        match (a.headless, agents::settings_dir()) {
            (false, Some(dir)) => MaterialCraftMcp::live(live_config(a, dir, when_closed)?),
            _ => {
                if when_closed.is_some() {
                    return Err(CliError::WhenClosedWithoutWindow);
                }

                if a.roots.read_root.is_none() || a.roots.write_root.is_none() {
                    return Err(CliError::HeadlessRootsMissing);
                }

                MaterialCraftMcp::headless(Headless::new(Headless::default_session(), workspace(&a.roots)?))
            }
        }
    };
    rt.block_on(server.serve_stdio()).map_err(|e| CliError::Automation(materialcraft_automation::AutomationError::Other(e.to_string())))
}

/// Plain `mcp`: the app's settings folder (its connection file, token and agent settings), the
/// closed-app override, the app beside this CLI to start, and the command's roots for a session
/// without the window.
fn live_config(a: &McpArgs, dir: std::path::PathBuf, when_closed: Option<WhenAppClosed>) -> Result<LiveConfig, CliError> {
    // Validate both roots before the server can answer requests
    workspace(&a.roots)?;

    let mut config = LiveConfig::new(dir);
    config.when_closed = when_closed;
    config.read_root = a.roots.read_root.clone();
    config.write_root = a.roots.write_root.clone();
    config.launch = std::env::current_exe().ok().and_then(|exe| agents::launcher(&exe));
    Ok(config)
}

fn serve(a: &ServeArgs, err: &mut dyn Write) -> Result<(), CliError> {
    let h = Arc::new(Mutex::new(Headless::new(Headless::default_session(), workspace(&a.roots)?)));
    match a.port {
        Some(port) => {
            // Bind first to preserve a busy port's token file and name an ephemeral port's token correctly
            let listener = rpc::bind_tcp(port)?;
            let addr = listener.local_addr().map_err(CliError::Serve)?;
            let (token, file) = server_token(addr.port())?;
            outln!(err, "materialcraft-cli: serving JSON lines on {addr}");
            if let Some(f) = &file {
                outln!(err, "materialcraft-cli: token in {}", f.display());
            }
            rpc::serve_listener(listener, h, token)?;
        }
        None => rpc::serve_lines(&h, std::io::stdin().lock(), std::io::stdout().lock()).map_err(CliError::Serve)?,
    }
    Ok(())
}

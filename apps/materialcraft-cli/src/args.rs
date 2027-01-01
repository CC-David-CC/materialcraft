//! The command line as clap derive types. Values arrive typed, so the commands never validate a
//! string; what clap can't say alone is a [`UsageError`], printed and exited like clap's own.

mod bad_output_space;
mod budget_args;

use bad_output_space::BadOutputSpace;
pub(crate) use budget_args::BudgetArgs;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use clap::error::ErrorKind;
use clap::{ArgGroup, Args, FromArgMatches, Parser, Subcommand, ValueEnum};
use materialcraft_automation::agents::WhenAppClosed;
use materialcraft_automation::security::{TOKEN_ENV, validate_token};
use materialcraft_engine::nodes::pattern::PatternBudget;
use serde_json::{Value, json};

/// The end of the top-level `--help`: library lookup, cooking and exit status.
const AFTER_HELP: &str = concat!(
    "Library graphs (`sbs://` links) load from MATERIALCRAFT_SBS_DIR=<dir> if set, else assets/sbs beside\n",
    "the executable if it exists, else the build's source checkout. The built-in copy is used when the\n",
    "default folder is missing. A missing referenced graph can produce a load warning (including in successful\n",
    "info output). An explicitly configured missing directory prevents library lookup.\n\n",
    "Single commands cook on the CPU by default. Batches and servers select eligible GPU filters automatically.\n",
    "Set MATERIALCRAFT_COMPUTE=auto to enable automatic selection for one command, gpu to prefer eligible GPU\n",
    "filters even on smaller jobs, or cpu to force CPU cooking.\n\n",
    "An FX-Map that exceeds its budget fails. Pass --fx-map-budget, or set MATERIALCRAFT_FXMAP_BUDGET, to\n",
    "raise its limits by a whole-number multiple. Larger budgets can take minutes per image.\n\n",
    "Exit status:\n  0  success\n  1  a command failed\n  2  usage error\n\n",
    "A process ended by a signal exits 128 + the signal number (130 for Ctrl-C), as in the shell.",
);

const INPUTS: &str =
    "An <INPUT> is a .mcraft, .sbs or .mcmat file, or `sample` (the built-in atomic sample). Project output defaults to .mcraft. See docs/control-protocol.md.";

/// Headless MaterialCraft
#[derive(Parser, Debug)]
#[command(name = "materialcraft-cli", propagate_version = true, arg_required_else_help = true, after_help = AFTER_HELP)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Subcommand, Debug)]
pub(crate) enum Command {
    /// JSON graph inspection, or the published interface of a .mcmat
    #[command(after_help = INPUTS)]
    Info(InfoArgs),
    /// Publish the selected material graph with its reachable source dependencies
    #[command(after_help = INPUTS)]
    Publish(PublishArgs),
    /// List the engine commands (id, label, params)
    Commands(CommandsArgs),
    /// List the node library (ids, ports, parameters)
    Nodes(NodesArgs),
    /// Run one command and print its JSON result; -o saves the package
    #[command(after_help = INPUTS)]
    Run(RunArgs),
    /// Run a script of commands
    ///
    /// The script is JSON: [{"id", "params"}, ...] or {"open": <input>, "steps": [...], "save": <out.mcraft>}.
    Batch(BatchArgs),
    /// A new package, optionally with a graph from the starter catalog
    New(NewArgs),
    /// Print the published outputs, sizes and means for a material, or an authoring graph inspection
    #[command(after_help = INPUTS)]
    Cook(CookArgs),
    /// Write output images, or material.mtlx and its baked textures with --profile materialx
    ///
    /// --normal-format requires --profile and declares the input convention. --graph-path selects
    /// a literal SBS path, including numeric names, instead of --graph. Named profiles choose their
    /// own format and filenames: leave out --format and --pattern.
    #[command(after_help = INPUTS)]
    Export(ExportArgs),
    /// Render the material on a 3D scene, or one node's output (--view 2d), to PNG
    ///
    /// No GPU needed. The height output raises the surface; --hq is a beauty render with a finer
    /// mesh, ambient occlusion and a key light.
    #[command(after_help = INPUTS)]
    Render(RenderArgs),
    /// MCP server on stdio, for agents
    ///
    /// While agents may use MaterialCraft (Edit > Preferences > AI Agents > Let AI agents use this
    /// window; with the suite's AI-MCP flag, ArtCraft Launcher > Settings > AI agents instead), each
    /// tool call goes to the open window, found by itself: no port or token to configure. Its files
    /// are opened and saved only in the agent folders of Edit > Preferences > AI Agents
    /// (Documents/ArtCraft/Agents/MaterialCraft by default; the roots do not change them, they replace
    /// them only in a session without a window). While MaterialCraft is closed, that page's choice (or
    /// --when-closed) decides: open it, work without a window, or report an error. Otherwise, and with
    /// --headless, a session without a window, with file access only below the roots.
    Mcp(McpArgs),
    /// JSON lines ({"id","method","params"}) on stdio, or on 127.0.0.1:<port> with a token
    Serve(ServeArgs),
}

#[derive(Args, Debug)]
pub(crate) struct InfoArgs {
    #[arg(value_name = "INPUT")]
    pub(crate) input: PathBuf,
}

/// `--graph` or `--graph-path`: the graph an operation works on.
#[derive(Args, Debug, Default)]
pub(crate) struct GraphArgs {
    /// The graph, by SBS path or index
    #[arg(long, value_name = "SBS-PATH|INDEX", value_parser = graph_selector, conflicts_with = "graph_path")]
    pub(crate) graph: Option<Selector>,
    /// The graph by a literal SBS path, including a numeric name
    #[arg(long, value_name = "SBS-PATH")]
    pub(crate) graph_path: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Selector {
    Index(u64),
    Name(String),
}

fn graph_selector(s: &str) -> Result<Selector, std::convert::Infallible> {
    Ok(s.parse::<u64>().map_or_else(|_| Selector::Name(s.to_string()), Selector::Index))
}

impl GraphArgs {
    /// The `graph` parameter of the engine's commands.
    pub(crate) fn value(&self) -> Option<Value> {
        match (&self.graph, &self.graph_path) {
            (_, Some(path)) => Some(json!(path)),
            (Some(Selector::Index(index)), None) => Some(json!(index)),
            (Some(Selector::Name(name)), None) => Some(json!(name)),
            (None, None) => None,
        }
    }
}

#[derive(Args, Debug)]
#[command(group = ArgGroup::new("selected").required(true).args(["graph", "graph_path"]))]
pub(crate) struct PublishArgs {
    #[arg(value_name = "PROJECT")]
    pub(crate) input: PathBuf,
    #[arg(value_name = "OUT.MCMAT")]
    pub(crate) output: PathBuf,
    #[command(flatten)]
    pub(crate) graph: GraphArgs,
}

#[derive(Args, Debug)]
pub(crate) struct CommandsArgs {
    /// Only commands whose id, label or parameters contain this text
    #[arg(long, value_name = "TEXT")]
    pub(crate) filter: Option<String>,
}

#[derive(Args, Debug)]
pub(crate) struct NodesArgs {
    /// Only nodes whose id, ports or parameters contain this text
    #[arg(long, value_name = "TEXT")]
    pub(crate) filter: Option<String>,
    /// Only this category
    #[arg(long, value_name = "TEXT")]
    pub(crate) category: Option<String>,
}

#[derive(Args, Debug)]
pub(crate) struct RunArgs {
    #[arg(value_name = "INPUT")]
    pub(crate) input: PathBuf,
    /// The command to run (see `commands`)
    #[arg(value_name = "COMMAND-ID")]
    pub(crate) id: String,
    /// The command's parameters as JSON
    #[arg(value_name = "PARAMS-JSON", value_parser = json_value)]
    pub(crate) params: Option<Value>,
    /// Save the project afterwards as .mcraft (default) or .sbs
    #[arg(short = 'o', value_name = "OUT.MCRAFT")]
    pub(crate) output: Option<PathBuf>,
    /// Let -o replace the input
    #[arg(long, requires = "output")]
    pub(crate) in_place: bool,
    #[command(flatten)]
    pub(crate) budget: BudgetArgs,
}

#[derive(Debug, thiserror::Error)]
#[error("not JSON: {0}")]
pub(crate) struct BadJson(serde_json::Error);

fn json_value(s: &str) -> Result<Value, BadJson> {
    serde_json::from_str(s).map_err(BadJson)
}

#[derive(Args, Debug)]
pub(crate) struct BatchArgs {
    #[arg(value_name = "SCRIPT.JSON")]
    pub(crate) script: PathBuf,
    #[command(flatten)]
    pub(crate) budget: BudgetArgs,
}

/// `new`'s template, one the engine makes.
fn template(s: &str) -> Result<String, UnknownTemplate> {
    let known: Vec<&'static str> = materialcraft_engine::samples::STARTERS.iter().map(|card| card.id).collect();
    if materialcraft_engine::samples::starter(s).is_some() { Ok(s.to_string()) } else { Err(UnknownTemplate { name: s.to_string(), known }) }
}

#[derive(Debug, PartialEq, thiserror::Error)]
#[error("`{name}` is not a template (one of {})", known.join(", "))]
pub(crate) struct UnknownTemplate {
    name: String,
    known: Vec<&'static str>,
}

#[derive(Args, Debug)]
pub(crate) struct NewArgs {
    /// A material from graph.templates, or the function and package actions
    #[arg(value_name = "TEMPLATE", value_parser = template)]
    pub(crate) template: String,
    /// Save as .mcraft (default) or .sbs
    #[arg(value_name = "OUT.MCRAFT")]
    pub(crate) output: PathBuf,
    /// Graph size in pixels (1024)
    #[arg(long, value_name = "PX", value_parser = clap::value_parser!(u32).range(1..))]
    pub(crate) size: Option<u32>,
    /// The package and graph name
    #[arg(long, value_name = "NAME")]
    pub(crate) name: Option<String>,
}

/// `<id>=<value>`, from `--set`, `--input` or `--color-space`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Assignment {
    pub(crate) id: String,
    pub(crate) value: String,
}

#[derive(Debug, PartialEq, thiserror::Error)]
#[error("`{0}` is not <identifier>=<value>")]
pub(crate) struct BadAssignment(String);

impl FromStr for Assignment {
    type Err = BadAssignment;

    fn from_str(s: &str) -> Result<Self, BadAssignment> {
        match s.split_once('=') {
            Some((id, value)) if !id.is_empty() => Ok(Assignment { id: id.to_string(), value: value.to_string() }),
            _ => Err(BadAssignment(s.to_string())),
        }
    }
}

/// `--size`: pixels, or WIDTHxHEIGHT.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Size {
    Square(u32),
    Rectangle(u32, u32),
}

#[derive(Debug, PartialEq, thiserror::Error)]
#[error("`{0}` is not pixels or WIDTHxHEIGHT")]
pub(crate) struct BadSize(String);

impl FromStr for Size {
    type Err = BadSize;

    fn from_str(s: &str) -> Result<Self, BadSize> {
        let pixels = |side: &str| side.parse::<u32>().ok().filter(|n| *n > 0).ok_or_else(|| BadSize(s.to_string()));
        match s.split_once('x') {
            Some((width, height)) => Ok(Size::Rectangle(pixels(width)?, pixels(height)?)),
            None => Ok(Size::Square(pixels(s)?)),
        }
    }
}

impl Size {
    pub(crate) fn value(self) -> Value {
        match self {
            Size::Square(side) => json!(side),
            Size::Rectangle(width, height) => json!([width, height]),
        }
    }
}

/// `--size` of `render`: WIDTHxHEIGHT.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Dimensions {
    pub(crate) width: u32,
    pub(crate) height: u32,
}

#[derive(Debug, PartialEq, thiserror::Error)]
#[error("`{0}` is not <W>x<H>")]
pub(crate) struct BadDimensions(String);

impl FromStr for Dimensions {
    type Err = BadDimensions;

    fn from_str(s: &str) -> Result<Self, BadDimensions> {
        match s.parse::<Size>() {
            Ok(Size::Rectangle(width, height)) => Ok(Dimensions { width, height }),
            _ => Err(BadDimensions(s.to_string())),
        }
    }
}

#[derive(Args, Debug)]
pub(crate) struct CookArgs {
    #[arg(value_name = "INPUT")]
    pub(crate) input: PathBuf,
    #[command(flatten)]
    pub(crate) graph: GraphArgs,
    /// Give a graph input a value, `<id>=<value>` (JSON, else a string; repeatable)
    #[arg(long = "set", value_name = "ID=VALUE")]
    pub(crate) set: Vec<Assignment>,
    /// Feed an input an image, `<id>=<image>` (repeatable)
    #[arg(long = "input", value_name = "ID=IMAGE")]
    pub(crate) inputs: Vec<Assignment>,
    /// A named preset of the material
    #[arg(long, value_name = "NAME")]
    pub(crate) preset: Option<String>,
    /// Output size: pixels, or WIDTHxHEIGHT
    #[arg(long, value_name = "PX|WxH")]
    pub(crate) size: Option<Size>,
    /// Cook at full size instead of the preview size
    #[arg(long)]
    pub(crate) full: bool,
    #[command(flatten)]
    pub(crate) budget: BudgetArgs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum Profile {
    Maps,
    Materialx,
}

impl Profile {
    /// The engine's spelling.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Profile::Maps => "maps",
            Profile::Materialx => "materialx",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum NormalFormat {
    Opengl,
    Directx,
}

impl NormalFormat {
    /// The engine's spelling.
    pub(crate) fn name(self) -> &'static str {
        match self {
            NormalFormat::Opengl => "opengl",
            NormalFormat::Directx => "directx",
        }
    }
}

#[derive(Args, Debug)]
#[command(group = ArgGroup::new("destination").required(true).args(["dir", "out"]))]
pub(crate) struct ExportArgs {
    #[arg(value_name = "INPUT")]
    pub(crate) input: PathBuf,
    /// The folder to write into
    #[arg(value_name = "DIR")]
    pub(crate) dir: Option<PathBuf>,
    /// The folder to write into, in place of DIR
    #[arg(long, value_name = "DIR")]
    pub(crate) out: Option<PathBuf>,
    #[command(flatten)]
    pub(crate) graph: GraphArgs,
    /// Give a graph input a value, `<id>=<value>` (repeatable)
    #[arg(long = "set", value_name = "ID=VALUE")]
    pub(crate) set: Vec<Assignment>,
    /// Feed an input an image, `<id>=<image>` (repeatable)
    #[arg(long = "input", value_name = "ID=IMAGE")]
    pub(crate) inputs: Vec<Assignment>,
    /// A named preset of the material
    #[arg(long, value_name = "NAME")]
    pub(crate) preset: Option<String>,
    /// Image format: png, jpg, tga, bmp, webp, exr, hdr or dds (a leading dot and any case are accepted).
    /// DDS uses each output's format and mipmaps.
    #[arg(long, value_name = "EXT", value_parser = export_format, conflicts_with = "profile")]
    pub(crate) format: Option<String>,
    /// Bits per channel. For DDS this applies to outputs whose export format is Default.
    #[arg(long, value_name = "BITS", value_parser = depth)]
    pub(crate) depth: Option<u32>,
    /// Export only this output identifier (repeat for more). Defaults to all connected outputs
    #[arg(long, value_name = "ID", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub(crate) output_id: Vec<String>,
    /// Override one output's encoding with srgb, linear or raw (repeat for other outputs)
    #[arg(long, value_name = "ID=SPACE", value_parser = output_space)]
    pub(crate) color_space: Vec<Assignment>,
    /// Longer side in pixels or WIDTHxHEIGHT. Defaults to the authored dimensions
    #[arg(long, value_name = "PX|WxH")]
    pub(crate) size: Option<Size>,
    /// File name pattern, such as `$(graph)_$(identifier)`
    #[arg(long, value_name = "PATTERN", conflicts_with = "profile")]
    pub(crate) pattern: Option<String>,
    /// A named profile: the maps, or a MaterialX material with its baked textures
    #[arg(long, value_enum)]
    pub(crate) profile: Option<Profile>,
    /// The convention of the input's normal map
    #[arg(long, value_enum, requires = "profile")]
    pub(crate) normal_format: Option<NormalFormat>,
    /// Scales MaterialX displacement (1)
    #[arg(long, value_name = "UNITS", requires = "profile", value_parser = displacement_scale)]
    pub(crate) displacement_scale: Option<f64>,
    #[command(flatten)]
    pub(crate) budget: BudgetArgs,
}

fn output_space(s: &str) -> Result<Assignment, BadOutputSpace> {
    let (id, space) = s.rsplit_once('=').filter(|(id, _)| !id.is_empty()).ok_or(BadOutputSpace)?;
    let space = materialcraft_engine::ColorSpace::from_id(space).ok_or(BadOutputSpace)?;
    Ok(Assignment { id: id.to_owned(), value: space.id().to_owned() })
}

/// `--format`: the engine's image extensions, spelt as its request accepts them (`.PNG` is `png`).
fn export_format(s: &str) -> Result<String, BadFormat> {
    let ext = s.trim_start_matches('.').to_ascii_lowercase();
    if materialcraft_engine::formats::EXPORT_FORMATS.iter().any(|(extension, _)| *extension == ext) { Ok(ext) } else { Err(BadFormat(s.to_string())) }
}

#[derive(Debug, PartialEq, thiserror::Error)]
#[error("`{0}` is not png, jpg, tga, bmp, webp, exr, hdr or dds")]
pub(crate) struct BadFormat(String);

#[derive(Debug, PartialEq, thiserror::Error)]
#[error("`{0}` is not 8, 16 or 32")]
pub(crate) struct BadDepth(String);

fn depth(s: &str) -> Result<u32, BadDepth> {
    s.parse::<u32>().ok().filter(|d| [8, 16, 32].contains(d)).ok_or_else(|| BadDepth(s.to_string()))
}

#[derive(Debug, PartialEq, thiserror::Error)]
#[error("`{0}` is not a displacement scale: zero or more, and finite as f32")]
pub(crate) struct BadDisplacementScale(String);

/// `--displacement-scale`: the engine's test, made on the `f32` it converts to.
fn displacement_scale(s: &str) -> Result<f64, BadDisplacementScale> {
    s.parse::<f64>()
        .ok()
        .filter(|n| {
            let scale = *n as f32;
            scale.is_finite() && scale >= 0.0
        })
        .ok_or_else(|| BadDisplacementScale(s.to_string()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum View {
    #[value(name = "3d")]
    ThreeD,
    #[value(name = "2d")]
    TwoD,
}

impl View {
    pub(crate) fn name(self) -> &'static str {
        match self {
            View::ThreeD => "3d",
            View::TwoD => "2d",
        }
    }
}

#[derive(Args, Debug)]
pub(crate) struct RenderArgs {
    #[arg(value_name = "INPUT")]
    pub(crate) input: PathBuf,
    #[arg(value_name = "OUT.PNG")]
    pub(crate) output: PathBuf,
    /// Image size
    #[arg(long, value_name = "WxH")]
    pub(crate) size: Option<Dimensions>,
    /// A 3D scene, or one node's output
    #[arg(long, value_enum)]
    pub(crate) view: Option<View>,
    /// The 3D scene (rounded_cube, cube, sphere, cylinder, plane, material_ball, ...)
    #[arg(long, value_name = "ID", value_parser = scene)]
    pub(crate) scene: Option<String>,
    /// 2D: the node whose output to show
    #[arg(long, value_name = "ID")]
    pub(crate) node: Option<u64>,
    /// Camera yaw in degrees
    #[arg(long, value_name = "DEG", allow_negative_numbers = true, value_parser = finite32)]
    pub(crate) yaw: Option<f32>,
    /// Camera pitch in degrees
    #[arg(long, value_name = "DEG", allow_negative_numbers = true, value_parser = finite32)]
    pub(crate) pitch: Option<f32>,
    #[command(flatten)]
    pub(crate) graph: GraphArgs,
    /// Give a graph input a value, `<id>=<value>` (repeatable)
    #[arg(long = "set", value_name = "ID=VALUE")]
    pub(crate) set: Vec<Assignment>,
    /// Cook at full size instead of the preview size
    #[arg(long)]
    pub(crate) full: bool,
    /// 3D: how often the UVs repeat
    #[arg(long, value_name = "N", value_parser = finite32)]
    pub(crate) tiling: Option<f32>,
    /// 3D: a beauty render with a finer mesh, ambient occlusion and a key light
    #[arg(long)]
    pub(crate) hq: bool,
    /// 3D: displacement depth in scene radii (0.04)
    #[arg(long, value_name = "RADII", value_parser = finite32)]
    pub(crate) displacement: Option<f32>,
    #[command(flatten)]
    pub(crate) budget: BudgetArgs,
}

#[derive(Debug, PartialEq, thiserror::Error)]
#[error("`{0}` is not a finite number")]
pub(crate) struct NotFinite32(String);

fn finite32(s: &str) -> Result<f32, NotFinite32> {
    s.parse::<f32>().ok().filter(|n| n.is_finite()).ok_or_else(|| NotFinite32(s.to_string()))
}

#[derive(Debug, PartialEq, thiserror::Error)]
#[error("`{name}` is not a scene (one of {})", known.join(", "))]
pub(crate) struct UnknownScene {
    name: String,
    known: Vec<&'static str>,
}

fn scene(s: &str) -> Result<String, UnknownScene> {
    let known: Vec<&'static str> = materialcraft_engine::view_cmds::SCENES.iter().map(|(id, _)| *id).collect();
    if known.contains(&s) { Ok(s.to_string()) } else { Err(UnknownScene { name: s.to_string(), known }) }
}

/// The folders a server may read from and write to; with neither, it has no file access.
#[derive(Args, Debug, Default)]
pub(crate) struct RootArgs {
    /// Serve file access below this folder (alias --automation-read-root)
    #[arg(long, alias = "automation-read-root", value_name = "DIR")]
    pub(crate) read_root: Option<PathBuf>,
    /// Allow writes below this folder (alias --automation-write-root)
    #[arg(long, alias = "automation-write-root", value_name = "DIR")]
    pub(crate) write_root: Option<PathBuf>,
}

#[derive(Args, Debug)]
pub(crate) struct McpArgs {
    /// Drive an app started with `materialcraft --control <PORT>`. Deprecated: goes away in the next release
    #[arg(long, value_name = "PORT", conflicts_with_all = ["headless", "when_closed"])]
    pub(crate) bridge: Option<u16>,
    /// With --bridge: the app's control token (else MATERIALCRAFT_CONTROL_TOKEN, else the file the app wrote)
    #[arg(long, value_name = "TOKEN", requires = "bridge")]
    pub(crate) token: Option<String>,
    /// A session without a window, with file access only below the roots
    #[arg(long, conflicts_with = "when_closed")]
    pub(crate) headless: bool,
    /// While MaterialCraft is closed: launch, headless or error (else the choice in its preferences)
    #[arg(long, value_name = "CHOICE", value_parser = when_closed)]
    pub(crate) when_closed: Option<String>,
    #[command(flatten)]
    pub(crate) roots: RootArgs,
}

/// `--when-closed`: one of the three choices, kept as the text the engine's parser reads.
fn when_closed(s: &str) -> Result<String, BadWhenClosed> {
    if WhenAppClosed::parse(s).is_some() { Ok(s.to_string()) } else { Err(BadWhenClosed(s.to_string())) }
}

#[derive(Debug, PartialEq, thiserror::Error)]
#[error("`{0}` is not launch, headless or error")]
pub(crate) struct BadWhenClosed(String);

#[derive(Args, Debug)]
pub(crate) struct ServeArgs {
    /// Listen on 127.0.0.1:<PORT> with a token (0 picks one), instead of stdio
    #[arg(long, value_name = "PORT")]
    pub(crate) port: Option<u16>,
    #[command(flatten)]
    pub(crate) roots: RootArgs,
}

/// A mistake in the command line that clap can't see by itself.
#[derive(Debug, PartialEq, thiserror::Error)]
pub(crate) enum UsageError {
    #[error("{output} {} is the {input}, which it would replace: choose another file{}", path.display(), if *in_place_helps { ", or pass --in-place" } else { "" })]
    WouldReplace { output: &'static str, input: &'static str, path: PathBuf, in_place_helps: bool },
    #[error("--in-place is for an -o that is the INPUT, and this is another file")]
    InPlaceNotUsed,
    #[error("{flag} is for a headless server, and --bridge connects to an app")]
    RootsWithBridge { flag: &'static str },
    #[error("headless MCP requires both --automation-read-root and --automation-write-root")]
    HeadlessRootsMissing,
    #[error("--displacement-scale scales MaterialX displacement: pass --profile materialx with it")]
    DisplacementNeedsMaterialx,
    #[error("--color-space names `{0}`, which was not selected with --output-id")]
    UnselectedOutput(String),
    #[error("--color-space was given more than once for `{0}`")]
    DuplicateOutputSpace(String),
    #[error("--node is for the 2D view: pass --view 2d")]
    NodeNeedsTwoD,
    #[error("{flag} is for the 3D view, and --view 2d renders one node's output")]
    ThreeDFlag { flag: &'static str },
    #[error("MATERIALCRAFT_CONTROL_TOKEN is not a control token of 16 to 1024 printable ASCII characters: fix the variable or pass --token")]
    EnvironmentToken,
    #[error("MATERIALCRAFT_FXMAP_BUDGET is not a whole number from 1 to {}: fix the variable or pass --fx-map-budget", PatternBudget::MAX)]
    EnvironmentBudget,
    /// `--full` cooks a graph at full size; a material (a `.mcmat`, or `--size`, `--input`, `--preset`) cooks at its own size
    #[error("--full applies to a graph cook: a material cooks at --size, or at its published size")]
    FullNeedsGraph,
}

impl UsageError {
    /// The clap error, printed with the usage and exited with 2 like clap's own.
    pub(crate) fn into_clap(self, subcommand: &str) -> clap::Error {
        let mut command = crate::command();

        // Build the command so subcommand usage includes the program name
        command.build();
        let mut command = command.find_subcommand_mut(subcommand).map_or_else(crate::command, std::mem::take);
        command.error(ErrorKind::ArgumentConflict, self.to_string())
    }
}

/// Whether two paths name the same existing file, through links and `.` and `..`.
fn same_file(a: &Path, b: &Path) -> bool {
    matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

fn would_replace(output: &'static str, input: &'static str, to: &Path, from: &Path, in_place_helps: bool) -> Result<(), UsageError> {
    if same_file(to, from) { Err(UsageError::WouldReplace { output, input, path: to.to_owned(), in_place_helps }) } else { Ok(()) }
}

/// The file `rule` makes of `path`, as the engine writes it: `package_path` adds `.mcraft` (or keeps
/// `.sbs`/`.mcraft`), a publish adds `.mcmat`. A path that isn't Unicode is left as given.
fn destination(path: &Path, rule: fn(&str) -> String) -> PathBuf {
    path.to_str().map_or_else(|| path.to_owned(), |text| PathBuf::from(rule(text)))
}

/// `publish` writes `<OUT>.mcmat` unless it already ends in `.mcmat` (`Headless::export_material`).
fn published_path(text: &str) -> String {
    if text.to_ascii_lowercase().ends_with(".mcmat") { text.to_string() } else { format!("{text}.mcmat") }
}

/// `render`'s flags follow its view, the 3D one by default: `--node` is the 2D view's, and the
/// scene, camera and mesh options are the 3D view's.
fn render_view(a: &RenderArgs) -> Result<(), UsageError> {
    if a.view != Some(View::TwoD) {
        return if a.node.is_some() { Err(UsageError::NodeNeedsTwoD) } else { Ok(()) };
    }

    let three_d = [
        ("--scene", a.scene.is_some()),
        ("--yaw", a.yaw.is_some()),
        ("--pitch", a.pitch.is_some()),
        ("--tiling", a.tiling.is_some()),
        ("--hq", a.hq),
        ("--displacement", a.displacement.is_some()),
    ];

    match three_d.iter().find(|(_, given)| *given) {
        Some(&(flag, _)) => Err(UsageError::ThreeDFlag { flag }),
        None => Ok(()),
    }
}

/// `--bridge` reads `MATERIALCRAFT_CONTROL_TOKEN` when `--token` is not given, and refuses a value
/// that is not a token before any server setup. The message names the variable, never its value.
fn environment_token(token: Option<&str>) -> Result<(), UsageError> {
    if token.is_some_and(|t| !t.trim().is_empty()) {
        return Ok(());
    }

    match std::env::var(TOKEN_ENV) {
        Ok(value) if !value.trim().is_empty() && validate_token(value.trim()).is_err() => Err(UsageError::EnvironmentToken),
        _ => Ok(()),
    }
}

/// Whether a path names a `.mcmat` material, which `cook` and `info` read as a published material.
pub(crate) fn published(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("mcmat"))
}

impl Command {
    /// The checks clap can't express: what would replace what, and flags the mode doesn't use.
    fn check(&self) -> Result<(), (&'static str, UsageError)> {
        let budget = match self {
            Command::Run(a) => Some(("run", &a.budget)),
            Command::Batch(a) => Some(("batch", &a.budget)),
            Command::Cook(a) => Some(("cook", &a.budget)),
            Command::Export(a) => Some(("export", &a.budget)),
            Command::Render(a) => Some(("render", &a.budget)),
            _ => None,
        };
        if let Some((name, budget)) = budget {
            budget.resolve().map_err(|e| (name, e))?;
        }

        match self {
            // Reject `--full` before opening a material that can cook only at its own size
            Command::Cook(a) if a.full && (published(&a.input) || a.size.is_some() || !a.inputs.is_empty() || a.preset.is_some()) => {
                Err(("cook", UsageError::FullNeedsGraph))
            }
            Command::Run(a) => match (&a.output, a.in_place) {
                (Some(out), false) => {
                    would_replace("-o", "<INPUT>", &destination(out, materialcraft_engine::file_cmds::package_path), &a.input, true).map_err(|e| ("run", e))
                }
                (Some(out), true) if !same_file(&destination(out, materialcraft_engine::file_cmds::package_path), &a.input) => {
                    Err(("run", UsageError::InPlaceNotUsed))
                }
                _ => Ok(()),
            },

            // Compare the actual output path after the engine adds the material extension
            Command::Publish(a) => {
                would_replace("<OUT.MCMAT>", "<PROJECT>", &destination(&a.output, published_path), &a.input, false).map_err(|e| ("publish", e))
            }
            Command::Export(a) if a.displacement_scale.is_some() && a.profile != Some(Profile::Materialx) => {
                Err(("export", UsageError::DisplacementNeedsMaterialx))
            }
            Command::Export(a) => {
                let mut seen = std::collections::BTreeSet::new();
                for entry in &a.color_space {
                    if !a.output_id.is_empty() && !a.output_id.contains(&entry.id) {
                        return Err(("export", UsageError::UnselectedOutput(entry.id.clone())));
                    }

                    if !seen.insert(&entry.id) {
                        return Err(("export", UsageError::DuplicateOutputSpace(entry.id.clone())));
                    }
                }

                Ok(())
            }
            Command::Render(a) => would_replace("<OUT.PNG>", "<INPUT>", &a.output, &a.input, false).and_then(|()| render_view(a)).map_err(|e| ("render", e)),
            Command::Mcp(a) if a.bridge.is_some() => match (&a.roots.read_root, &a.roots.write_root) {
                (Some(_), _) => Err(("mcp", UsageError::RootsWithBridge { flag: "--read-root" })),
                (_, Some(_)) => Err(("mcp", UsageError::RootsWithBridge { flag: "--write-root" })),
                _ => environment_token(a.token.as_deref()).map_err(|e| ("mcp", e)),
            },

            // Require both roots before starting a headless server
            Command::Mcp(a) if a.headless && (a.roots.read_root.is_none() || a.roots.write_root.is_none()) => Err(("mcp", UsageError::HeadlessRootsMissing)),
            _ => Ok(()),
        }
    }
}

/// Parses the arguments (without the program name). Help and the version come back as errors too,
/// which print to stdout and exit 0.
pub(crate) fn parse(args: &[OsString]) -> Result<Cli, clap::Error> {
    let matches = crate::command().try_get_matches_from(std::iter::once(OsString::from("materialcraft-cli")).chain(args.iter().cloned()))?;
    let cli = Cli::from_arg_matches(&matches)?;
    cli.command.check().map_err(|(sub, e)| e.into_clap(sub))?;
    Ok(cli)
}

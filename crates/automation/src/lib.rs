#![forbid(unsafe_code)]
// Proving a session `Send` walks the relief's wgpu buffers beyond the default recursion limit
#![recursion_limit = "256"]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! MaterialCraft automation: the headless session ([`Headless`]), the MCP server
//! ([`MaterialCraftMcp`]), the JSON-lines server ([`rpc`]) and the client of the app's control
//! channel ([`BridgeClient`]). [`agents`] and [`live`]: agents in the open window through the
//! ArtCraft Launcher's switch; plain `materialcraft-cli mcp` finds the window by itself.

pub mod agents;
pub mod bridge;
pub mod budgets;
pub mod headless;
pub mod live;
pub mod rpc;
pub mod security;
pub mod server;
pub mod workspace;

pub use bridge::BridgeClient;
mod filesystem;
mod render_options;
mod rendered;
pub use filesystem::Filesystem;
pub use headless::Headless;
pub use render_options::RenderOptions;
pub use rendered::Rendered;
pub use server::{Backend, MaterialCraftMcp};
pub use workspace::AuthorizedWorkspace;

mod automation_error;
pub use automation_error::AutomationError;
pub(crate) use automation_error::bad;

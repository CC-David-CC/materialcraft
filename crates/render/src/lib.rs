//! # materialcraft-render
//!
//! The 3D view, L3: a CPU path from the material's maps to a shaded image of a built-in scene
//! (rounded cube, sphere, plane, …) under a procedural HDR environment. It needs no GPU, so the
//! desktop app, the CLI, the MCP server and the browser render the same pixels.
#![recursion_limit = "256"]
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod ibl;
pub mod preview;

mod displacement;
mod light;
mod look;
mod relief;
mod view_settings;
pub use displacement::Displacement;
pub use light::Light;
pub use look::Look;
pub use relief::Relief;
pub use view_settings::{raised, relief_of, relief_triangles, uv_repeats};

pub use preview::{Lighting, Maps, Scene, Settings, VIEW_TRIANGLES, builtin_mesh, camera, pan, render, render_cancellable};

#[cfg(not(target_arch = "wasm32"))]
mod compute;

/// Lazily initialized cook acceleration for native sessions. Web cooks run synchronously on the CPU.
pub fn blur_executor() -> Option<std::sync::Arc<dyn materialcraft_nodes::atomic::BlurExecutor>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        compute::executor()
    }
    #[cfg(target_arch = "wasm32")]
    {
        None
    }
}

//! # materialcraft-render
//!
//! Material maps to a shaded scene under a procedural HDR environment. Native windows can keep
//! cooked maps and the displayed frame on the GPU. The CPU renderer also serves CLI, automation
//! without a window, browser and viewport options requiring its additional ray passes.
#![recursion_limit = "256"]
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod ibl;
pub mod preview;

mod displacement;
mod light;
mod look;
mod mesh_materials;
mod relief;
mod relief_mesh;
mod view_settings;
pub use displacement::Displacement;
pub use light::Light;
pub use look::Look;
pub use mesh_materials::{MATERIAL_GROUPS, MeshMaterials};
pub use relief::Relief;
#[cfg(not(target_arch = "wasm32"))]
pub use view_settings::raised_height_on_device;
pub use view_settings::{RELIEF_HEIGHT_SIDE, raised, raised_height, relief_of, relief_triangles, uv_repeats};

pub use preview::{
    Ground, Lighting, MAX_RELIEF_TRIANGLES, Maps, PathPass, Scene, Settings, VIEW_TRIANGLES, builtin_mesh, camera, pan, render, render_cancellable,
};

#[cfg(not(target_arch = "wasm32"))]
mod compute;
#[cfg(not(target_arch = "wasm32"))]
pub mod gpu_viewport;
#[cfg(not(target_arch = "wasm32"))]
mod gpu_wait;
#[cfg(not(target_arch = "wasm32"))]
pub mod image_display;
#[cfg(windows)]
mod windows_gpu;
#[cfg(not(any(windows, target_arch = "wasm32")))]
pub(crate) use craft_gpu_device::native_instance as native_gpu_instance;
#[cfg(windows)]
pub use windows_gpu::configure_windows_dxc;
#[cfg(windows)]
pub(crate) use windows_gpu::native_gpu_instance;

// A headless EGL context can conflict with another render test on a parallel test thread.
// Only tests that open a native adapter take this lock; CPU tests still run in parallel.
#[cfg(all(test, not(target_arch = "wasm32")))]
static NATIVE_ADAPTER_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(all(feature = "test-support", not(target_arch = "wasm32")))]
pub use compute::material_device::resident_test_plane;
#[cfg(not(target_arch = "wasm32"))]
pub use compute::{configure_material_device, presentation_executor};
#[cfg(not(target_arch = "wasm32"))]
pub use craft_gpu_device::DeviceHealth;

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

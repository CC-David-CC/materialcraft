use materialcraft_geom::view::View3d;
use serde::{Deserialize, Serialize};

/// The file extension of a saved 3D view state
pub const VIEW_STATE_EXTENSION: &str = "mcview";

/// A saved state of the 3D view: its scene, camera, lights, environment, display and material settings
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct View3dStateFile<T = View3d> {
    /// Always [`View3dStateFile::FORMAT`]: what tells this file from other JSON
    pub(crate) format: String,
    pub(crate) version: u32,
    #[serde(default, rename = "meshSha256", skip_serializing_if = "Option::is_none")]
    pub(crate) mesh_sha256: Option<String>,
    pub(crate) view: T,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
impl View3dStateFile {
    pub(crate) const FORMAT: &'static str = "materialcraft-3d-view";
    pub(crate) const VERSION: u32 = 2;
    /// The most a state file may hold: far more than any view, small enough to read at once
    pub(crate) const MAX_BYTES: u64 = 1 << 20;

    /// Serialize a borrowed view so even the budget check counts escaping and indentation.
    pub(crate) fn write(view: &View3d, mesh_sha256: Option<&str>, output: impl std::io::Write) -> Result<(), String> {
        let mesh_sha256 = mesh_sha256.filter(|_| view.scene == "custom").map(String::from);
        let state = View3dStateFile { format: Self::FORMAT.into(), version: Self::VERSION, mesh_sha256, view };
        let writer = super::view3d_state_writer::View3dStateWriter::new(output);

        serde_json::to_writer_pretty(writer, &state).map_err(|error| error.to_string())
    }

    /// The state in `text`, or why it is not one this version reads
    pub(crate) fn parse(text: &str) -> std::result::Result<View3dStateFile, String> {
        let state: View3dStateFile = serde_json::from_str(text).map_err(|error| format!("not a 3D view state: {error}"))?;

        if state.format != View3dStateFile::FORMAT {
            return Err("not a 3D view state".into());
        }

        if state.version > View3dStateFile::VERSION {
            return Err(format!("saved by a newer version (state version {})", state.version));
        }

        Ok(state)
    }
}

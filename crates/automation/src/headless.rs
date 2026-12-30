//! The headless backend: a [`Session`] plus file I/O and windowless renders. Synchronous and UI-free; the MCP server, the RPC server and the CLI all drive it

use std::fs::OpenOptions;
use std::io::Read;
use std::path::Path;

use materialcraft_engine::core::NodeId;
use materialcraft_engine::formats::material::MATERIAL_EXT;
use materialcraft_engine::{Session, commands, file_cmds, inspect, material_cmds};
use materialcraft_render::{Lighting, Maps, Scene, Settings};
use serde_json::{Value, json};

use crate::budgets::{HQ_TRIANGLES, MAX_LOCAL_RENDER_SIDE, MAX_PNG_SIDE, check_png, encode_png};
use crate::workspace::{MAX_READ_BYTES, authorize_command};
use crate::{AuthorizedWorkspace, AutomationError, bad};
pub use crate::{Filesystem, RenderOptions, Rendered};

const MAX_EXPORTED_MATERIAL_BYTES: u64 = 256 << 20;

pub struct Headless {
    pub session: Session,
    fs: Filesystem,
    scene: Option<(String, Scene)>,
    light: Option<Lighting>,
}

/// Read a file under `fs`'s access rules
fn read_file(fs: &Filesystem, path: &str) -> Result<Vec<u8>, AutomationError> {
    match fs {
        Filesystem::Denied => Err(bad("file access is not granted: start the server with --read-root <dir>")),
        Filesystem::TrustedLocal => read_trusted(path),
        Filesystem::Workspace(w) => w.read(path),
    }
}

/// Read a local file under the same bound as capability workspaces: trusted access widens where a
/// path may point, not how much memory one read may take.
fn read_trusted(path: &str) -> Result<Vec<u8>, AutomationError> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        // Reject named pipes without waiting for a writer, even if the path changes during open
        options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
    }
    let file = options.open(path).map_err(|error| AutomationError::Io(format!("cannot read {path}: {error}")))?;
    let metadata = file.metadata().map_err(|e| AutomationError::Io(format!("cannot read {path}: {e}")))?;
    if !metadata.is_file() {
        return Err(bad(format!("not a regular file: `{path}`")));
    }

    if metadata.len() > MAX_READ_BYTES {
        return Err(bad(format!("file too large: `{path}` is {} bytes (limit {MAX_READ_BYTES})", metadata.len())));
    }

    let mut bytes = Vec::new();
    file.take(MAX_READ_BYTES + 1).read_to_end(&mut bytes).map_err(|e| AutomationError::Io(format!("cannot read {path}: {e}")))?;
    if bytes.len() as u64 > MAX_READ_BYTES {
        return Err(bad(format!("file too large: `{path}` exceeds the {MAX_READ_BYTES}-byte limit")));
    }

    Ok(bytes)
}

fn publish_selected_document(file: materialcraft_engine::formats::StagedFile, textures: &[String]) -> Result<(), AutomationError> {
    // Preserve content-addressed textures that a competing document may reference
    file.publish_new().map_err(|error| AutomationError::Io(format!("{error}. Textures already published by this export: {}", json!(textures))))
}

impl Headless {
    pub fn new(mut session: Session, fs: Filesystem) -> Headless {
        session.install_blur_factory(materialcraft_render::blur_executor);
        Headless { session, fs, scene: None, light: None }
    }

    /// The open window's `session` for one agent request, with file access only below the agent
    /// folders in `workspace`; [`Self::into_session`] hands it back.
    pub fn confined(session: Session, workspace: AuthorizedWorkspace) -> Headless {
        Headless::new(session, Filesystem::Workspace(workspace))
    }

    /// The session, for the window to keep after [`Self::confined`].
    pub fn into_session(self) -> Session {
        self.session
    }

    /// The session a fresh server starts with: the atomic sample
    pub fn default_session() -> Session {
        materialcraft_engine::sample_session()
    }

    fn trusted(&self) -> bool {
        matches!(self.fs, Filesystem::TrustedLocal)
    }

    fn read(&self, path: &str) -> Result<Vec<u8>, AutomationError> {
        read_file(&self.fs, path)
    }

    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), AutomationError> {
        match &self.fs {
            Filesystem::Denied => Err(bad("file access is not granted: start the server with --write-root <dir>")),
            Filesystem::TrustedLocal => materialcraft_engine::formats::write_atomic(Path::new(path), bytes).map_err(|e| AutomationError::Io(e.to_string())),
            Filesystem::Workspace(w) => w.write(path, bytes),
        }
    }

    fn check_write(&self, path: &str) -> Result<(), AutomationError> {
        match &self.fs {
            Filesystem::Denied => Err(bad("file access is not granted: start the server with --write-root <dir>")),
            Filesystem::Workspace(workspace) => workspace.check_write(path),
            Filesystem::TrustedLocal => Ok(()),
        }
    }

    fn create_dir_all(&self, dir: &str) -> Result<(), AutomationError> {
        match &self.fs {
            _ if dir == "." => Ok(()),
            Filesystem::Denied => Err(bad("file access is not granted: start the server with --write-root <dir>")),
            Filesystem::TrustedLocal => std::fs::create_dir_all(dir).map_err(|e| AutomationError::Io(format!("cannot create {dir}: {e}"))),
            Filesystem::Workspace(w) => w.create_dir_all(dir),
        }
    }

    pub fn inspect(&mut self) -> Value {
        self.session.cook_if_dirty();
        inspect::session(&self.session, None)
    }

    pub fn command_list(&self, filter: Option<&str>) -> Value {
        commands::list(&self.session, filter)
    }

    /// Run an engine command. Untrusted callers can't reach host paths through it
    pub fn command_run(&mut self, id: &str, params: Value) -> Result<Value, AutomationError> {
        if id == "material.cook" {
            return Ok(materialcraft_engine::material_bake::cook(&self.session, &params, |path| {
                self.read(path).map_err(|e| materialcraft_engine::EngineError::Other(e.to_string()))
            })?);
        }

        if id == "file.exportPsd" && !self.trusted() {
            return self.export_layered_psd(&params);
        }

        if !self.trusted() {
            authorize_command(id, &params)?;
        }

        Ok(materialcraft_engine::commands::execute_request(&mut self.session, id, &params)?)
    }

    /// Run `[{id, params?}]` in order, stopping at the first error (reported with its index)
    pub fn batch(&mut self, steps: &[Value]) -> Value {
        let mut results = Vec::new();
        for (i, step) in steps.iter().enumerate() {
            let id = step.get("id").and_then(Value::as_str).unwrap_or_default();
            match self.command_run(id, step.get("params").cloned().unwrap_or(Value::Null)) {
                Ok(v) => results.push(v),
                Err(e) => return batch_reply(results, Some((i, id, e.to_string()))),
            }
        }
        batch_reply(results, None)
    }

    /// Open an `.sbs` or `.mcraft` package (or a `.mcmat` material's source), using the granted file access
    pub fn open(&mut self, path: &str) -> Result<Value, AutomationError> {
        self.load(path)?;
        Ok(self.inspect())
    }

    /// Open the document without generating preview images when a caller only needs its interface.
    pub fn load(&mut self, path: &str) -> Result<(), AutomationError> {
        let bytes = self.read(path)?;

        // A session supplied by a caller may have only a relative identity
        let document = self.session.open_packages().into_iter().find(|entry| self.session.file_identity(entry.0) == Some(path)).map(|entry| entry.0);
        if let Some(document) = document {
            self.session.activate_document(document)?;
            return Ok(());
        }

        match &self.fs {
            Filesystem::TrustedLocal => file_cmds::open_bytes_linked(&mut self.session, &bytes, Some(path.into()), &file_cmds::linked_files(path))?,
            Filesystem::Workspace(workspace) => {
                let document = workspace.document_path(path)?;
                file_cmds::open_bytes_scoped(&mut self.session, &bytes, &document.to_string_lossy(), &|file| workspace.read_dependency(file))?;
            }
            Filesystem::Denied => return Err(bad("file access is not granted")),
        }

        // The engine matched the resolved file, but callers still see their original name
        if let Some(resolved) = self.session.file_identity(self.session.document_id).map(str::to_owned) {
            self.session.set_file_path(path.to_owned(), resolved);
        }

        Ok(())
    }

    /// Save a MaterialCraft archive or SBS with adjacent resources.
    pub fn save(&mut self, path: Option<&str>) -> Result<Value, AutomationError> {
        let path = match path {
            Some(p) => file_cmds::package_path(p),
            None => self.session.path.clone().ok_or_else(|| bad("the package has no file yet (new, or opened from another program): give a `path`"))?,
        };

        let (destination, workspace_write) = match &self.fs {
            Filesystem::Workspace(workspace) => {
                let (destination, writer, save_path) = workspace.save_destination(&path)?;

                // Remove the workspace root's dot component without another host path lookup
                let destination: std::path::PathBuf = destination.components().collect();
                file_cmds::check_save_owner(&self.session, |open| open == path || Path::new(open) == destination)?;
                (destination.to_string_lossy().into_owned(), Some((writer, save_path)))
            }
            Filesystem::TrustedLocal => (file_cmds::checked_local_save_path(&self.session, &path)?, None),
            Filesystem::Denied => return Err(bad("file access is not granted")),
        };

        file_cmds::check_save_path(&destination)?;
        let (mut files, dependency_paths) = file_cmds::save_files_with_dependency_paths_at(&self.session, &destination)?;
        let archive = file_cmds::is_mcraft(&path);
        let bytes = match &workspace_write {
            None if archive => files.write_archive(Path::new(&path)).map_err(|error| bad(error.to_string()))?,
            None => {
                materialcraft_engine::formats::project::write_files(Path::new(&path), &files).map_err(|error| bad(error.to_string()))?;
                files.xml().map_err(|error| bad(error.to_string()))?.len()
            }
            Some((writer, save_path)) => {
                // The root is published last, after any private packages migrated from an older archive
                let parent = save_path.rsplit_once('/').map_or(String::new(), |(parent, _)| format!("{parent}/"));
                let resources = if archive { &files.sidecars } else { &files.files };
                for name in resources.keys().filter(|name| *name != &files.entry) {
                    writer.check_write(&format!("{parent}{name}"))?;
                }
                if !archive || !resources.is_empty() {
                    writer.create_dir_all(&format!("{parent}resources"))?;
                }
                for (name, bytes) in resources {
                    if name == &files.entry {
                        continue;
                    }

                    let target = format!("{parent}{name}");
                    if let Some((directory, _)) = target.rsplit_once('/') {
                        writer.create_dir_all(directory)?;
                    }
                    writer.write_resource(&target, bytes.as_slice())?;
                }
                files.sidecars.clear();
                let zip;
                let data = if archive {
                    zip = files.zip().map_err(|error| bad(error.to_string()))?;
                    zip.as_slice()
                } else {
                    files.xml().map_err(|error| bad(error.to_string()))?
                };
                writer.write(save_path, data)?;
                data.len()
            }
        };
        drop(files);

        // The workspace has already resolved and authorized its destination
        let local = if self.trusted() { std::fs::canonicalize(&destination).ok() } else { None };
        let saved = local.as_deref().and_then(Path::to_str).unwrap_or(&destination);

        // Report compatibility warnings while the bundled sources still have their original keys
        let reply = file_cmds::save_result(&mut self.session, &path, bytes);

        // Refresh links at the resolved identity before restoring the caller's path
        if let Filesystem::Workspace(workspace) = &self.fs {
            self.session.adopt_saved_path(saved, Some(&|file| workspace.read_dependency(file)));
        } else {
            self.session.adopt_saved_path(saved, None);
        }
        self.session.record_saved_sbs(saved, dependency_paths);
        self.session.set_file_path(path, saved.to_owned());
        self.session.mark_saved();
        Ok(reply)
    }

    /// Embed an image file as a bitmap resource
    pub fn import_bitmap(&mut self, path: &str, name: Option<&str>) -> Result<Value, AutomationError> {
        let bytes = self.read(path)?;
        let file = Path::new(path).file_name().and_then(|f| f.to_str()).unwrap_or("bitmap.png").to_string();
        let name = file_cmds::add_resource(&mut self.session, &file, bytes, name)?;
        Ok(json!({"name": name}))
    }

    /// Export every output of a graph into folder `dir`
    pub fn export(&mut self, p: &Value) -> Result<Value, AutomationError> {
        let dir = p.get("dir").and_then(Value::as_str).ok_or_else(|| bad("`dir` is required"))?;
        enum Staged<'a> {
            Local(materialcraft_engine::formats::StagedFile),
            Workspace(crate::workspace::StagedWrite<'a>),
        }
        let mut staged = Vec::new();
        let mut stage = |file: materialcraft_engine::Exported| -> Result<(), AutomationError> {
            if staged.is_empty() {
                self.create_dir_all(dir)?;
            }
            let selected = materialcraft_engine::material_bake::selected_materialx_document(p, &file.file);
            let path = if dir == "." { file.file } else { format!("{}/{}", dir.trim_end_matches('/'), file.file) };
            let output = match &self.fs {
                Filesystem::Denied => return Err(bad("file access is not granted: start the server with --write-root <dir>")),
                Filesystem::TrustedLocal => Staged::Local(
                    materialcraft_engine::formats::StagedFile::write(Path::new(&path), &file.bytes).map_err(|e| AutomationError::Io(e.to_string()))?,
                ),
                Filesystem::Workspace(workspace) => Staged::Workspace(workspace.stage(&path, &file.bytes)?),
            };
            if selected {
                match &output {
                    Staged::Local(file) => file.check_new().map_err(materialcraft_engine::EngineError::from)?,
                    Staged::Workspace(file) => file.check_new()?,
                }
            }
            staged.push((path, output, selected));
            Ok(())
        };

        // Stop the encoder immediately while preserving the caller's original filesystem error
        let mut file_error = None;
        let report = materialcraft_engine::material_bake::export_to(
            &self.session,
            p,
            |path| self.read(path).map_err(|e| materialcraft_engine::EngineError::Other(e.to_string())),
            &mut |file| {
                stage(file).map_err(|error| {
                    let message = error.to_string();
                    file_error = Some(error);
                    materialcraft_engine::EngineError::Other(message)
                })
            },
        );
        if let Some(error) = file_error {
            return Err(error);
        }

        let mut report = report?;
        let mut written = Vec::new();
        for (path, output, selected) in staged {
            match output {
                Staged::Workspace(file) if selected => {
                    file.publish_new()
                        .map_err(|error| AutomationError::Io(format!("{error}. Textures already published by this export: {}", json!(written))))?;
                }
                Staged::Local(file) if selected => {
                    publish_selected_document(file, &written)?;
                }
                Staged::Local(file) => file.publish(true).map_err(|e| AutomationError::Io(e.to_string()))?,
                Staged::Workspace(file) => file.publish()?,
            }
            written.push(path);
        }
        report["files"] = json!(written);
        Ok(report)
    }

    /// Export a portable material below the granted write root
    pub fn export_material(&mut self, p: &Value) -> Result<Value, AutomationError> {
        let path = p.get("path").and_then(Value::as_str).ok_or_else(|| bad("`path` is required"))?;
        let path = if path.to_ascii_lowercase().ends_with(&format!(".{MATERIAL_EXT}")) { path.to_string() } else { format!("{path}.{MATERIAL_EXT}") };
        self.check_write(&path)?;

        let gi = material_cmds::publish_graph(&self.session, p)?;
        let bytes = if self.trusted() {
            material_cmds::material_bytes(&self.session, gi)?
        } else {
            material_cmds::material_bytes_with_resource_limit(&self.session, gi, MAX_EXPORTED_MATERIAL_BYTES)?
        };

        if bytes.len() as u64 > MAX_EXPORTED_MATERIAL_BYTES {
            return Err(bad(format!("the material is {} bytes (limit {MAX_EXPORTED_MATERIAL_BYTES}); reduce source asset sizes", bytes.len())));
        }

        self.write(&path, &bytes)?;
        Ok(json!({"path": path, "bytes": bytes.len()}))
    }

    fn export_layered_psd(&mut self, parameters: &Value) -> Result<Value, AutomationError> {
        let path = parameters.get("path").and_then(Value::as_str).ok_or_else(|| bad("`path` is required"))?;
        self.check_write(path)?;

        let (bytes, count) = materialcraft_engine::layered_psd_commands::encode_session_layers(&self.session, parameters)?;
        self.write(path, &bytes)?;

        self.session.log(format!("Exported a layered PSD with {count} layer(s) to {path}"));
        Ok(json!({"path": path, "layers": count}))
    }

    /// Render the assigned material or a node output as PNG
    pub fn render_png(&mut self, o: &RenderOptions) -> Result<Rendered, AutomationError> {
        let max = if self.trusted() { MAX_LOCAL_RENDER_SIDE } else { MAX_PNG_SIDE };
        self.session.cook_if_dirty();
        let out = match o.view.as_deref().unwrap_or("3d") {
            "2d" => self.render_2d(o, max),
            "3d" => Ok(self.render_3d(o, max)),
            other => Err(bad(format!("unknown view `{other}` (3d or 2d)"))),
        };

        let (w, h, rgba) = out?;
        let png = encode_png(w, h, rgba)?;
        check_png(png.len())?;
        Ok(Rendered { width: w, height: h, png })
    }

    fn render_2d(&mut self, options: &RenderOptions, maximum_side: u32) -> Result<(u32, u32, Vec<u8>), AutomationError> {
        let image = match options.node {
            Some(n) => self.session.cooked.image(NodeId(n), options.port.unwrap_or(0)).ok_or_else(|| bad(format!("node {n} has no cooked output")))?,
            None => self.session.view2d_image().map(|(_, i)| i).ok_or_else(|| bad("nothing to show: the graph has no outputs; pass `node`"))?,
        };

        let (w, h) = (options.width.unwrap_or(image.width()).clamp(16, maximum_side), options.height.unwrap_or(image.height()).clamp(16, maximum_side));
        let image = image.resize(w, h, true);
        Ok((w, h, materialcraft_engine::graph_pixels::rgba8(&image, self.session.view2d.srgb)))
    }

    fn render_3d(&mut self, o: &RenderOptions, max: u32) -> (u32, u32, Vec<u8>) {
        let v = &self.session.rendered_view3d();
        let scene_id = o.scene.clone().unwrap_or_else(|| v.scene.clone());
        let custom = self.session.custom_mesh.clone().filter(|_| scene_id == "custom");
        let key = custom.as_ref().map_or_else(|| scene_id.clone(), |(name, _)| format!("custom:{name}:{}", self.session.custom_mesh_generation));

        if self.scene.as_ref().is_none_or(|(id, _)| *id != key) {
            let scene = match custom {
                Some((_, mesh)) => Scene::from_shared(mesh),
                None => Scene::builtin(&scene_id),
            };

            self.scene = Some((key, scene));
        }

        if self.light.as_ref().is_none_or(|l| l.name != v.environment) {
            self.light = Some(Lighting::new(&v.environment));
        }

        let tiling = o.tiling.unwrap_or(v.tiling).clamp(0.1, 64.0);
        let depth = o.displacement.unwrap_or(v.height_scale).clamp(0.0, 0.5);
        let view = materialcraft_engine::View3d { yaw: o.yaw.unwrap_or(v.yaw), pitch: o.pitch.unwrap_or(v.pitch), tiling, height_scale: depth, ..v.clone() };
        let mut settings = Settings { supersample: view.samples.max(4), ..Settings::for_view(&view) };

        let (w, h) = (o.width.unwrap_or(1024).clamp(16, max), o.height.unwrap_or(768).clamp(16, max));
        let maps = Maps::from_usages(self.session.material_maps());
        let (Some((_, scene)), Some(light)) = (&self.scene, &self.light) else { return (w, h, vec![0; (w * h * 4) as usize]) };
        let triangles = if o.hq { HQ_TRIANGLES } else { materialcraft_render::relief_triangles(&view) };
        let displaced = materialcraft_render::raised(scene, &maps, &view, triangles);
        let scene = displaced.as_ref().unwrap_or(scene);

        if scene_id == view.scene {
            settings.materials = materialcraft_render::MeshMaterials::of(&view, &scene.mesh);
        }
        if o.hq {
            settings.supersample = 9;
            settings.ao_rays = 8;
            settings.key_light = 2.5;
        }

        (w, h, materialcraft_render::render(scene, &maps, light, &settings, w, h))
    }
}

pub fn batch_reply(results: Vec<Value>, failed: Option<(usize, &str, String)>) -> Value {
    json!({
        "completed": results.len(),
        "results": results,
        "failed": failed.map(|(index, id, error)| json!({ "index": index, "id": id, "error": error })),
    })
}

#[cfg(test)]
#[path = "headless.test.rs"]
mod tests;

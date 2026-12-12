pub use crate::Exported;
pub use crate::linked_resource::reader as linked_files;

use serde_json::{Value as J, json};

use materialcraft_core::{Graph, Package, Resource, ResourceBytes};
use materialcraft_formats::{Depth, encode, output_name};

use crate::commands::{CommandSpec, always, bad, boolp, has_graph, has_package, strp, u64p};
use crate::samples::{TEMPLATES, template};
use crate::{ExportRequest, Result, Session, cmd};

const ACCOUNT_PACKAGE_BYTES: usize = 128 << 20;

/// The native editable package captured for one pending account write.
pub struct PreparedAccountSave {
    document: u64,
    revision: u64,
    generation: u64,
    previous_path: Option<String>,
    destination: String,
    package: Package,
}

fn account_path(command: &str, path: &str) -> Result<()> {
    if path.len() > 2048
        || !is_mcraft(path)
        || path.chars().any(|ch| ch == '\\' || ch.is_control())
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(bad(command, "Choose an account-relative .mcraft package path."));
    }
    Ok(())
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "file.new",
            "Graph...",
            ["File", "New"],
            Some("Ctrl+N"),
            "{name?, folder?, kind? (material|function), template? (see graph.templates), size? (px, power of two), height? (px, power of two; default size), document? (open package id), newPackage?} adds a graph and opens it",
            always,
            new_graph
        ),
        cmd!("file.newPackage", "Empty package", ["File", "New"], None, "{name?} opens a new package alongside the existing packages", always, new_package),
        cmd!(
            "file.open",
            "Open...",
            ["File"],
            Some("Ctrl+O"),
            "{path} opens an SBS or MaterialCraft package; returns `warnings` and `path` (null when unsupported content requires Save As)",
            always,
            open
        ),
        cmd!("file.save", "Save", ["File"], Some("Ctrl+S"), "{path?} saves .sbs with adjacent resources or an independent .mcraft archive", has_package, save),
        cmd!("file.saveAs", "Save as...", ["File"], Some("Ctrl+Shift+S"), "{path} saves the package under a new name", has_package, save),
        cmd!(
            "file.export",
            "Export outputs...",
            ["File"],
            Some("Ctrl+Shift+E"),
            "{dir, format? (png|jpg|tga|bmp|webp|exr|hdr), pattern? ($(graph)_$(identifier)), depth? (8|16|32), size? (px of the larger side, or [width, height]; rounded down to powers of two, 16..8192; default the graph's size, keeping its proportions), outputs? ([identifier]: default every connected output), colorSpaces? ({identifier: srgb|linear|raw}: default sRGB for color usages, raw for data; linear and raw write values unchanged), graph?, profile? (maps|materialx), preset?, values? {parameter: value}, inputs? {identifier: image path}, normalFormat? (opengl|directx), displacementScale?} cooks the selected outputs and writes the requested export",
            has_graph,
            export
        ),
        cmd!(
            "file.importBitmap",
            "Import bitmap...",
            ["File"],
            None,
            "{path, name?, folder?} imports an image into Resources or its subfolders; returns its name without adding a graph node",
            has_package,
            import_bitmap
        ),
        cmd!("graph.templates", "Graph templates", [], None, "{} lists the templates for file.new", always, |_, _| Ok(json!(
            TEMPLATES.iter().map(|(id, l)| json!({"id": id, "label": l})).collect::<Vec<_>>()
        ))),
    ]
}

fn new_graph(session: &mut Session, parameters: &J) -> Result<J> {
    let kind = match strp(parameters, "kind").unwrap_or("material") {
        "material" => materialcraft_core::GraphKind::Material,
        "function" => materialcraft_core::GraphKind::Function,
        _ => return Err(bad("file.new", "kind must be material or function")),
    };

    let template_id = strp(parameters, "template").unwrap_or("pbr");
    let label = if kind == materialcraft_core::GraphKind::Function {
        "Function Graph"
    } else {
        TEMPLATES.iter().find(|entry| entry.0 == template_id).map_or("Graph", |entry| entry.1)
    };
    let width = u64p(parameters, "size").unwrap_or(u64::from(materialcraft_core::DEFAULT_PARENT_SIZE));
    let height = u64p(parameters, "height").unwrap_or(width);
    let [width_log2, height_log2] = [width, height].map(Graph::parent_size_log2);
    let base = strp(parameters, "name").map(str::to_string).unwrap_or_else(|| label.replace(' ', "_"));
    let folder = strp(parameters, "folder").unwrap_or("");
    let in_new_package = boolp(parameters, "newPackage").unwrap_or(false);
    let target_document = parameters
        .get("document")
        .filter(|document| !document.is_null())
        .map(|document| document.as_u64().ok_or_else(|| bad("file.new", "`document` must be an open package id")))
        .transpose()?;
    if in_new_package && target_document.is_some() {
        return Err(bad("file.new", "`document` and `newPackage` cannot be used together"));
    }

    let target = target_document.map(|document| session.package(document)).transpose()?;
    let target = target.or_else(|| (!in_new_package && session.has_package()).then_some(&session.pkg));
    if let Some(package) = target {
        crate::folder_path::require(package, folder)?;
    } else if !folder.is_empty() {
        return Err(bad("file.new", "a new package has no folders yet"));
    }

    crate::folder_path::require_graph_folder(folder)?;
    let base = crate::folder_path::name(&base)?;
    let mut new_package = None;
    let destination = target.unwrap_or_else(|| new_package.insert(Package::new("Untitled package")));
    let name = crate::folder_path::unique(destination, folder, base);

    let mut graph = if kind == materialcraft_core::GraphKind::Function {
        let mut graph = materialcraft_core::Graph::new(&name);
        graph.function = Some(materialcraft_core::FunctionGraph::default());
        graph
    } else {
        template(template_id, &name, width_log2)?
    };
    if kind == materialcraft_core::GraphKind::Material {
        graph.size = [width_log2, height_log2];
    }
    graph.folder = folder.into();

    // Validate the graph before changing the active package
    if let Some(document) = target_document {
        session.activate_document(document)?;
    } else if let Some(package) = new_package {
        session.open_package(package, None)?;
    }

    session.edit("New graph", |session| {
        session.pkg.graphs.push(graph);
        session.graph = session.pkg.graphs.len() - 1;
        session.open_material_preview();
        session.selection.clear();
        session.annotation_selection = None;
        session.view2d.node = None;
        Ok(json!({"graph": session.graph, "name": name, "kind": kind}))
    })
}

fn new_package(s: &mut Session, p: &J) -> Result<J> {
    let mut pkg = Package::new(strp(p, "name").unwrap_or("Untitled package"));
    pkg.graphs.push(template("pbr", "New_graph", materialcraft_core::DEFAULT_PARENT_SIZE.ilog2())?);
    s.open_package(pkg, None)?;
    Ok(json!({"name": s.pkg.name}))
}

/// Replace the active document explicitly, resetting its history and views
pub fn replace_package(session: &mut Session, package: Package, path: Option<String>) {
    reset_package(session, package, path);
    session.document_open = true;
    session.acquire_cook_executor();
}

pub(crate) fn reset_package(session: &mut Session, package: Package, path: Option<String>) {
    // Reloaded archive dependencies must replace cached snapshots before links are refreshed
    session.linked_sources.extend(package.dependencies.clone());
    session.pkg = package;
    session.library_installed();
    session.path = path;
    session.recovery_origin = None;
    session.graph = 0;

    session.clipboard = None;
    session.embedded_clipboard = None;
    session.clear_decoded();
    session.material_preview = Default::default();
    session.open_material_preview();
    session.clear_preview_results();
    session.selection.clear();
    session.annotation_selection = None;
    session.view2d.node = None;

    session.reset_history();
    session.modified = false;
    session.dirty = true;
    session.load_warnings.clear();
}

fn has_extension(path: &str, ext: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, e)| e.eq_ignore_ascii_case(ext))
}

pub fn package_path(path: &str) -> String {
    if has_extension(path, materialcraft_formats::sbs::SBS_EXT) || is_mcraft(path) { path.to_string() } else { format!("{path}.sbs") }
}

pub fn is_mcraft(path: &str) -> bool {
    has_extension(path, materialcraft_formats::project::EXT)
}

pub fn open_bytes(session: &mut Session, bytes: &[u8], name: Option<String>) -> Result<()> {
    open_bytes_linked(session, bytes, name, &|reference| materialcraft_formats::sbs::library::read(reference).ok())
}

pub fn open_bytes_linked(session: &mut Session, bytes: &[u8], name: Option<String>, linked: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<()> {
    open_resolved(session, bytes, name, linked, Session::load_file_links)
}

/// Resolve every external graph and its assets through the caller's read capability.
pub fn open_bytes_scoped(session: &mut Session, bytes: &[u8], path: &str, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<()> {
    let assets = |reference: &str| read(&crate::document_path::resolve(path, reference));
    open_resolved(session, bytes, Some(path.into()), &assets, |_, pkg| crate::linked_files::load_scoped(pkg, read))
}

fn open_resolved(
    session: &mut Session,
    bytes: &[u8],
    name: Option<String>,
    linked: &dyn Fn(&str) -> Option<Vec<u8>>,
    load: impl FnOnce(&mut Session, &mut Package) -> Vec<String>,
) -> Result<()> {
    let name = name.map(|path| crate::document_path::normalize(&path));
    if let Some(name) = &name
        && let Some((id, ..)) = session.open_packages().into_iter().find(|entry| entry.2 == Some(name.as_str()))
    {
        return session.activate_document(id);
    }

    if name.as_deref().is_some_and(|path| has_extension(path, "mcmat")) || materialcraft_formats::material::is_material(bytes) {
        let (package, entry) = materialcraft_formats::material::read_material(bytes)?;
        session.open_package(package, None)?;
        session.graph = entry;
        session.open_material_preview();
        return Ok(());
    }

    let mut read = read_package_bytes(bytes, name.as_deref().unwrap_or(""), linked)?;
    for (path, source) in &session.pkg.dependencies {
        read.pkg.dependencies.entry(path.clone()).or_insert_with(|| source.clone());
    }
    let link_warnings = load(session, &mut read.pkg);
    let (path, recovery_origin) = if read.warnings.is_empty() { (name, None) } else { (None, name) };
    read.warnings.extend(link_warnings);
    session.open_package(read.pkg, path)?;
    session.recovery_origin = recovery_origin;
    for warning in &read.warnings {
        session.warn(warning.clone());
    }
    session.load_warnings = read.warnings;
    Ok(())
}

pub(crate) fn read_package_bytes(bytes: &[u8], name: &str, linked: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<materialcraft_formats::sbs::SbsRead> {
    // Linked-material cooks can pass SBS XML under a .mcraft name.
    if materialcraft_formats::project::is_archive(bytes) {
        return Ok(materialcraft_formats::project::read(bytes, name)?);
    }

    let mut read = materialcraft_formats::sbs::read_sbs(bytes, name, linked)?;
    if !name.is_empty() {
        crate::linked_files::normalize_references(&mut read.pkg, name);
    }

    Ok(read)
}

pub fn save_bytes(session: &Session) -> Result<Vec<u8>> {
    save_bytes_at(session, session.path.as_deref())
}

pub(crate) fn save_bytes_at(session: &Session, path: Option<&str>) -> Result<Vec<u8>> {
    session.package(session.document_id)?;
    if let Some(path) = path.filter(|path| is_mcraft(path)) {
        return Ok(save_files_at(session, path)?.zip()?);
    }

    // Byte-only consumers (portable materials and recovery) retain standalone embedded SBS
    // A recovered document still has an import folder for its authored links.
    Ok(materialcraft_formats::sbs::write_sbs(&package_for_save(session, path.or(session.recovery_origin.as_deref())))?)
}

fn package_for_save(session: &Session, path: Option<&str>) -> Package {
    let mut package = session.pkg.clone();
    if let Some(path) = path {
        for resource in &mut package.resources {
            if !resource.source.is_empty() {
                resource.source = crate::document_path::relative(path, &resource.source);
            }
        }

        let in_place = session.path.as_deref().is_some_and(|current| current == path || current == crate::document_path::normalize(path));
        let mut packages = std::collections::BTreeMap::new();
        for instance in package.graphs.iter_mut().flat_map(|graph| graph.instances_mut()) {
            // Catalog links follow the selected library even when the caller is saved inside it.
            if instance.package.is_empty() || (in_place && instance.package.starts_with("sbs://")) {
                continue;
            }
            let source = std::mem::take(&mut instance.package);
            let reference = packages
                .entry(source)
                .or_insert_with_key(|source| if in_place { crate::document_path::relative(path, source) } else { package_reference(session, path, source) });
            instance.package.clone_from(reference);
        }
    }
    package
}

fn package_reference(_session: &Session, destination: &str, source: &str) -> String {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use materialcraft_formats::sbs::library;
        use std::path::Path;

        if Path::new(source).is_absolute()
            && !library::contains_file(Path::new(destination))
            && let Ok(root) = library::root().canonicalize()
            && let Some(uri) = verified_library_reference(_session, &root, source)
        {
            return uri;
        }
    }
    crate::document_path::relative(destination, source)
}

#[cfg(not(target_arch = "wasm32"))]
fn verified_library_reference(session: &Session, root: &std::path::Path, source: &str) -> Option<String> {
    use materialcraft_formats::sbs::library;
    use std::{collections::BTreeMap, path::Path};

    let uri = library::bundled_package_uri(root, Path::new(source))?;
    let mut names = BTreeMap::from([(source.to_string(), uri.clone())]);
    let mut pending = vec![source.to_string()];
    while let Some(key) = pending.pop() {
        let package = session.pkg.dependencies.get(&key)?;
        if package.graphs.is_empty() || !package.resources.is_empty() {
            return None;
        }
        let package_uri = names.get(&key)?;
        let mut reference = match session.library.packages.get(package_uri) {
            Some(known) => (**known).clone(),
            None => {
                let bytes = library::read(package_uri).ok()?;
                let mut read = materialcraft_formats::sbs::read_sbs(&bytes, package_uri, &linked_files(package_uri)).ok()?;
                crate::linked_files::normalize_references(&mut read.pkg, package_uri);
                read.pkg
            }
        };

        let mut normalized = (**package).clone();
        for instance in normalized.graphs.iter_mut().flat_map(|graph| graph.instances_mut()).filter(|instance| !instance.package.is_empty()) {
            if let Some(uri) = names.get(&instance.package) {
                instance.package.clone_from(uri);
                continue;
            }
            let path = if instance.package.starts_with("sbs://") {
                root.join(library::relative_path(&instance.package).ok()?)
            } else {
                Path::new(&instance.package).to_path_buf()
            };
            let child = library::bundled_package_uri(root, &path)?;
            let key = std::mem::replace(&mut instance.package, child.clone());
            names.insert(key.clone(), child);
            pending.push(key);
        }

        // Loaded calls carry resolved argument types and bodies. Compare both copies
        // against the same interfaces so that authored edits remain distinguishable.
        crate::linked_packages::interfaces(&mut reference, &session.library.packages);
        crate::linked_packages::interfaces(&mut normalized, &session.library.packages);
        if normalized.graphs != reference.graphs {
            return None;
        }
    }
    Some(uri)
}

pub fn save_files_at(session: &Session, path: &str) -> Result<materialcraft_formats::project::ProjectFiles> {
    let active_package = session.package(session.document_id)?;
    let filename = std::path::Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or("package.sbs");
    if is_mcraft(path) {
        return Ok(materialcraft_formats::project::ProjectFiles::build(active_package, filename, true)?);
    }

    let package = package_for_save(session, Some(path));
    #[cfg(not(target_arch = "wasm32"))]
    if materialcraft_formats::sbs::library::contains_file(std::path::Path::new(path)) {
        return Ok(materialcraft_formats::project::ProjectFiles::build_linked(&package, filename)?);
    }

    Ok(materialcraft_formats::project::ProjectFiles::build(&package, filename, false)?)
}

impl Session {
    fn capture_account_package(&self, path: &str) -> Result<Vec<u8>> {
        if !self.account_package_capturable() {
            return Err(bad("file.save", "Finish the active package edit before saving."));
        }
        let bytes = save_files_at(self, path)?.zip()?;
        if bytes.is_empty() || bytes.len() > ACCOUNT_PACKAGE_BYTES {
            return Err(bad("file.save", "The native package exceeds the WebOS account file size limit."));
        }
        Ok(bytes)
    }

    /// Capture the native graph archive and its resources without binding a destination.
    pub fn capture_account_draft(&self) -> Result<Vec<u8>> {
        self.capture_account_package("Recovery.mcraft")
    }

    pub fn prepare_account_save(&self, path: &str) -> Result<(PreparedAccountSave, Vec<u8>)> {
        account_path("file.save", path)?;
        let bytes = self.capture_account_package(path)?;
        let receipt = PreparedAccountSave {
            document: self.document_id,
            revision: self.account_revision(),
            generation: self.account_save_generation,
            previous_path: self.path.clone(),
            destination: path.to_owned(),
            package: self.pkg.clone(),
        };
        Ok((receipt, bytes))
    }

    /// Bind a confirmed write to its originating document. A later edit remains dirty.
    pub fn adopt_account_save(&mut self, receipt: PreparedAccountSave) -> Result<()> {
        if self.document_id != receipt.document
            || self.account_save_generation != receipt.generation
            || self.path != receipt.previous_path
            || !self.has_package()
        {
            return Err(bad("file.save", "The confirmed account save belongs to a different package or save."));
        }
        self.path = Some(receipt.destination);
        self.account_save_generation = self.account_save_generation.wrapping_add(1);
        self.account_saved = Some((receipt.document, receipt.package));
        self.modified = self.account_revision() != receipt.revision || !self.account_package_capturable();
        Ok(())
    }

    /// Open a self-contained graph archive in a new account window. No adjacent file lookup is used.
    pub fn open_account_package(path: Option<&str>, bytes: &[u8], recover: bool) -> Result<Self> {
        if let Some(path) = path {
            account_path("file.open", path)?;
        } else if !recover {
            return Err(bad("file.open", "Choose an account package."));
        }
        if bytes.is_empty() || bytes.len() > ACCOUNT_PACKAGE_BYTES || !materialcraft_formats::project::is_archive(bytes) {
            return Err(bad("file.open", "The account file must be a valid MaterialCraft project archive."));
        }
        let read = materialcraft_formats::project::read(bytes, path.unwrap_or("Recovery.mcraft"))?;
        if !read.warnings.is_empty() {
            return Err(bad("file.open", format!("The account package contains unsupported content: {}", read.warnings.join("; "))));
        }
        let mut session = Self::new(read.pkg);
        session.path = path.map(str::to_owned);
        session.modified = recover;
        if !recover {
            session.account_saved = Some((session.document_id, session.pkg.clone()));
        }
        Ok(session)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn write_package_at(session: &Session, path: &str) -> Result<usize> {
    let files = save_files_at(session, path)?;
    if is_mcraft(path) {
        Ok(files.write_archive(std::path::Path::new(path))?)
    } else {
        materialcraft_formats::project::write_files(std::path::Path::new(path), &files)?;
        Ok(files.xml()?.len())
    }
}

/// Open the package file at `path` (native), with the bitmaps an SBS package keeps next to it
#[cfg(not(target_arch = "wasm32"))]
pub fn open_file(s: &mut Session, path: &str) -> Result<()> {
    if path.starts_with("sbs://") {
        let bytes = materialcraft_formats::sbs::library::read(path).map_err(|error| bad("file.open", error))?;
        return open_bytes_linked(s, &bytes, Some(path.into()), &linked_files(path));
    }

    let bytes = std::fs::read(path).map_err(|e| bad("file.open", format!("{path}: {e}")))?;
    open_bytes_linked(s, &bytes, Some(path.to_string()), &linked_files(path))
}

#[cfg(not(target_arch = "wasm32"))]
fn open(s: &mut Session, p: &J) -> Result<J> {
    let path = strp(p, "path").ok_or_else(|| bad("file.open", "`path` is required"))?;
    open_file(s, path)?;
    s.log(format!("Opened {path}"));
    Ok(json!({"name": s.pkg.name, "graphs": s.pkg.graphs.len(), "path": s.path, "warnings": s.load_warnings}))
}

#[cfg(target_arch = "wasm32")]
fn open(session: &mut Session, parameters: &J) -> Result<J> {
    let path = strp(parameters, "path")
        .filter(|path| path.starts_with("sbs://"))
        .ok_or_else(|| bad("file.open", "the browser opens local files with the file picker"))?;
    let bytes = materialcraft_formats::sbs::library::read(path).map_err(|error| bad("file.open", error))?;
    open_bytes_linked(session, &bytes, Some(path.into()), &linked_files(path))?;

    Ok(json!({"name": session.pkg.name, "graphs": session.pkg.graphs.len(), "path": session.path, "warnings": session.load_warnings}))
}

#[cfg(not(target_arch = "wasm32"))]
fn save(s: &mut Session, p: &J) -> Result<J> {
    let path = match strp(p, "path") {
        Some(path) => package_path(path),
        None => s.path.clone().ok_or_else(|| bad("file.save", "the package has no file yet (new, or opened from another program): give a `path`"))?,
    };

    let reply = save_to_path(s, &path)?;
    s.log(format!("Saved {}", reply["path"].as_str().unwrap_or_default()));
    Ok(reply)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn save_to_path(s: &mut Session, path: &str) -> Result<J> {
    let path = crate::document_path::normalize(path);
    if path.contains("://") {
        return Err(bad("file.save", "library aliases cannot be overwritten; save to a local .sbs path"));
    }

    if s.open_packages().into_iter().any(|entry| entry.0 != s.document_id && entry.2 == Some(path.as_str())) {
        return Err(bad("file.save", "another open package already uses this file"));
    }

    let bytes = write_package_at(s, &path)?;
    s.path = Some(path.clone());
    s.refresh_saved_links(&path);
    s.modified = false;
    Ok(json!({"path": path, "bytes": bytes}))
}

#[cfg(target_arch = "wasm32")]
fn save(_: &mut Session, _: &J) -> Result<J> {
    Err(bad("file.save", "the browser saves with a download"))
}

/// Cook the requested graph at full size and encode its requested outputs (`pattern` names files)
pub fn export_outputs(s: &Session, request: &ExportRequest) -> Result<Vec<Exported>> {
    let options = crate::MaterialOptions { size: request.size, ..Default::default() };
    let cooked = options.cook_outputs(s, request.graph, request.outputs.as_deref())?;
    let mut files = Vec::new();
    encode_outputs(s.pkg.graph(request.graph)?, &cooked, request, &mut |file| {
        files.push(file);
        Ok(())
    })?;
    Ok(files)
}

pub(crate) fn encode_outputs(
    graph: &materialcraft_core::Graph,
    cooked: &materialcraft_eval::Cooked,
    request: &ExportRequest,
    emit: &mut dyn FnMut(Exported) -> Result<()>,
) -> Result<()> {
    let mut names = std::collections::HashSet::new();
    for (id, usage, identifier, image) in materialcraft_eval::outputs(graph, cooked) {
        let Some(image) = image.filter(|_| request.includes(&identifier)) else { continue };

        let file = format!("{}.{}", output_name(&request.pattern, &graph.name, &identifier, usage), request.format);
        if !names.insert(file.to_lowercase()) {
            return Err(bad("file.export", format!("duplicate export filename `{file}`: use unique output identifiers or a different filename pattern")));
        }

        let depth = request.depth.unwrap_or_else(|| Depth::from_format(cooked.nodes.get(&id).map_or(graph.format, |result| result.base.format)));

        // Keep grayscale float exports scene-linear unless the caller picks a color space
        let srgb = request.color_space(&identifier, usage).encodes_srgb()
            && !(image.kind() == craft_texture::Kind::Gray
                && matches!(request.format.as_str(), "exr" | "hdr")
                && !request.color_spaces.contains_key(&identifier));
        let bytes = encode(image, &request.format, depth, srgb)?;
        emit(Exported { file, bytes })?;
    }

    if names.is_empty() {
        let reason = if request.outputs.is_some() { "the selected outputs are not connected" } else { "the graph has no connected output nodes" };
        return Err(bad("file.export", reason));
    }

    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn export(s: &mut Session, p: &J) -> Result<J> {
    let dir = strp(p, "dir").ok_or_else(|| bad("file.export", "`dir` is required"))?;
    let folder = std::path::Path::new(dir);
    let replace = p.get("profile").and_then(J::as_str) == Some("materialx");
    let mut staged = Vec::new();
    let mut report = crate::material_bake::export_to(s, p, crate::material_bake::read_input, &mut |file| {
        if staged.is_empty() {
            std::fs::create_dir_all(folder).map_err(|error| bad("file.export", format!("{dir}: {error}")))?;
        }
        let path = folder.join(&file.file);
        if !replace && path.exists() {
            return Err(bad(
                "file.export",
                format!("duplicate export filename `{}`: use unique output identifiers or a different filename pattern", file.file),
            ));
        }
        staged.push((path.display().to_string(), materialcraft_formats::StagedFile::write(&path, &file.bytes)?));
        Ok(())
    })?;
    let mut written = Vec::new();
    for (name, file) in staged {
        file.publish(replace)?;
        written.push(name);
    }
    s.log(format!("Exported {} files to {dir}", written.len()));
    report["files"] = json!(written);
    Ok(report)
}

#[cfg(target_arch = "wasm32")]
fn export(_: &mut Session, _: &J) -> Result<J> {
    Err(bad("file.export", "the browser exports with downloads"))
}

/// Embed image bytes as a resource; returns the resource name
pub fn add_resource(s: &mut Session, file: &str, bytes: Vec<u8>, name: Option<&str>) -> Result<String> {
    add_resource_into(s, file, bytes, name, "Resources")
}

/// Import original image bytes into an existing asset folder in one undo step.
pub fn add_resource_into(s: &mut Session, file: &str, bytes: Vec<u8>, name: Option<&str>, folder: &str) -> Result<String> {
    crate::folder_path::require_resource_folder(&s.pkg, folder)?;
    let extension = file.rsplit_once('.').map_or("", |(_, extension)| extension);
    validate_resource_extension(file, extension.eq_ignore_ascii_case("svg"))?;
    materialcraft_formats::decode(&bytes, false)?;
    s.edit("Import resource", |s| {
        let file_name = materialcraft_formats::safe_file_name(file);
        let base = name.unwrap_or_else(|| file_name.rsplit_once('.').map_or(file_name.as_str(), |(stem, _)| stem));
        crate::folder_path::name(base)?;
        let name = resource_name(&s.pkg, folder, base);
        let name = push_resource(&mut s.pkg, file, bytes, Some(&name));
        if let Some(resource) = s.pkg.resources.iter_mut().find(|resource| resource.name == name) {
            resource.folder = folder.into();
        }

        Ok(name)
    })
}

pub(crate) fn resource_name(package: &Package, folder: &str, base: &str) -> String {
    let occupied: std::collections::BTreeSet<_> = package
        .resources
        .iter()
        .map(|resource| resource.name.clone())
        .chain(
            package
                .folder_paths()
                .into_iter()
                .filter_map(|path| path.rsplit_once('/').filter(|(parent, _)| *parent == folder).map(|(_, name)| name.to_string())),
        )
        .chain(package.graphs.iter().filter(|graph| graph.folder == folder).map(|graph| graph.name.clone()))
        .collect();
    (0..=occupied.len())
        .map(|index| if index == 0 { base.to_string() } else { format!("{base}_{index}") })
        .find(|name| !occupied.contains(name))
        .unwrap_or_else(|| base.to_string())
}

/// Add `bytes` to `pkg` as a resource named `name` (or after `file`), made unique; returns the name
pub(crate) fn push_resource(pkg: &mut Package, file: &str, bytes: Vec<u8>, name: Option<&str>) -> String {
    let file = materialcraft_formats::safe_file_name(file);
    let stem = name.map(str::to_string).unwrap_or_else(|| file.rsplit_once('.').map_or(file.clone(), |(a, _)| a.to_string()));
    let mut name = stem.clone();
    let mut i = 1;
    while pkg.resource(&name).is_some() {
        name = format!("{stem}_{i}");
        i += 1;
    }
    pkg.resources.push(Resource::new(name.clone(), format!("{name}_{file}"), ResourceBytes::new(bytes)));
    name
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn import_resource_file(s: &mut Session, p: &J, vector: bool) -> Result<J> {
    let path = strp(p, "path").ok_or_else(|| bad("file.importBitmap", "`path` is required"))?;
    validate_resource_extension(path, vector)?;
    let bytes = std::fs::read(path).map_err(|e| bad("file.importBitmap", format!("{path}: {e}")))?;
    let file = std::path::Path::new(path).file_name().and_then(|f| f.to_str()).unwrap_or("bitmap.png").to_string();
    let name = add_resource_into(s, &file, bytes, strp(p, "name"), strp(p, "folder").unwrap_or("Resources"))?;
    let def = if file.to_ascii_lowercase().ends_with(".svg") { "svg" } else { "bitmap" };
    Ok(json!({"name": name, "use": {"command": "graph.node.add", "params": {"def": def, "params": {"resource": name}}}}))
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn import_resource_file(_: &mut Session, _: &J, _: bool) -> Result<J> {
    Err(bad("file.importBitmap", "the browser imports with the file picker"))
}

fn import_bitmap(session: &mut Session, parameters: &J) -> Result<J> {
    import_resource_file(session, parameters, false)
}

pub fn validate_resource_extension(file: &str, vector: bool) -> Result<()> {
    let extension = file.rsplit_once('.').map_or("", |(_, extension)| extension).to_ascii_lowercase();
    let supported = if vector { materialcraft_formats::VECTOR_EXTENSIONS } else { materialcraft_formats::BITMAP_EXTENSIONS };
    if !supported.contains(&extension.as_str()) {
        return Err(bad(
            if vector { "file.importVector" } else { "file.importBitmap" },
            if vector { "Choose an SVG file" } else { "Choose a supported bitmap format" },
        ));
    }

    Ok(())
}

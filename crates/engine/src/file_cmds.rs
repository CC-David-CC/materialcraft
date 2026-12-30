pub use crate::Exported;
pub use crate::linked_resource::reader as linked_files;

use serde_json::{Value as J, json};
use std::collections::BTreeMap;

use materialcraft_core::{Graph, Package, Resource, ResourceBytes};
use materialcraft_formats::{Depth, encode, output_name};

use crate::commands::{CommandSpec, always, bad, boolp, has_graph, has_package, strp, u64p};
use crate::samples::{catalog, instantiate, resolve, template_package};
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
            "{name?, folder?, kind? (material|function|package), template? (see graph.templates), size? (px, power of two), height? (px, power of two; default template aspect), document? (open package id), newPackage?} adds a graph and opens it",
            always,
            new_graph
        ),
        cmd!(
            "file.newPackage",
            "New package",
            ["File", "New"],
            None,
            "{name?, empty?} opens a package with material outputs by default or zero graphs with empty: true",
            always,
            new_package
        ),
        cmd!(
            "file.open",
            "Open...",
            ["File"],
            Some("Ctrl+O"),
            "{path} opens a MaterialCraft or SBS package and returns `warnings` and `path` (null when unsupported content requires Save As)",
            always,
            open
        ),
        cmd!(
            "file.save",
            "Save",
            ["File"],
            Some("Ctrl+S"),
            "{path?} saves to the current file when omitted. New paths default to .mcraft with resources inside. Use .sbs for adjacent resources. Both keep package links",
            has_package,
            save
        ),
        cmd!("file.saveAs", "Save as...", ["File"], None, "{path} saves under a new name as .mcraft (default) or .sbs", has_package, save),
        cmd!(
            "file.export",
            "Export outputs...",
            ["File"],
            None,
            "{dir, format? (png|jpg|tga|bmp|webp|exr|hdr|dds), pattern? ($(graph)_$(identifier)), depth? (8|16|32), size? (px of the larger side, or [width, height]; rounded down to powers of two, 16..8192; default the graph's size, keeping its proportions), outputs? ([identifier]: default every connected output), colorSpaces? ({identifier: srgb|linear|raw}: default sRGB for color usages, raw for data; linear and raw write values unchanged), graph?, profile? (maps|materialx), preset?, values? {parameter: value}, inputs? {identifier: image path}, normalFormat? (opengl|directx), displacementScale?} cooks the selected outputs and writes the requested export. DDS uses each node's format and mipmaps. Depth applies to DDS nodes set to Default",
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
        cmd!(
            "graph.templates",
            "Graph templates",
            [],
            None,
            "{} lists all file.new starters with kinds, categories, aspect and capabilities",
            always,
            |session, _| Ok(json!(catalog(session)))
        ),
    ]
}

fn new_graph(session: &mut Session, parameters: &J) -> Result<J> {
    let requested = strp(parameters, "kind");
    let default_id = match requested {
        Some("function") => "function",
        Some("package") => "package",
        _ => "pbr",
    };
    // Legacy callers used the empty template with an explicit function kind.
    let template_id = match (requested, strp(parameters, "template")) {
        (Some("function"), Some("empty")) => "function",
        (_, template) => template.unwrap_or(default_id),
    };
    let (card, source) = resolve(session, template_id)?;
    if requested.is_some_and(|kind| kind != card.kind) {
        return Err(bad("file.new", "kind must match the selected template"));
    }

    let kind = card.kind;
    let label = if kind == "function" && source.is_none() { "Function Graph" } else { card.label.as_str() };
    let default_width = card.source.as_ref().and_then(|s| s.size).map_or(materialcraft_core::DEFAULT_PARENT_SIZE, |size| size[0]);
    let width = u64p(parameters, "size").unwrap_or(u64::from(default_width));
    let width_log2 = Graph::parent_size_log2(width);
    let height = u64p(parameters, "height").unwrap_or_else(|| u64::from(card.linked_height(1 << width_log2)));
    let height_log2 = Graph::parent_size_log2(height);
    let base = match strp(parameters, "name") {
        Some(given) => given.into(),
        None => match source {
            Some(target) => format!("{}_copy", target.get(session)?.name),
            // Display labels can contain path separators (for example "w/").
            None => label.split([' ', '/', '\\']).filter(|part| !part.is_empty()).collect::<Vec<_>>().join("_"),
        },
    };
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

    if kind == "package" {
        if target_document.is_some() || !folder.is_empty() {
            return Err(bad("file.new", "an empty package cannot go in another package or folder"));
        }

        return new_package(session, &json!({"empty":true, "name":strp(parameters,"name")}));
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

    let mut copied = match source {
        Some(target) => instantiate(session, target, destination, folder, &name)?,
        None => template_package(&card.id, &name, width_log2)?,
    };
    let mut graph = copied.graphs.pop().ok_or_else(|| bad("file.new", "The source template has no graph"))?;
    if kind == "material" {
        graph.size = [width_log2, height_log2];
    }
    graph.folder = folder.into();

    // Validate the graph before changing the active package
    if let Some(document) = target_document {
        // The new graph's tab is the only one the command gives this package
        session.switch_document(document)?;
    } else if let Some(package) = new_package {
        session.open_package(package, None)?;
    }

    session.edit("New graph", |session| {
        for (path, source) in copied.dependencies {
            let source = session.linked_sources.entry(path.clone()).or_insert(source);
            session.pkg.dependencies.insert(path, source.clone());
        }
        session.pkg.resources.extend(copied.resources);
        session.pkg.graphs.extend(copied.graphs);
        session.pkg.graphs.push(graph);
        session.graph = session.pkg.graphs.len() - 1;
        session.open_material_preview();
        session.selection.clear();
        session.annotation_selection = None;
        session.view2d.node = None;
        Ok(json!({"graph": session.graph, "name": name, "kind": kind, "template":template_id, "document":session.document_id}))
    })
}

fn new_package(s: &mut Session, p: &J) -> Result<J> {
    let name = strp(p, "name").unwrap_or("Untitled package");
    let pkg = if boolp(p, "empty").unwrap_or(false) {
        Package::new(crate::folder_path::name(name)?)
    } else {
        let mut starter = template_package("pbr", "New_graph", materialcraft_core::DEFAULT_PARENT_SIZE.ilog2())?;
        starter.name = name.into();
        starter
    };

    s.open_package(pkg, None)?;
    Ok(json!({"name": s.pkg.name, "kind":"package","document":s.document_id, "graphs":s.pkg.graphs.len()}))
}

/// Replace the active document explicitly, resetting its history and views
pub fn replace_package(session: &mut Session, package: Package, path: Option<String>) {
    reset_package(session, package, path);
    session.document_open = true;
    session.acquire_cook_executor();
    session.sync_graph_tabs();
}

pub(crate) fn reset_package(session: &mut Session, package: Package, path: Option<String>) {
    // Reloaded archive dependencies must replace cached snapshots before links are refreshed
    session.linked_sources.extend(package.dependencies.clone());
    session.package_replaced();
    session.pkg = package;
    session.library_installed();
    session.path = path;
    session.resolved_path = None;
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
    if is_mcraft(path) || has_extension(path, materialcraft_formats::sbs::SBS_EXT) {
        path.to_string()
    } else {
        format!("{path}.{}", materialcraft_formats::project::EXT)
    }
}

pub fn is_mcraft(path: &str) -> bool {
    has_extension(path, materialcraft_formats::project::EXT)
}

pub fn open_bytes(session: &mut Session, bytes: &[u8], name: Option<String>) -> Result<()> {
    open_bytes_linked(session, bytes, name, &|reference| materialcraft_formats::sbs::library::read(reference).ok())
}

pub fn open_bytes_linked(session: &mut Session, bytes: &[u8], name: Option<String>, linked: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<()> {
    let name = name.map(|path| crate::document_path::normalize(&path));
    open_resolved(session, bytes, name, linked, Session::load_file_links)
}

/// Resolve every external graph and its assets through the caller's read capability.
/// The caller supplies the package path resolved under that same capability.
pub fn open_bytes_scoped(session: &mut Session, bytes: &[u8], path: &str, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<()> {
    let assets = |reference: &str| read(&crate::document_path::resolve(path, reference));
    open_resolved(session, bytes, Some(path.into()), &assets, |_, pkg, owner| crate::linked_files::load_scoped(pkg, owner, read))
}

fn open_resolved(
    session: &mut Session,
    bytes: &[u8],
    name: Option<String>,
    linked: &dyn Fn(&str) -> Option<Vec<u8>>,
    load: impl FnOnce(&mut Session, &mut Package, Option<&str>) -> Vec<String>,
) -> Result<()> {
    // Headless opens bypass command dispatch, so publish the tab after choosing the entry graph
    let opened = open_package_bytes(session, bytes, name, linked, load);
    session.sync_graph_tabs();
    opened
}

fn open_package_bytes(
    session: &mut Session,
    bytes: &[u8],
    name: Option<String>,
    linked: &dyn Fn(&str) -> Option<Vec<u8>>,
    load: impl FnOnce(&mut Session, &mut Package, Option<&str>) -> Vec<String>,
) -> Result<()> {
    if let Some(name) = &name
        && let Some((id, ..)) = session.open_packages().into_iter().find(|entry| session.file_identity(entry.0) == Some(name.as_str()))
    {
        return session.switch_document(id);
    }

    if name.as_deref().is_some_and(|path| has_extension(path, "mcmat")) || materialcraft_formats::material::is_material(bytes) {
        let (read, entry) = materialcraft_formats::material::read_material_with_warnings(bytes)?;
        session.open_package(read.pkg, None)?;
        session.graph = entry;
        session.open_material_preview();
        for warning in &read.warnings {
            session.warn(warning.clone());
        }
        session.load_warnings = read.warnings;
        return Ok(());
    }

    // Link resolution can replace private members in the shared registry
    session.check_open_capacity()?;

    let mut read = read_package_bytes(bytes, name.as_deref().unwrap_or(""), linked)?;
    let recovery_namespace = name.as_deref().and_then(|owner| isolate_recovered_archive(&mut read, bytes, owner));
    session.seed_file_links(&mut read.pkg, recovery_namespace.as_deref().or(name.as_deref()));
    let link_warnings = load(session, &mut read.pkg, name.as_deref());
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
    // Linked-material cooks can pass SBS XML under a .mcraft name
    let mut read = if materialcraft_formats::project::is_archive(bytes) {
        materialcraft_formats::project::read(bytes, name)?
    } else {
        crate::linked_resource::read_with_recovery(bytes, name, linked)?
    };

    if !name.is_empty() {
        crate::linked_files::normalize_references(&mut read.pkg, name);
    }

    Ok(read)
}

pub(crate) fn isolate_recovered_archive(read: &mut materialcraft_formats::sbs::SbsRead, bytes: &[u8], owner: &str) -> Option<String> {
    use sha2::{Digest, Sha256};

    if read.warnings.is_empty() || !materialcraft_formats::project::is_archive(bytes) {
        return None;
    }

    // A recovered root has no saved path, so its private members must not replace the saved namespace
    // Identical recovery inputs reuse the same namespace when reopened
    let identity = format!("recovery://{:x}/{owner}", Sha256::digest(bytes));
    materialcraft_formats::project::rebase_archive_members(&mut read.pkg, owner, &identity);
    Some(identity)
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
    // A local override changes which file is cooked, not the portable link in the source
    crate::linked_files::restore_aliases(&mut package);
    if let Some(path) = path {
        for resource in &mut package.resources {
            if !resource.source.is_empty() {
                resource.source = crate::document_path::relative(path, &resource.source);
            }
        }

        let in_place = session.path.as_deref().is_some_and(|current| current == path || current == crate::document_path::normalize(path));
        let mut packages = std::collections::BTreeMap::new();
        for instance in package.graphs.iter_mut().flat_map(|graph| graph.instances_mut()) {
            // Catalog links follow the selected library even when the caller is saved inside it
            if instance.package.is_empty() || (in_place && instance.package.starts_with("sbs://")) {
                continue;
            }

            let source = std::mem::take(&mut instance.package);
            let reference = packages
                .entry(source)
                .or_insert_with_key(|source| if in_place { crate::document_path::relative(path, source) } else { package_reference(session, path, source) });
            instance.package.clone_from(reference);
        }

        let mut remap = |source: &str| {
            if in_place && source.starts_with("sbs://") {
                return None;
            }

            Some(
                packages
                    .entry(source.to_owned())
                    .or_insert_with_key(|source| if in_place { crate::document_path::relative(path, source) } else { package_reference(session, path, source) })
                    .clone(),
            )
        };
        package.remap_header_dependencies(&mut remap);
        for node in package.graphs.iter_mut().flat_map(|graph| graph.nodes.iter_mut()) {
            node.remap_metadata_dependencies(&mut remap);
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
                read_package_bytes(&bytes, package_uri, &linked_files(package_uri)).ok()?.pkg
            }
        };

        let mut normalized = (**package).clone();
        for instance in normalized.graphs.iter_mut().flat_map(|graph| graph.instances_mut()).filter(|instance| !instance.package.is_empty()) {
            if let Some(uri) = names.get(&instance.package) {
                instance.package.clone_from(uri);
                continue;
            }

            let path = if instance.package.starts_with("sbs://") {
                library::disk_path(root, &instance.package).ok()?
            } else {
                Path::new(&instance.package).to_path_buf()
            };
            let child = library::bundled_package_uri(root, &path)?;
            let key = std::mem::replace(&mut instance.package, child.clone());
            names.insert(key.clone(), child);
            pending.push(key);
        }

        // Resolve both sides against the same interfaces so authored edits remain visible
        crate::linked_packages::interfaces(&mut reference, &session.library.packages);
        crate::linked_packages::interfaces(&mut normalized, &session.library.packages);
        if normalized.graphs != reference.graphs {
            return None;
        }
    }

    Some(uri)
}

pub fn save_files_at(session: &Session, path: &str) -> Result<materialcraft_formats::project::ProjectFiles> {
    save_files_with_dependency_paths_at(session, path).map(|(files, _)| files)
}

/// Keep the writer's dependency filenames available for publishing a successful save to the registry.
pub fn save_files_with_dependency_paths_at(session: &Session, path: &str) -> Result<(materialcraft_formats::project::ProjectFiles, BTreeMap<String, String>)> {
    use materialcraft_formats::project::ProjectFiles;

    session.package(session.document_id)?;
    let mut package = package_for_save(session, Some(path));
    crate::linked_files::restore_private_aliases(&mut package)?;
    let filename = std::path::Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or("package.sbs");
    #[cfg(not(target_arch = "wasm32"))]
    let workers = session.cook_resources.save_workers();
    #[cfg(target_arch = "wasm32")]
    let workers = 1;
    if is_mcraft(path) {
        return Ok(ProjectFiles::build_with_workers(&package, filename, true, false, workers)?);
    }

    #[cfg(not(target_arch = "wasm32"))]
    if materialcraft_formats::sbs::library::contains_file(std::path::Path::new(path)) {
        return Ok(ProjectFiles::build_with_workers(&package, filename, false, true, workers)?);
    }

    Ok(ProjectFiles::build_with_workers(&package, filename, false, false, workers)?)
}

/// Check the resolved package destination before writing the document or its sidecars.
pub fn check_save_path(path: &str) -> Result<()> {
    if path.contains("://") {
        return Err(bad("file.save", "Library aliases are read-only. Save to a local .mcraft project or a local .sbs file."));
    }

    #[cfg(not(target_arch = "wasm32"))]
    if materialcraft_formats::sbs::library::is_app_asset(std::path::Path::new(path)) {
        return Err(bad("file.save", "Bundled packages are read-only. Use Save as to save outside the app’s assets folder."));
    }

    Ok(())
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
    write_package_with_dependency_paths_at(session, path).map(|(bytes, _)| bytes)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_package_with_dependency_paths_at(session: &Session, path: &str) -> Result<(usize, BTreeMap<String, String>)> {
    check_save_path(path)?;
    let (files, dependency_paths) = save_files_with_dependency_paths_at(session, path)?;

    let bytes = if is_mcraft(path) {
        files.write_archive(std::path::Path::new(path))?
    } else {
        materialcraft_formats::project::write_files(std::path::Path::new(path), &files)?;
        files.xml()?.len()
    };

    Ok((bytes, dependency_paths))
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

/// Reject a destination owned by a different document. The writer compares paths under its own file access rules.
pub fn check_save_owner(session: &Session, matches_destination: impl Fn(&str) -> bool) -> Result<()> {
    if session.open_packages().into_iter().any(|(id, ..)| id != session.document_id && session.file_identity(id).is_some_and(&matches_destination)) {
        return Err(bad("file.save", "another open package already uses this file"));
    }

    Ok(())
}

/// Resolve a native destination, including relative paths retained by trusted local callers.
/// Confined writers must use [`check_save_owner`] with their own directory capabilities.
pub fn checked_local_save_path(session: &Session, path: &str) -> Result<String> {
    let path = crate::document_path::normalize(path);
    check_save_owner(session, |open| open == path || crate::document_path::normalize(open) == path)?;
    Ok(path)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn save_to_path(s: &mut Session, path: &str) -> Result<J> {
    let path = checked_local_save_path(s, path)?;
    let (bytes, dependency_paths) = write_package_with_dependency_paths_at(s, &path)?;
    let reply = save_result(s, &path, bytes);
    s.adopt_saved_path(&path, None);
    s.refresh_saved_links(&path, dependency_paths);
    s.mark_saved();

    Ok(reply)
}

/// Compatibility notice for SBS sharing; a MaterialCraft project retains the built-in font.
pub fn save_warning(package: &Package, path: &str) -> Option<&'static str> {
    if is_mcraft(path) {
        return None;
    }

    let uses_builtin_font = |package: &Package| package.graphs.iter().flat_map(|graph| &graph.nodes).any(materialcraft_nodes::atomic::uses_builtin_font);
    let uses_font = uses_builtin_font(package)
        || materialcraft_formats::project::ProjectFiles::bundled_dependency_paths(package)
            .is_ok_and(|paths| paths.iter().filter_map(|path| package.dependencies.get(path)).any(|source| uses_builtin_font(source)));

    uses_font.then_some("The built-in stroke font renders only in MaterialCraft. Assign a package font to share this Text node with other applications.")
}

/// Report the result of a successful package save, including compatibility notices.
pub fn save_result(session: &mut Session, path: &str, bytes: usize) -> J {
    let mut reply = json!({"path": path, "bytes": bytes});
    if let Some(message) = save_warning(&session.pkg, path) {
        session.warn(message);
        reply["warnings"] = json!([message]);
    }

    reply
}

#[cfg(target_arch = "wasm32")]
fn save(_: &mut Session, _: &J) -> Result<J> {
    Err(bad("file.save", "the browser saves with a download"))
}

/// Cook the requested graph at full size and encode its requested outputs (`pattern` names files)
pub fn export_outputs(s: &Session, request: &ExportRequest) -> Result<Vec<Exported>> {
    let options = crate::MaterialOptions { size: request.size, ..Default::default() };
    let cooked = options.cook_outputs(s, request)?;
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
    let mut names = std::collections::HashMap::new();
    let mut planned = Vec::new();
    let dds = (request.format == "dds").then(|| materialcraft_core::GraphIndex::new(graph));
    for (id, usage, identifier, image) in materialcraft_eval::outputs(graph, cooked) {
        let Some(image) = image else { continue };

        // An unwired bridge can still supply a blank canvas preview
        if dds.as_ref().is_some_and(|index| index.incoming(id).is_empty()) {
            continue;
        }

        let file = format!("{}.{}", output_name(&request.pattern, &graph.name, &identifier, usage), request.format);
        let selected = request.includes(&identifier);
        if let Some((other, included)) = names.insert(file.to_lowercase(), (identifier.clone(), selected))
            && (selected || included)
        {
            return Err(bad(
                "file.export",
                format!("duplicate export filename `{file}` for `{other}` and `{identifier}`: use unique identifiers or a different pattern"),
            ));
        }
        if selected {
            planned.push((id, usage, identifier, image, file));
        }
    }

    if planned.is_empty() {
        let reason = if request.outputs.is_some() { "the selected outputs are not connected" } else { "the graph has no connected output nodes" };
        return Err(bad("file.export", reason));
    }

    for (id, usage, identifier, image, file) in planned {
        let precision = cooked.nodes.get(&id).map_or(graph.format, |result| result.base.format);
        let srgb = request.color_space(&identifier, usage).encodes_srgb();
        let explicit_space = request.color_spaces.contains_key(&identifier);
        let bytes = if let Some(index) = &dds {
            let output = index.node(id).ok_or_else(|| bad("file.export", format!("missing output `{identifier}`")))?;
            let fallback = request.depth.map_or(precision, Depth::output_format);
            let texture = materialcraft_formats::DdsExport::new(image, fallback).with_output(output)?;
            texture.encode(srgb && (explicit_space || !texture.is_float()))?
        } else {
            // Keep grayscale float exports scene-linear unless the caller picks a color space
            let gray_float = image.kind() == craft_texture::Kind::Gray && matches!(request.format.as_str(), "exr" | "hdr");
            let depth = request.depth.unwrap_or_else(|| Depth::from_format(precision));
            encode(image, &request.format, depth, srgb && (explicit_space || !gray_float))?
        };
        emit(Exported { file, bytes })?;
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
        let selected = crate::material_bake::selected_materialx_document(p, &file.file);
        let output = materialcraft_formats::StagedFile::write(&path, &file.bytes)?;
        if selected {
            output.check_new()?;
        }
        staged.push((path.display().to_string(), output, selected));
        Ok(())
    })?;
    let mut written = Vec::new();
    for (name, file, selected) in staged {
        if selected {
            file.publish_new().map_err(|error| bad("file.export", format!("{error}. Textures already published by this export: {}", json!(written))))?;
        } else {
            file.publish(replace)?;
        }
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

fn resource_import_command(vector: bool) -> &'static str {
    if vector { "file.importVector" } else { "file.importBitmap" }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn import_resource_file(session: &mut Session, parameters: &J, vector: bool) -> Result<J> {
    let command = resource_import_command(vector);
    let path = strp(parameters, "path").ok_or_else(|| bad(command, "`path` is required"))?;
    validate_resource_extension(path, vector)?;

    let bytes = std::fs::read(path).map_err(|error| bad(command, format!("{path}: {error}")))?;
    let file = std::path::Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or(path);
    let folder = strp(parameters, "folder").unwrap_or("Resources");
    let name = add_resource_into(session, file, bytes, strp(parameters, "name"), folder)?;

    let definition = if vector { "svg" } else { "bitmap" };
    Ok(json!({"name": name, "use": {"command": "graph.node.add", "params": {"def": definition, "params": {"resource": name}}}}))
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn import_resource_file(_: &mut Session, _: &J, vector: bool) -> Result<J> {
    Err(bad(resource_import_command(vector), "the browser imports with the file picker"))
}

fn import_bitmap(session: &mut Session, parameters: &J) -> Result<J> {
    import_resource_file(session, parameters, false)
}

pub fn validate_resource_extension(file: &str, vector: bool) -> Result<()> {
    let extension = file.rsplit_once('.').map_or("", |(_, extension)| extension).to_ascii_lowercase();
    let supported = if vector { materialcraft_formats::VECTOR_EXTENSIONS } else { materialcraft_formats::BITMAP_EXTENSIONS };
    if !supported.contains(&extension.as_str()) {
        let message = if vector { "Choose an SVG file" } else { "Choose a supported bitmap format" };
        return Err(bad(resource_import_command(vector), message));
    }

    Ok(())
}

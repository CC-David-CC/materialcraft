//! Write numbered recovery copies and retain the newest copies for each document

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use craft_atomic::{NewFilePermissions, WriteOptions};
use materialcraft_engine::core::Package;
use materialcraft_engine::formats::project::ProjectFiles;
use sha2::{Digest, Sha256};

const EXTENSION: &str = ".mcraft";
const LOCK_FILE: &str = ".recovery.lock";

/// Saved documents share history by normalized path; untitled documents use workspace-local IDs
pub(crate) fn folder(root: &Path, path: Option<&str>, workspace: u64, document: u64) -> PathBuf {
    let key = match path.filter(|path| !path.contains("://")) {
        Some(path) => format!("file-{:x}", Sha256::digest(path.as_bytes())),
        None => format!("untitled-{workspace:016x}-{document}"),
    };
    root.join(key)
}

fn copies(folder: &Path) -> io::Result<impl Iterator<Item = io::Result<(u64, OsString)>>> {
    Ok(std::fs::read_dir(folder)?.filter_map(|entry| {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => return Some(Err(error)),
        };

        let filename = entry.file_name();
        let number = filename.to_str()?.strip_suffix(EXTENSION)?.parse().ok()?;
        match entry.file_type() {
            Ok(kind) if kind.is_file() => Some(Ok((number, filename))),
            Ok(_) => None,
            Err(error) => Some(Err(error)),
        }
    }))
}

fn next_path(folder: &Path) -> io::Result<PathBuf> {
    let mut version = copies(folder)?.try_fold(0, |latest, copy| copy.map(|(number, _)| latest.max(number)))?;
    loop {
        version = version.checked_add(1).ok_or_else(|| io::Error::other("autosave versions exhausted"))?;
        let path = folder.join(format!("{version}{EXTENSION}"));

        // A directory or link can occupy a name without counting toward retention
        if path.with_extension("sidecars").try_exists()? {
            continue;
        }
        match path.symlink_metadata() {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(path),
            Err(error) => return Err(error),
            Ok(_) => continue,
        }
    }
}

fn has_recovery_footer(path: &Path) -> io::Result<bool> {
    // The recovery writer emits uncommented ZIP32 and ZIP64 end records
    const ZIP_FOOTER_BYTES: usize = 22;
    const ZIP64_FOOTER_BYTES: usize = 56;
    const ZIP64_LOCATOR_BYTES: usize = 20;
    let mut footer = [0; ZIP_FOOTER_BYTES];
    let mut file = File::open(path)?;
    if file.metadata()?.len() < ZIP_FOOTER_BYTES as u64 {
        return Ok(false);
    }

    let footer_offset = file.seek(SeekFrom::End(-(ZIP_FOOTER_BYTES as i64)))?;
    file.read_exact(&mut footer)?;
    if !footer.starts_with(b"PK\x05\x06") || !footer.ends_with(&[0, 0]) {
        return Ok(false);
    }

    let directory_size = u64::from(u32::from_le_bytes(footer[12..16].try_into().unwrap_or_default()));
    let directory_offset = u64::from(u32::from_le_bytes(footer[16..20].try_into().unwrap_or_default()));
    if directory_matches(&mut file, directory_offset, directory_size, footer_offset)? {
        return Ok(true);
    }

    let Some(zip64_offset) = footer_offset.checked_sub((ZIP64_FOOTER_BYTES + ZIP64_LOCATOR_BYTES) as u64) else {
        return Ok(false);
    };

    let mut zip64_footer = [0; ZIP64_FOOTER_BYTES];
    let mut locator = [0; ZIP64_LOCATOR_BYTES];
    file.seek(SeekFrom::Start(zip64_offset))?;
    file.read_exact(&mut zip64_footer)?;
    file.read_exact(&mut locator)?;
    if !zip64_footer.starts_with(b"PK\x06\x06") || !locator.starts_with(b"PK\x06\x07") || locator[8..16] != zip64_offset.to_le_bytes() {
        return Ok(false);
    }

    let directory_size = u64::from_le_bytes(zip64_footer[40..48].try_into().unwrap_or_default());
    let directory_offset = u64::from_le_bytes(zip64_footer[48..56].try_into().unwrap_or_default());
    directory_matches(&mut file, directory_offset, directory_size, zip64_offset)
}

fn directory_matches(file: &mut File, offset: u64, size: u64, end: u64) -> io::Result<bool> {
    // A nested ZIP in a torn copy can have a footer without pointing at the outer directory
    let mut signature = [0; 4];
    if size < signature.len() as u64 || offset.checked_add(size) != Some(end) {
        return Ok(false);
    }

    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut signature)?;
    Ok(&signature == b"PK\x01\x02")
}

fn prune(folder: &Path, keep: u32, mut remove: impl FnMut(&Path) -> io::Result<()>) -> io::Result<()> {
    let keep = keep.clamp(1, crate::state::Prefs::MAX_AUTOSAVE_VERSIONS) as usize;
    let mut newest = BTreeSet::new();

    // Retain only the newest candidates before deleting anything
    for copy in copies(folder)? {
        let copy = copy?;
        if newest.len() == keep && newest.first().is_some_and(|oldest| &copy < oldest) {
            continue;
        }

        if has_recovery_footer(&folder.join(&copy.1))? {
            newest.insert(copy);
            if newest.len() > keep {
                newest.pop_first();
            }
        }
    }

    if newest.len() < keep {
        return Ok(());
    }

    let Some(oldest) = newest.into_iter().next() else {
        return Ok(());
    };

    // A second scan lets even an oversized folder be pruned with bounded storage
    let mut first_error = None;
    for copy in copies(folder)? {
        let result = copy.and_then(|copy| {
            if copy < oldest {
                let path = folder.join(copy.1);
                if has_recovery_footer(&path)? {
                    return remove(&path);
                }
            }

            Ok(())
        });
        if let Err(error) = result
            && error.kind() != ErrorKind::NotFound
        {
            first_error.get_or_insert(error);
        }
    }

    first_error.map_or(Ok(()), Err)
}

// Leave each lock file in place so concurrent processes lock the same file.
fn lock(path: &Path) -> io::Result<File> {
    if path.symlink_metadata().is_ok_and(|meta| !meta.is_file()) {
        return Err(io::Error::other("Invalid recovery lock"));
    }

    let lock = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)?;
    lock.lock()?;
    Ok(lock)
}

const HELPER_LOCK: &str = ".recovery-helpers.lock";
// A recovery inventory contains only generated relative paths and SHA-256 digests.
const MAX_INVENTORY_BYTES: u64 = 32 << 20;
type Inventory = BTreeMap<PathBuf, [u8; 32]>;

fn sidecars(path: &Path) -> io::Result<Inventory> {
    let inventory = path.with_extension("sidecars");
    match inventory.symlink_metadata() {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_INVENTORY_BYTES => {
            let file = io::BufReader::new(File::open(inventory)?.take(MAX_INVENTORY_BYTES));
            serde_json::from_reader(file).map_err(io::Error::other)
        }
        Ok(_) => Err(io::Error::other("Invalid recovery inventory")),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(error),
    }
}

// Recovery copies occupy one directory per document, or one per document within a GPU loss.
fn recovery_folder(name: &str) -> bool {
    let hex = |value: &str, width| value.len() == width && value.bytes().all(|b| b.is_ascii_hexdigit());
    match name.split('-').collect::<Vec<_>>().as_slice() {
        ["file", hash] => hex(hash, 64),
        ["untitled", workspace, document] => hex(workspace, 16) && document.parse::<u64>().is_ok(),
        ["gpu", "loss", run] => hex(run, 16),
        _ => false,
    }
}

fn gpu_document(name: &str) -> bool {
    name.strip_prefix("document-").is_some_and(|id| id.parse::<u64>().is_ok())
}

fn package_owner(path: &Path) -> bool {
    let mut parts = path.iter();
    let Some(first) = parts.next().and_then(|part| part.to_str()).filter(|name| recovery_folder(name)) else { return false };
    if first.starts_with("gpu-loss-") && !parts.next().and_then(|part| part.to_str()).is_some_and(gpu_document) {
        return false;
    }

    parts.next().is_none()
}

/// A reopened copy can have its own document folder. Visit one inventory at a time,
/// never traversing linked folders or unpacking archives.
fn visit_sidecars(root: &Path, mut visit: impl FnMut(Inventory)) -> io::Result<()> {
    let mut inspect = |folder: &Path| -> io::Result<()> {
        for copy in copies(folder)? {
            visit(sidecars(&folder.join(copy?.1))?);
        }
        Ok(())
    };
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| recovery_folder(name)) else { continue };
        if !entry.file_type()?.is_dir() || entry.path().canonicalize()? != entry.path() {
            continue;
        }

        if name.starts_with("gpu-loss-") {
            for document in std::fs::read_dir(entry.path())? {
                let document = document?;
                if document.file_name().to_str().is_some_and(gpu_document)
                    && document.file_type()?.is_dir()
                    && document.path().canonicalize()? == document.path()
                {
                    inspect(&document.path())?;
                }
            }
        } else {
            inspect(&entry.path())?;
        }
    }
    Ok(())
}

fn package_directory(name: &Path) -> Option<&Path> {
    let folder = name.parent()?;
    let directory = if folder.ends_with("resources") { folder.parent()? } else { folder };
    let hash = directory.file_name()?.to_str()?;
    if hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }

    directory.parent()?.ends_with("resources/packages").then_some(directory)
}

fn remove_copy(root: &Path, archive: &Path, remove: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    let mut unused = sidecars(archive)?;
    if unused.is_empty() {
        return remove();
    }

    // Another document may be registering a reference to this version's helpers.
    // Keep the archive and inventory discoverable until we hold the shared lock.
    let root = root.canonicalize()?;
    let _lock = lock(&root.join(HELPER_LOCK))?;
    remove()?;
    visit_sidecars(&root, |retained| unused.retain(|path, _| !retained.contains_key(path)))?;
    for (name, expected) in unused {
        // An edited inventory cannot authorize deletion outside a generated package tree.
        let Some(directory) = package_directory(&name) else { continue };
        let Some(owner) = directory.ancestors().nth(3) else { continue };
        if !package_owner(owner) || name.file_name().is_none_or(|file| file.to_string_lossy().contains(['\\', ':'])) {
            continue;
        }

        let path = root.join(&name);
        if !path.try_exists()? || path.canonicalize()? != path {
            continue;
        }

        let mut digest = Sha256::new();
        std::io::copy(&mut File::open(&path)?, &mut digest)?;
        if <[u8; 32]>::from(digest.finalize()) != expected {
            continue;
        }

        std::fs::remove_file(&path)?;
        let directory = root.join(directory);
        let _ = std::fs::remove_dir(directory.join("resources"));
        let _ = std::fs::remove_dir(directory);
    }
    std::fs::remove_file(archive.with_extension("sidecars"))
}

pub(crate) fn save(root: &Path, folder: &Path, package: &Package, keep: u32) -> io::Result<()> {
    let files = ProjectFiles::build(package, "autosave.mcraft", true).map_err(io::Error::other)?;
    std::fs::create_dir_all(folder)?;
    let _lock = lock(&folder.join(LOCK_FILE))?;
    let path = next_path(folder)?;

    // Only snapshots that use private recovery files need to coordinate across documents.
    let options = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private);
    let mut helper_lock = None;
    let dependencies = package.dependencies.keys().filter_map(|path| package_directory(Path::new(path))).collect::<BTreeSet<_>>();
    if !files.sidecars.is_empty() || !dependencies.is_empty() {
        let root = root.canonicalize()?;
        let folder = folder.canonicalize()?;
        let relative = folder.strip_prefix(&root).map_err(io::Error::other)?;
        let mut referenced = dependencies.iter().filter_map(|path| path.strip_prefix(&root).ok().map(Path::to_owned)).collect::<BTreeSet<_>>();
        if !files.sidecars.is_empty() || !referenced.is_empty() {
            helper_lock = Some(lock(&root.join(HELPER_LOCK))?);
            let mut names = Inventory::new();
            for (name, bytes) in &files.sidecars {
                let key = relative.join(name);
                if let Some(directory) = package_directory(&key) {
                    referenced.insert(directory.to_owned());
                }

                // Files that predate autosave are not ours to delete.
                if !folder.join(name).try_exists()? {
                    names.insert(key, Sha256::digest(bytes.as_slice()).into());
                }
            }

            // Claim the entire package set, including its resources, for every version using it.
            visit_sidecars(&root, |owned| {
                names.extend(owned.into_iter().filter(|(name, _)| package_directory(name).is_some_and(|directory| referenced.contains(directory))));
            })?;
            if !names.is_empty() {
                let bytes = serde_json::to_vec(&names).map_err(io::Error::other)?;
                if bytes.len() as u64 > MAX_INVENTORY_BYTES {
                    return Err(io::Error::other("Recovery inventory too large"));
                }

                options.atomic_write(&path.with_extension("sidecars"), &bytes)?;
            }
        }
    }

    let result = files.write_archive_with_options(&path, options);
    drop(helper_lock);
    if let Err(error) = result {
        remove_copy(root, &path, || Ok(()))?;
        return Err(io::Error::other(error));
    }

    prune(folder, keep, |path| remove_copy(root, path, || std::fs::remove_file(path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_keeps_external_links_and_extracts_legacy_private_packages() {
        use materialcraft_engine::{
            Session,
            core::{Graph, GraphInstance},
            file_cmds, formats,
        };

        let dir = tempfile::tempdir().unwrap();
        let folder = folder(dir.path(), None, 1, 1);
        let external = dir.path().join("external.sbs");
        let mut helper = Package::new("Helper");
        helper.graphs.push(Graph::new("Source"));
        std::fs::write(&external, formats::sbs::write_sbs(&helper).unwrap()).unwrap();
        let private = "mcraft://legacy!/private.sbs";
        let mut project = Package::new("Project");
        project.dependencies.insert(private.to_owned(), std::sync::Arc::new(helper));
        let mut graph = Graph::new("Surface");
        for package in [private.to_owned(), external.canonicalize().unwrap().to_string_lossy().into_owned()] {
            let id = graph.add_node("graph_instance", [0.0; 2]);
            graph.node_mut(id).unwrap().instance = Some(GraphInstance {
                label: String::new(),
                package,
                graph: "Source".into(),
                inputs: Vec::new(),
                outputs: Vec::new(),
                defaults: Default::default(),
            });
        }
        project.graphs.push(graph);

        save(dir.path(), &folder, &project, 1).unwrap();
        let archive = folder.join("1.mcraft");
        let mut restored = Session::new(Package::new("Initial"));
        file_cmds::open_file(&mut restored, archive.to_str().unwrap()).unwrap();

        assert!(restored.load_warnings.is_empty(), "{:?}", restored.load_warnings);
        let links: Vec<_> = restored.graph().unwrap().instances().map(|instance| Path::new(&instance.package)).collect();
        assert_eq!(links.len(), 2);
        assert!(links.contains(&external.canonicalize().unwrap().as_path()));
        assert!(links.iter().any(|link| link.is_file() && link.starts_with(folder.canonicalize().unwrap())));
        assert_eq!(formats::project::unpack(&std::fs::read(archive).unwrap()).unwrap().files.len(), 1);

        let extracted = links.into_iter().find(|path| path.starts_with(folder.canonicalize().unwrap())).unwrap();
        save(dir.path(), &folder, &project, 1).unwrap();
        assert!(extracted.is_file(), "a retained version still references the same package");
        save(dir.path(), &folder, &restored.pkg, 1).unwrap();
        assert!(extracted.is_file(), "the reopened recovery still links to its extracted package");

        let other = super::folder(dir.path(), restored.path.as_deref(), 1, 2);
        assert_ne!(folder, other);
        save(dir.path(), &other, &restored.pkg, 1).unwrap();
        save(dir.path(), &folder, &Package::new("Empty"), 1).unwrap();
        let mut reopened = Session::new(Package::new("Initial"));
        file_cmds::open_file(&mut reopened, other.join("1.mcraft").to_str().unwrap()).unwrap();
        assert!(reopened.load_warnings.is_empty(), "{:?}", reopened.load_warnings);
        assert!(reopened.graph().unwrap().instances().any(|instance| Path::new(&instance.package) == extracted));
        assert!(!other.join("resources").exists(), "the second recovery should reuse the same package");

        save(dir.path(), &other, &Package::new("Empty"), 1).unwrap();
        assert!(!extracted.parent().unwrap().exists());
        assert!(external.is_file());
    }

    #[test]
    fn retention_keeps_distinct_packages_and_ignores_directories() {
        let root = tempfile::tempdir().unwrap();
        let wood = Package::new("Wood");
        let first = folder(root.path(), Some("/first/wood.sbs"), 1, 0);
        let second = folder(root.path(), Some("/second/wood.sbs"), 1, 1);
        let untitled = folder(root.path(), None, 1, 0);
        assert_ne!(untitled, folder(root.path(), None, 2, 0));
        assert_ne!(untitled, folder(root.path(), None, 1, 1));
        assert_eq!(first, folder(root.path(), Some("/first/wood.sbs"), 2, 1));

        for _ in 0..5 {
            save(root.path(), &first, &wood, 2).unwrap();
        }
        save(root.path(), &second, &wood, 1).unwrap();
        std::fs::create_dir(first.join("99.mcraft")).unwrap();
        std::fs::rename(first.join("4.mcraft"), first.join("04.mcraft")).unwrap();
        save(root.path(), &first, &wood, 2).unwrap();

        assert!(!first.join("04.mcraft").exists());
        assert!(first.join("5.mcraft").is_file());
        assert!(first.join("6.mcraft").is_file());
        assert!(first.join("99.mcraft").is_dir());
        assert!(second.join("1.mcraft").is_file());
        let archive = std::fs::read(first.join("6.mcraft")).unwrap();
        assert!(materialcraft_engine::formats::project::read(&archive, "autosave.mcraft").is_ok());
    }

    #[test]
    fn an_occupied_version_name_does_not_block_recovery() {
        let root = tempfile::tempdir().unwrap();
        let occupied = root.path().join("1.mcraft");
        std::fs::create_dir(&occupied).unwrap();

        save(root.path(), root.path(), &Package::new("Wood"), 1).unwrap();

        assert!(occupied.is_dir());
        let bytes = std::fs::read(root.path().join("2.mcraft")).unwrap();
        assert!(materialcraft_engine::formats::project::read(&bytes, "autosave.mcraft").is_ok());
    }

    #[test]
    fn simultaneous_writes_publish_distinct_versions() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path();
        let barrier = std::sync::Barrier::new(4);

        std::thread::scope(|scope| {
            for number in 0..4 {
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    let mut package = Package::new("Same filename");
                    package.graphs.push(materialcraft_engine::core::Graph::new(&format!("Graph {number}")));
                    save(folder, folder, &package, 4).unwrap();
                });
            }
        });

        let mut names = Vec::new();
        for copy in copies(folder).unwrap() {
            let (_, filename) = copy.unwrap();
            let archive = std::fs::read(folder.join(filename)).unwrap();
            names.push(materialcraft_engine::formats::project::read(&archive, "autosave.mcraft").unwrap().pkg.graphs[0].name.clone());
        }

        names.sort_unstable();
        assert_eq!(names, ["Graph 0", "Graph 1", "Graph 2", "Graph 3"]);
    }

    #[test]
    fn a_truncated_legacy_copy_does_not_displace_a_complete_version() {
        let root = tempfile::tempdir().unwrap();
        let package = Package::new("Wood");
        save(root.path(), root.path(), &package, 2).unwrap();
        let first = root.path().join("1.mcraft");
        let archive = std::fs::read(&first).unwrap();
        let incomplete = root.path().join("2.mcraft");
        std::fs::write(&incomplete, &archive[..archive.len() / 2]).unwrap();
        let embedded = root.path().join("3.mcraft");
        std::fs::write(&embedded, [&archive[..archive.len() / 2], &archive].concat()).unwrap();

        save(root.path(), root.path(), &package, 2).unwrap();

        assert_eq!(std::fs::read(first).unwrap(), archive);
        assert!(incomplete.is_file());
        assert!(embedded.is_file());
        let latest = std::fs::read(root.path().join("4.mcraft")).unwrap();
        assert!(materialcraft_engine::formats::project::read(&latest, "autosave.mcraft").is_ok());
    }

    #[test]
    fn zip64_end_records_are_accepted() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("1.mcraft");
        std::fs::write(&path, craft_zip::zip64_entry_count_sample(1)).unwrap();

        assert!(has_recovery_footer(&path).unwrap());
    }

    #[test]
    fn pruning_continues_after_a_deletion_error() {
        let root = tempfile::tempdir().unwrap();
        let package = Package::new("Wood");
        for _ in 0..4 {
            save(root.path(), root.path(), &package, 4).unwrap();
        }

        let error = prune(root.path(), 1, |path| {
            if path.ends_with("1.mcraft") {
                return Err(io::Error::new(ErrorKind::PermissionDenied, "injected deletion denial"));
            }

            std::fs::remove_file(path)
        })
        .unwrap_err();

        assert_eq!(error.kind(), ErrorKind::PermissionDenied);
        assert!(root.path().join("1.mcraft").is_file());
        assert!(!root.path().join("2.mcraft").exists());
        assert!(!root.path().join("3.mcraft").exists());
        assert!(root.path().join("4.mcraft").is_file());
    }
}

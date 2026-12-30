//! Resolve the portable SBS library alias against the application's asset directory.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeSet;

include!(concat!(env!("OUT_DIR"), "/sbs_assets.rs"));

/// Shared fallback for missing SBS font resources; supplied by the optional craft-fonts build input.
pub const FALLBACK_FONT: &str = "sbs://resources/LiberationMono-Regular.ttf";

fn is_shared_font_asset(relative: &str) -> bool {
    matches!(relative, "resources/LiberationMono-Regular.ttf" | "resources/OFL-LiberationMono.txt")
}

/// Validate alias paths before joining a filesystem root. No package may escape the library.
pub fn relative_path(uri: &str) -> Result<&str, String> {
    craft_sbs::uri::relative_path(uri)
}

/// Resolve a package-relative resource or dependency without leaving the library root.
pub fn resolve(owner: &str, reference: &str) -> Result<String, String> {
    craft_sbs::uri::resolve(owner, reference)
}

/// The native asset root may be configured for installations with a separate data directory.
#[cfg(not(target_arch = "wasm32"))]
pub fn root() -> std::path::PathBuf {
    if let Some(root) = std::env::var_os("MATERIALCRAFT_SBS_DIR") {
        return root.into();
    }

    installed_assets().filter(|dir| dir.join("sbs").is_dir()).unwrap_or_else(source_assets).join("sbs")
}

#[cfg(not(target_arch = "wasm32"))]
fn installed_assets() -> Option<std::path::PathBuf> {
    std::env::current_exe().ok().map(|exe| exe.with_file_name("assets"))
}

#[cfg(not(target_arch = "wasm32"))]
fn source_assets() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

/// App-owned assets remain protected even when a separate user library is configured.
#[cfg(not(target_arch = "wasm32"))]
pub fn is_app_asset(path: &std::path::Path) -> bool {
    // Atomic saves replace the directory entry and can create missing directories
    let directory = path.ancestors().skip(1).find_map(|ancestor| {
        let directory = if ancestor.as_os_str().is_empty() { std::path::Path::new(".") } else { ancestor };
        directory.canonicalize().ok()
    });
    let target = path.canonicalize().ok();

    installed_assets()
        .into_iter()
        .chain([source_assets()])
        .filter_map(|root| root.canonicalize().ok())
        .any(|root| directory.iter().chain(&target).any(|location| location.starts_with(&root)))
}

/// A canonical library location, including a new filename beneath an existing library folder.
#[cfg(not(target_arch = "wasm32"))]
pub fn contains_file(path: &std::path::Path) -> bool {
    let Ok(root) = root().canonicalize() else { return false };

    if let Ok(file) = path.canonicalize() {
        return file.starts_with(root);
    }

    path.parent().and_then(|parent| parent.canonicalize().ok()).is_some_and(|parent| parent.starts_with(root))
}

/// Package links always use the SBS spelling, independent of the storage format.
#[cfg(not(target_arch = "wasm32"))]
fn package_alias(relative: &str) -> Option<String> {
    let (stem, extension) = relative.rsplit_once('.')?;
    if extension.eq_ignore_ascii_case(crate::project::EXT) {
        Some(format!("sbs://{stem}.sbs"))
    } else if extension.eq_ignore_ascii_case("sbs") {
        Some(format!("sbs://{relative}"))
    } else {
        None
    }
}

/// Resolve storage before checking the canonical target. A broken or escaping archive must
/// fail the read instead of silently selecting a different package.
#[cfg(not(target_arch = "wasm32"))]
pub fn disk_path(root: &std::path::Path, uri: &str) -> Result<std::path::PathBuf, String> {
    disk_path_with(root, uri, mixed_case_archive)
}

#[cfg(not(target_arch = "wasm32"))]
fn disk_path_with(
    root: &std::path::Path,
    uri: &str,
    find_variant: impl FnOnce(&std::path::Path) -> Option<std::path::PathBuf>,
) -> Result<std::path::PathBuf, String> {
    let relative = relative_path(uri)?;
    let mut file = root.join(relative);
    if file.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("sbs")) {
        let archive = file.with_extension(crate::project::EXT);
        if matches!(archive.symlink_metadata(), Err(error) if error.kind() == std::io::ErrorKind::NotFound) {
            if let Some(archive) = find_variant(&archive) {
                file = archive;
            }
        } else {
            file = archive;
        }
    }

    let file = file.canonicalize().map_err(|error| format!("Missing library asset {uri}: {error}"))?;
    if !file.starts_with(root) {
        return Err("SBS library symlink escapes its asset directory".into());
    }

    Ok(file)
}

#[cfg(not(target_arch = "wasm32"))]
fn mixed_case_archive(archive: &std::path::Path) -> Option<std::path::PathBuf> {
    let directory = archive.parent()?;
    let variants = archive_variants(directory);
    variants.get(archive.file_stem()?).map(|name| directory.join(name))
}

#[cfg(not(target_arch = "wasm32"))]
fn archive_variants(directory: &std::path::Path) -> std::collections::BTreeMap<std::ffi::OsString, std::ffi::OsString> {
    let Ok(entries) = std::fs::read_dir(directory) else { return std::collections::BTreeMap::new() };

    let mut variants = std::collections::BTreeMap::new();

    // Prefer the canonical spelling above and break case-variant ties deterministically
    for entry in entries.flatten() {
        let name = entry.file_name();
        let path = std::path::Path::new(&name);
        if let Some(stem) = path.file_stem()
            && path.extension().is_some_and(|ext| ext != crate::project::EXT && ext.eq_ignore_ascii_case(crate::project::EXT))
        {
            let chosen = variants.entry(stem.to_owned()).or_insert_with(|| name.clone());
            if name < *chosen {
                *chosen = name;
            }
        }
    }

    variants
}

/// Return a portable package link for an unchanged bundled file beneath the canonical library root.
#[cfg(not(target_arch = "wasm32"))]
pub fn bundled_package_uri(canonical_root: &std::path::Path, path: &std::path::Path) -> Option<String> {
    use std::io::Read;

    if !path.is_absolute() {
        return None;
    }

    let file = path.canonicalize().ok()?;
    let relative = file.strip_prefix(canonical_root).ok()?.to_str()?.replace('\\', "/");
    let uri = package_alias(&relative)?;
    if disk_path(canonical_root, &uri).ok()? != file {
        return None;
    }

    BUNDLED.binary_search(&uri.as_str()).ok()?;

    // A locally edited package at a shipped path must keep its disk identity
    let mut file = std::fs::File::open(file).ok()?;
    let expected = read_embedded(&relative).ok()?;
    if file.metadata().ok()?.len() != expected.len() as u64 {
        return None;
    }

    let mut buffer = [0; 8192];
    for chunk in expected.chunks(buffer.len()) {
        let actual = buffer.get_mut(..chunk.len())?;
        file.read_exact(actual).ok()?;
        if actual != chunk {
            return None;
        }
    }

    (file.read(&mut buffer).ok()? == 0).then_some(uri)
}

/// Read a validated library alias from the configured directory or the embedded fallback.
pub fn read(uri: &str) -> Result<Vec<u8>, String> {
    #[cfg(not(target_arch = "wasm32"))]
    return read_native(uri, disk_path);

    #[cfg(target_arch = "wasm32")]
    read_embedded_alias(relative_path(uri)?)
}

/// Read a batch of library packages with one case-variant scan per directory.
pub fn package_reader() -> impl Fn(&str) -> Result<Vec<u8>, String> + Sync {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let locate = package_locator();
        move |uri: &str| read_native(uri, &locate)
    }

    #[cfg(target_arch = "wasm32")]
    read
}

/// Resolve a batch of package paths without rescanning a directory for each loose SBS file.
#[cfg(not(target_arch = "wasm32"))]
pub fn package_locator() -> impl Fn(&std::path::Path, &str) -> Result<std::path::PathBuf, String> + Sync {
    let variants = std::sync::Mutex::new(std::collections::BTreeMap::new());
    move |root, uri| {
        disk_path_with(root, uri, |archive| {
            let directory = archive.parent()?;
            let mut variants = variants.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let names = variants.entry(directory.to_path_buf()).or_insert_with(|| archive_variants(directory));
            names.get(archive.file_stem()?).map(|name| directory.join(name))
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn missing_starter_component(root: &std::path::Path, relative: &str) -> bool {
    if !relative.starts_with("components/starter_") || !relative.ends_with(".sbs") {
        return false;
    }

    // Broken links and inaccessible files must still fail through the ordinary library lookup
    let missing = |file: &std::path::Path| matches!(file.symlink_metadata(), Err(error) if error.kind() == std::io::ErrorKind::NotFound);
    let xml = root.join(relative);
    let archive = xml.with_extension(crate::project::EXT);
    missing(&archive) && missing(&xml) && mixed_case_archive(&archive).is_none()
}

#[cfg(not(target_arch = "wasm32"))]
fn read_native(uri: &str, locate: impl FnOnce(&std::path::Path, &str) -> Result<std::path::PathBuf, String>) -> Result<Vec<u8>, String> {
    let relative = relative_path(uri)?;
    let root = root();

    // An installation with a separate library can still use the built-in graph starters
    if is_shared_font_asset(relative) || missing_starter_component(&root, relative) {
        return read_embedded_alias(relative);
    }

    if root.exists() || std::env::var_os("MATERIALCRAFT_SBS_DIR").is_some() {
        let root = root.canonicalize().map_err(|error| error.to_string())?;
        return std::fs::read(locate(&root, uri)?).map_err(|error| error.to_string());
    }

    read_embedded_alias(relative)
}

fn read_embedded_alias(relative: &str) -> Result<Vec<u8>, String> {
    // This face lives in craft-fonts and has no loose SBS library path
    if is_shared_font_asset(relative) {
        return read_embedded(relative).map_err(|error| format!("{error}; build with CRAFT_FONTS_DIR containing Liberation Mono Regular"));
    }

    if let Some(stem) = relative.strip_suffix(".sbs") {
        return read_embedded(&format!("{stem}.mcraft"));
    }

    read_embedded(relative)
}

/// Library files that the browser build downloads from beside the wasm instead of embedding
/// them, as paths below the library root (`resources/…`). Empty on native builds.
pub fn external_assets() -> &'static [&'static str] {
    EXTERNAL_ASSETS
}

/// The largest library asset read into memory, embedded or downloaded
const MAX_ASSET_BYTES: usize = 256 << 20;

/// The downloaded [`external_assets`], filled once by the web app's startup.
static DOWNLOADED: std::sync::RwLock<std::collections::BTreeMap<String, Vec<u8>>> = std::sync::RwLock::new(std::collections::BTreeMap::new());

/// Supply the bytes of one downloaded [`external_assets`] file.
pub fn install(relative: &str, bytes: Vec<u8>) -> Result<(), String> {
    if !EXTERNAL_ASSETS.contains(&relative) {
        return Err(format!("sbs://{relative} is not a downloadable library asset"));
    }

    if bytes.len() > MAX_ASSET_BYTES {
        return Err("downloaded library asset exceeds 256 MiB".into());
    }

    DOWNLOADED.write().unwrap_or_else(std::sync::PoisonError::into_inner).insert(relative.into(), bytes);

    Ok(())
}

fn read_downloaded(relative: &str) -> Result<Vec<u8>, String> {
    if let Some(bytes) = DOWNLOADED.read().unwrap_or_else(std::sync::PoisonError::into_inner).get(relative) {
        return Ok(bytes.clone());
    }

    if EXTERNAL_ASSETS.contains(&relative) {
        return Err(format!("Library asset sbs://{relative} has not downloaded"));
    }

    Err(format!("Missing library asset sbs://{relative}"))
}

/// Compressed assets keep installed and browser builds independent of the source checkout.
fn read_embedded(relative: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let Ok(index) = EMBEDDED_ASSETS.binary_search_by_key(&relative, |(name, _, _)| *name) else {
        return read_downloaded(relative);
    };

    let (_, compressed, size) = EMBEDDED_ASSETS.get(index).ok_or("invalid bundled asset index")?;
    if *size > MAX_ASSET_BYTES {
        return Err("bundled asset exceeds 256 MiB".into());
    }

    let mut bytes = Vec::new();
    flate2::read::DeflateDecoder::new(*compressed).take(*size as u64 + 1).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
    if bytes.len() != *size {
        return Err("bundled asset has an invalid decompressed length".into());
    }

    Ok(bytes)
}

/// Bounds for scanning the library folder: how deep, and how many packages
#[cfg(not(target_arch = "wasm32"))]
const MAX_DEPTH: usize = 6;
#[cfg(not(target_arch = "wasm32"))]
const MAX_FILES: usize = 2048;

/// Every node library package as a sorted `sbs://` path. The app's graph starters have a
/// separate catalog. When there is no library folder, use the bundled packages.
pub fn files() -> Vec<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let root = root();
        if root.is_dir() {
            let mut found = BTreeSet::new();
            scan(&root, "", 0, &mut found);
            return found.into_iter().collect();
        }
    }

    BUNDLED.iter().map(|uri| uri.to_string()).collect()
}

/// Discover packages in deterministic order within the depth and file limits.
#[cfg(not(target_arch = "wasm32"))]
fn scan(directory: &std::path::Path, prefix: &str, depth: usize, found: &mut BTreeSet<String>) {
    let Ok(entries) = std::fs::read_dir(directory) else { return };

    let mut entries: Vec<_> = entries.flatten().filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.file_type().ok()?))).collect();
    entries.sort_unstable_by(|left, right| left.0.cmp(&right.0));

    // An archive shadows every loose extension spelling with the same stem
    let archives: BTreeSet<_> = entries
        .iter()
        .filter(|(_, kind)| kind.is_file())
        .filter_map(|(name, _)| name.rsplit_once('.'))
        .filter_map(|(stem, extension)| extension.eq_ignore_ascii_case(crate::project::EXT).then_some(stem))
        .collect();

    for (name, kind) in &entries {
        if found.len() >= MAX_FILES {
            return;
        }

        // Skip symlinks during discovery and validate the canonical target on read
        if kind.is_dir() && depth < MAX_DEPTH && !name.ends_with(".resources") && !name.starts_with('.') {
            // A user library may have its own folder with this name
            if depth == 0 && name == "starters" && is_app_asset(&directory.join(name)) {
                continue;
            }

            scan(&directory.join(name), &format!("{prefix}{name}/"), depth + 1, found);
        } else if kind.is_file()
            && !name.rsplit_once('.').is_some_and(|(stem, extension)| extension.eq_ignore_ascii_case("sbs") && archives.contains(stem))
            && let Some(uri) = package_alias(&format!("{prefix}{name}"))
            && relative_path(&uri).is_ok()
        {
            found.insert(uri);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn discovered_alias_loads_mixed_case_archive_before_loose_sbs() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let archive = root.join("sample.McRaFt");
        let loose = root.join("sample.sbs");
        std::fs::write(&archive, b"archive").unwrap();
        std::fs::write(&loose, b"loose").unwrap();
        let mut aliases = BTreeSet::new();

        scan(&root, "", 0, &mut aliases);

        assert_eq!(aliases.len(), 1);
        let alias = aliases.first().unwrap();
        assert_eq!(disk_path(&root, alias).unwrap(), archive);

        std::fs::remove_file(archive).unwrap();

        assert_eq!(disk_path(&root, alias).unwrap(), loose);
    }

    #[test]
    fn an_uppercase_loose_extension_does_not_duplicate_an_archive() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let archive = root.join("sample.mcraft");
        let loose = root.join("sample.SBS");
        std::fs::write(&archive, b"archive").unwrap();
        std::fs::write(&loose, b"loose").unwrap();
        let mut aliases = BTreeSet::new();

        scan(&root, "", 0, &mut aliases);

        assert_eq!(aliases.len(), 1);
        assert!(aliases.contains("sbs://sample.sbs"));
        assert_eq!(disk_path(&root, aliases.first().unwrap()).unwrap(), archive);

        std::fs::remove_file(archive).unwrap();
        aliases.clear();
        scan(&root, "", 0, &mut aliases);

        assert_eq!(aliases.len(), 1);
        assert_eq!(disk_path(&root, aliases.first().unwrap()).unwrap(), loose);
    }

    #[test]
    fn the_scan_limit_counts_distinct_package_aliases() {
        let directory = tempfile::tempdir().unwrap();
        for file in ["a.mcraft", "a.sbs", "b.sbs"] {
            std::fs::write(directory.path().join(file), b"package").unwrap();
        }
        let mut aliases: BTreeSet<_> = (0..MAX_FILES - 2).map(|index| format!("sbs://existing-{index}.sbs")).collect();

        scan(directory.path(), "", 0, &mut aliases);

        assert!(aliases.contains("sbs://b.sbs"));
    }

    #[test]
    fn a_user_library_can_still_supply_a_package_under_starters() {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().join("starters");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("custom.mcraft"), b"package").unwrap();
        let mut aliases = BTreeSet::new();

        scan(directory.path(), "", 0, &mut aliases);

        assert!(aliases.contains("sbs://starters/custom.sbs"));
    }

    /// The shipped fallback preserves the exact SBS and resource bytes.
    #[test]
    fn embedded_library_contains_every_disk_asset() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/sbs");
        for (relative, _, _) in EMBEDDED_ASSETS {
            if is_shared_font_asset(relative) {
                assert_eq!(read(&format!("sbs://{relative}")).unwrap(), read_embedded(relative).unwrap());

                continue;
            }

            assert_eq!(read_embedded(relative).unwrap(), std::fs::read(root.join(relative)).unwrap(), "{relative}");
        }
    }

    /// Only the listed browser downloads are accepted, and native builds embed everything instead.
    #[test]
    fn only_listed_library_assets_can_be_installed() {
        assert!(install("functions.sbs", b"<package/>".to_vec()).is_err());
        assert!(install("../outside.png", Vec::new()).is_err());
        assert!(external_assets().is_empty(), "native builds embed every library asset");
        assert!(read_embedded("resources/not-in-the-library.png").unwrap_err().contains("Missing library asset"));
    }

    /// Discovered packages have unique valid aliases and the embedded fallback is present.
    #[test]
    fn the_library_lists_every_package_once_and_bundles_a_fallback() {
        let files = files();
        for uri in BUNDLED {
            assert!(files.iter().any(|file| file == uri), "{uri} in {files:?}");
            let disk = read(uri).unwrap();
            assert!(!disk.is_empty());
            let embedded = read_embedded_alias(relative_path(uri).unwrap()).unwrap();
            assert_eq!(disk, embedded, "{uri}");
            assert!(crate::project::is_archive(&embedded), "{uri}");
        }
        let mut unique = files.clone();
        unique.dedup();

        assert_eq!(unique, files);
        assert!(files.iter().all(|file| relative_path(file).is_ok() && file.ends_with(".sbs")));
    }
}

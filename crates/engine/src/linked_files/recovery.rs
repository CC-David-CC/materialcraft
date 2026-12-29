use materialcraft_core::Package;
use materialcraft_formats::project::link_recovery;
use std::{collections::BTreeMap, path::Path, sync::Arc};

fn external_package(path: &str) -> bool {
    !path.contains("://")
        && path.rsplit_once('.').is_some_and(|(_, ext)| {
            ext.eq_ignore_ascii_case(materialcraft_formats::sbs::SBS_EXT) || ext.eq_ignore_ascii_case(materialcraft_formats::project::EXT)
        })
}

/// A portable alias may have a project-local override. Always use the caller's directory,
/// never the process directory or the directory of an unrelated package in the session.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn local_packages(owner: &str, alias: &str, library_root: &std::cell::OnceCell<Option<std::path::PathBuf>>) -> Option<[std::path::PathBuf; 2]> {
    if !alias.starts_with("sbs://") {
        return None;
    }

    let owner = owner.strip_prefix("mcraft://").and_then(|member| member.rsplit_once("!/")).map_or(owner, |(archive, _)| archive);
    if !external_package(owner) {
        return None;
    }

    let relative = materialcraft_formats::sbs::library::relative_path(alias).ok()?;
    if !external_package(relative) {
        return None;
    }

    let folder = Path::new(owner).parent()?;

    // A file opened directly from its catalog directory shares the live library identity
    let root = library_root.get_or_init(|| materialcraft_formats::sbs::library::root().canonicalize().ok());
    if root.as_ref().is_some_and(|root| root.join(relative).parent() == Some(folder)) {
        return None;
    }

    let file = folder.join(Path::new(relative).file_name()?);
    Some([file.with_extension(materialcraft_formats::project::EXT), file.with_extension(materialcraft_formats::sbs::SBS_EXT)])
}

/// A caller may have moved with its source, or the source may have been converted between project formats.
pub(super) fn candidates(owner: &str, missing: &str) -> Vec<String> {
    if !external_package(owner) || !external_package(missing) {
        return Vec::new();
    }

    let Some(folder) = Path::new(owner).parent() else { return Vec::new() };
    let Some(leaf) = missing.rsplit(['/', '\\']).next() else { return Vec::new() };
    let sibling = folder.join(leaf);
    let extension = if crate::file_cmds::is_mcraft(missing) { materialcraft_formats::sbs::SBS_EXT } else { materialcraft_formats::project::EXT };
    let converted = sibling.with_extension(extension);
    [sibling, converted]
        .into_iter()
        .filter_map(|path| {
            let candidate = path.to_str()?;
            (candidate != missing && candidate != owner).then(|| candidate.to_owned())
        })
        .collect()
}

pub(super) fn is_library_storage(reference: &str, target: &str) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let file = Path::new(target);
        Path::new(reference).with_extension(materialcraft_formats::project::EXT) == file && materialcraft_formats::sbs::library::contains_file(file)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (reference, target);
        false
    }
}

pub(super) fn reconnect(
    caller: &Package,
    sources: &BTreeMap<String, Arc<Package>>,
    moved: &BTreeMap<String, String>,
    warnings: &mut Vec<String>,
) -> Option<Package> {
    let resolved = moved.keys().any(|path| path.starts_with("sbs://")).then(|| {
        let mut resolved = caller.clone();
        super::apply_aliases(&mut resolved, moved);
        resolved
    });
    link_recovery::reconnect(
        resolved.as_ref().unwrap_or(caller),
        moved,
        |file| {
            if !external_package(file) {
                return None;
            }

            sources.get(file).map(AsRef::as_ref)
        },
        warnings,
    )
}

use crate::{
    Result, Session, cmd,
    commands::{CommandSpec, bad, has_package},
};
use serde_json::{Value, json};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "file.reload",
            "Reload package",
            [],
            None,
            "{discard?: bool} reloads the current package; unsaved changes require explicit discard",
            |session| { reload_path(session).map(|_| ()).ok_or_else(|| "the package has no file to reload".into()) },
            reload
        ),
        cmd!(
            "file.saveCopyAs",
            "Save a copy as...",
            [],
            None,
            "{path} writes a .mcraft (default) or .sbs copy without changing the current path or saved state",
            has_package,
            save_copy
        ),
    ]
}

/// An incomplete archive can be re-read after repair without granting in-place save.
fn reload_path(session: &Session) -> Option<&str> {
    session.path.as_deref().or(session.recovery_origin.as_deref())
}

fn reload(session: &mut Session, parameters: &Value) -> Result<Value> {
    if session.modified && parameters.get("discard").and_then(Value::as_bool) != Some(true) {
        return Err(bad("file.reload", "save the package or explicitly discard its edits"));
    }

    let path = reload_path(session).map(str::to_owned).ok_or_else(|| bad("file.reload", "the package has no file to reload"))?;
    let bytes = read_package(&path)?;
    let linked = crate::file_cmds::linked_files(&path);
    let mut read = crate::file_cmds::read_package_bytes(&bytes, &path, &linked)?;
    let safe_path = read.warnings.is_empty().then_some(path.clone());
    let recovery_namespace = crate::file_cmds::isolate_recovered_archive(&mut read, &bytes, &path);
    let changed = session.reload_file_links(&mut read, &path, recovery_namespace.as_deref().unwrap_or(&path));

    crate::file_cmds::replace_package(session, read.pkg, safe_path);
    if session.path.is_none() {
        session.recovery_origin = Some(path);
    }

    for warning in &read.warnings {
        session.warn(warning.clone());
    }
    session.load_warnings = read.warnings;
    session.refresh_links_from(changed);
    session.modified = false;

    Ok(json!({"path": session.path, "warnings": session.load_warnings}))
}

fn read_package(path: &str) -> Result<Vec<u8>> {
    if path.starts_with("sbs://") {
        return materialcraft_formats::sbs::library::read(path).map_err(|error| bad("file.reload", error));
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        std::fs::read(path).map_err(|error| bad("file.reload", error.to_string()))
    }
    #[cfg(target_arch = "wasm32")]
    Err(bad("file.reload", "reopen local browser files with the file picker"))
}

#[cfg(not(target_arch = "wasm32"))]
fn save_copy(session: &mut Session, parameters: &Value) -> Result<Value> {
    let path = crate::commands::strp(parameters, "path")
        .filter(|path| !path.trim().is_empty())
        .ok_or_else(|| bad("file.saveCopyAs", "a nonempty path is required"))?;
    let occupied = || bad("file.saveCopyAs", "choose a local file that is not already open");
    let path = crate::file_cmds::checked_local_save_path(session, &crate::file_cmds::package_path(path)).map_err(|_| occupied())?;
    if path.contains("://") || session.file_identity(session.document_id).is_some_and(|open| crate::document_path::normalize(open) == path) {
        return Err(occupied());
    }

    let (bytes, dependency_paths) = crate::file_cmds::write_package_with_dependency_paths_at(session, &path)?;
    session.record_saved_copy(&path, dependency_paths);

    Ok(crate::file_cmds::save_result(session, &path, bytes))
}

#[cfg(target_arch = "wasm32")]
fn save_copy(_: &mut Session, _: &Value) -> Result<Value> {
    Err(bad("file.saveCopyAs", "the browser saves copies with a download"))
}

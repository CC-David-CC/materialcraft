#[cfg(not(target_arch = "wasm32"))]
use crate::{FormatError, Result};

pub fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base.chars().map(|c| if c.is_alphanumeric() || "._- ".contains(c) { c } else { '_' }).collect();
    let cleaned = cleaned.trim_start_matches('.').to_string();
    if cleaned.is_empty() { "resource".into() } else { cleaned }
}

/// The file stem of an exported output: `pattern` with `$(graph)`, `$(identifier)` and `$(usage)` replaced, sanitized for file systems
pub fn output_name(pattern: &str, graph: &str, identifier: &str, usage: &str) -> String {
    let s = pattern.replace("$(graph)", graph).replace("$(identifier)", identifier).replace("$(usage)", usage);
    safe_file_name(&s)
}

/// Write `bytes` to `path` through a temporary file and a rename, so a failed write never leaves a truncated file behind
#[cfg(not(target_arch = "wasm32"))]
pub fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    StagedFile::write(path, bytes)?.publish(true)
}

/// A complete file beside its destination. An abandoned batch cleans up unpublished files on drop.
#[cfg(not(target_arch = "wasm32"))]
pub struct StagedFile {
    destination: std::path::PathBuf,
    temporary: tempfile::TempPath,
    #[cfg(unix)]
    _private_dir: tempfile::TempDir,
}

#[cfg(not(target_arch = "wasm32"))]
impl StagedFile {
    pub fn write(path: &std::path::Path, bytes: &[u8]) -> Result<Self> {
        use std::io::Write;

        Self::stage(path, |file| file.write_all(bytes))
    }

    /// Stream a rollback copy to a staging file without retaining the old contents in memory.
    pub fn backup(path: &std::path::Path) -> Result<Self> {
        Self::stage(path, |file| std::io::copy(&mut std::fs::File::open(path)?, file).map(|_| ()))
    }

    fn stage(path: &std::path::Path, write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>) -> Result<Self> {
        let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| std::path::Path::new("."));
        let error = |e: std::io::Error| FormatError::Io(format!("{}: {e}", path.display()));
        let mut builder = tempfile::Builder::new();
        builder.prefix(".materialcraft-");

        // A private directory protects staged files while they inherit destination permissions and ACLs
        #[cfg(unix)]
        let (private_dir, mut file) = {
            use std::os::unix::fs::PermissionsExt;
            let dir = builder.permissions(std::fs::Permissions::from_mode(0o700)).tempdir_in(parent).map_err(error)?;
            if dir.path().metadata().map_err(error)?.permissions().mode() & 0o700 != 0o700 {
                std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).map_err(error)?;
            }

            // Exclusive creation applies the caller's umask and the directory's default ACL
            let file = builder.make_in(dir.path(), |path| std::fs::File::create_new(path)).map_err(error)?;
            (dir, file)
        };
        #[cfg(not(unix))]
        let mut file = builder.tempfile_in(parent).map_err(error)?;

        write(file.as_file_mut()).and_then(|_| file.as_file().sync_all()).map_err(error)?;

        Ok(Self {
            destination: path.to_owned(),
            temporary: file.into_temp_path(),
            #[cfg(unix)]
            _private_dir: private_dir,
        })
    }

    /// Detect an existing destination before publishing any other file in a batch.
    /// The final publish must still use exclusive creation.
    pub fn check_new(&self) -> Result<()> {
        match std::fs::symlink_metadata(&self.destination) {
            Ok(_) => Err(FormatError::Io(format!("{} already exists", self.destination.display()))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(FormatError::Io(format!("{}: {error}", self.destination.display()))),
        }
    }

    /// Expose only a complete new file. Fail if the filesystem would require copying into the final name.
    pub fn publish_new(self) -> Result<()> {
        self.temporary.persist_noclobber(&self.destination).map_err(|e| FormatError::Io(format!("{}: {}", self.destination.display(), e.error)))
    }

    pub fn publish(self, replace: bool) -> Result<()> {
        #[cfg(unix)]
        if replace {
            use std::os::unix::fs::PermissionsExt;
            let error = |e: std::io::Error| FormatError::Io(format!("{}: {e}", self.destination.display()));
            match std::fs::symlink_metadata(&self.destination) {
                Ok(existing) if existing.is_file() => {
                    let mode = existing.permissions().mode() & 0o777;
                    std::fs::set_permissions(&self.temporary, std::fs::Permissions::from_mode(mode)).map_err(error)?;
                }
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(error(e)),
                _ => {}
            }
        }
        let result = if replace { self.temporary.persist(&self.destination) } else { self.temporary.persist_noclobber(&self.destination) };
        match result {
            Ok(()) => Ok(()),
            #[cfg(unix)]
            Err(e) if !replace && matches!(e.error.kind(), std::io::ErrorKind::Unsupported | std::io::ErrorKind::PermissionDenied) => {
                copy_staged_exclusive(&e.path, &self.destination).map_err(|e| FormatError::Io(format!("{}: {e}", self.destination.display())))
            }
            Err(e) => Err(FormatError::Io(format!("{}: {}", self.destination.display(), e.error))),
        }
    }
}

/// Reopen just the file being published, even for a batch larger than the descriptor limit.
#[cfg(unix)]
fn copy_staged_exclusive(staged: &std::path::Path, destination: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = staged.metadata()?.permissions();
    if permissions.mode() & 0o400 == 0 {
        // A restrictive umask may have removed owner read. Only the private staging file changes.
        permissions.set_mode(permissions.mode() | 0o400);
        std::fs::set_permissions(staged, permissions)?;
    }
    copy_exclusive(destination, &mut std::fs::File::open(staged)?)
}

/// Filesystems without hard links can still create a new output exclusively. Only the
/// handle created here receives bytes, including when another exporter wins the race.
#[cfg(unix)]
fn copy_exclusive(path: &std::path::Path, source: &mut impl std::io::Read) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let mut file = std::fs::File::create_new(path)?;
    let result = std::io::copy(source, &mut file).and_then(|_| file.sync_all());
    if result.is_err()
        && let (Ok(written), Ok(current)) = (file.metadata(), std::fs::symlink_metadata(path))
        && (written.dev(), written.ino()) == (current.dev(), current.ino())
    {
        let _ = std::fs::remove_file(path);
    }
    result
}

#[cfg(all(test, unix))]
mod tests {
    use super::{StagedFile, write_atomic};

    #[test]
    fn batch_outputs_stay_private_until_publication_and_respect_final_permissions() -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir()?;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;
        let path = dir.path().join("output");
        let reference = dir.path().join("ordinary-file");
        std::fs::write(&reference, b"")?;
        let mode = |p: &std::path::Path| std::fs::metadata(p).map(|m| m.permissions().mode() & 0o777);
        for existing_mode in [None, Some(0o600), Some(0o640)] {
            if let Some(mode) = existing_mode {
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))?;
            }
            let staged = StagedFile::write(&path, b"material").map_err(std::io::Error::other)?;
            assert_eq!(mode(staged.temporary.parent().unwrap())? & 0o077, 0);
            staged.publish(existing_mode.is_some()).map_err(std::io::Error::other)?;
            let published = mode(&path)?;
            assert_eq!(published, existing_mode.unwrap_or(mode(&reference)?));
            if published & 0o400 == 0 {
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(published | 0o400))?;
            }
            assert_eq!(std::fs::read(&path)?, b"material");
        }
        Ok(())
    }

    #[test]
    fn exclusive_copy_keeps_an_existing_file_and_removes_a_failed_new_output() -> std::io::Result<()> {
        use std::io::{self, Read};
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("interrupted source"))
            }
        }
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("texture");
        assert!(super::copy_exclusive(&path, &mut b"partial".as_slice().chain(Broken)).is_err());
        assert!(!path.exists());
        super::copy_exclusive(&path, &mut b"first".as_slice())?;
        let collision = super::copy_exclusive(&path, &mut b"second".as_slice()).unwrap_err();
        assert_eq!(collision.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(path)?, b"first");
        Ok(())
    }

    #[test]
    fn write_atomic_does_not_follow_a_planted_temp_symlink() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("mc-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let target = dir.join("out.png");
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, b"safe")?;
        std::os::unix::fs::symlink(&victim, dir.join("out.png.tmp"))?;
        write_atomic(&target, b"new").map_err(std::io::Error::other)?;
        assert_eq!(std::fs::read(&victim)?, b"safe");
        assert_eq!(std::fs::read(&target)?, b"new");
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}

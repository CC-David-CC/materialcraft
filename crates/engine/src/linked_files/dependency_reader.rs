use super::recovery;
use materialcraft_core::Package;
use materialcraft_formats::sbs::SbsRead;
use std::{collections::BTreeMap, io, sync::Arc};

/// Share the read allowance across saved paths, alternative names and transitive links.
pub(super) struct DependencyReader<'a> {
    read: &'a dyn Fn(&str) -> io::Result<SbsRead>,
    failures: BTreeMap<String, io::Error>,
    #[cfg(not(target_arch = "wasm32"))]
    library_root: std::cell::OnceCell<Option<std::path::PathBuf>>,
    remaining: usize,
    pub(super) exhausted: bool,
}

impl<'a> DependencyReader<'a> {
    pub(super) fn new(read: &'a dyn Fn(&str) -> io::Result<SbsRead>, remaining: usize) -> Self {
        Self {
            read,
            failures: BTreeMap::new(),
            #[cfg(not(target_arch = "wasm32"))]
            library_root: std::cell::OnceCell::new(),
            remaining,
            exhausted: false,
        }
    }

    /// A cache hit needs traversal but no disk read. Repeated misses spend the allowance once.
    fn load(&mut self, path: &str, sources: &BTreeMap<String, Arc<Package>>) -> Result<Option<SbsRead>, io::ErrorKind> {
        if sources.contains_key(path) {
            return Ok(None);
        }

        if let Some(error) = self.failures.get(path) {
            return Err(error.kind());
        }

        if self.remaining == 0 {
            self.exhausted = true;
            return Err(io::ErrorKind::QuotaExceeded);
        }

        self.remaining -= 1;
        (self.read)(path).map(Some).map_err(|error| {
            let kind = error.kind();
            self.failures.insert(path.to_owned(), error);
            kind
        })
    }

    /// Resolve overrides before consulting a cached library alias. Return the failing
    /// filename so a broken override cannot accidentally bind to the installed package.
    pub(super) fn resolve(
        &mut self,
        path: &str,
        caller_path: Option<&str>,
        caller: &Package,
        sources: &BTreeMap<String, Arc<Package>>,
    ) -> Result<(String, Option<SbsRead>), String> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(owner) = caller_path
            && let Some(candidates) = recovery::local_packages(owner, path, &self.library_root)
        {
            for candidate in candidates {
                let Some(local) = candidate.to_str().filter(|file| *file != owner) else { continue };
                match self.load(local, sources) {
                    Ok(loaded) => return Ok((local.into(), loaded)),
                    Err(io::ErrorKind::NotFound) => continue,
                    Err(_) => return Err(local.into()),
                }
            }
        }

        match self.load(path, sources) {
            Ok(loaded) => return Ok((path.to_owned(), loaded)),
            Err(io::ErrorKind::NotFound) => {}
            Err(_) => return Err(path.into()),
        }

        for sibling in recovery::candidates(caller_path.unwrap_or_default(), path) {
            let loaded = match self.load(&sibling, sources) {
                Ok(loaded) => loaded,
                Err(io::ErrorKind::NotFound) => continue,
                Err(_) => break,
            };

            let candidate = loaded.as_ref().map(|read| &read.pkg).or_else(|| sources.get(&sibling).map(AsRef::as_ref));
            if candidate.is_some_and(|source| materialcraft_formats::project::link_recovery::accepts(caller, path, source)) {
                return Ok((sibling, loaded));
            }
            break;
        }

        Err(path.into())
    }

    pub(super) fn warning(&self, path: &str) -> Option<String> {
        self.failures.get(path).map(|error| format!("Could not resolve {path}: {error}"))
    }
}

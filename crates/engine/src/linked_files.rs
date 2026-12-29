mod aliases;
mod dependency_reader;
mod recovery;

pub(crate) use aliases::{alias_targets, apply_aliases, edit_metadata, restore_aliases, restore_private_aliases};

use crate::document_path;
use materialcraft_core::Package;
use materialcraft_formats::sbs::SbsRead;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    sync::Arc,
};

type DependencyRead<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

pub(crate) fn normalize_references(package: &mut Package, path: &str) {
    for resource in &mut package.resources {
        if !resource.source.is_empty() {
            resource.source = document_path::resolve(path, &resource.source);
        }
    }

    for instance in package.graphs.iter_mut().flat_map(|graph| graph.instances_mut()) {
        if !instance.package.is_empty() {
            instance.package = document_path::resolve(path, &instance.package);
        }
    }

    package.remap_header_dependencies(|source| Some(document_path::resolve(path, source)));
    for node in package.graphs.iter_mut().flat_map(|graph| graph.nodes.iter_mut()) {
        node.remap_metadata_dependencies(|source| Some(document_path::resolve(path, source)));
    }
}

impl crate::Session {
    /// An archive replaces its own private namespace, even if some members have disappeared.
    pub(crate) fn seed_file_links(&mut self, package: &mut Package, owner: Option<&str>) {
        let prefix = owner.map(materialcraft_formats::project::dependency_prefix);
        let previous_member = |path: &str| prefix.as_ref().is_some_and(|prefix| path.starts_with(prefix));
        self.linked_sources.retain(|path, _| !previous_member(path) || package.dependencies.contains_key(path));
        for (path, source) in &self.pkg.dependencies {
            if !previous_member(path) {
                package.dependencies.entry(path.clone()).or_insert_with(|| source.clone());
            }
        }
    }

    /// A reload must see files repaired on disk. Prefer live documents (including unsaved edits),
    /// library entries and the members just read from this archive over a filesystem lookup.
    pub(crate) fn reload_file_links(&mut self, read: &mut SbsRead, owner: &str, namespace: &str) -> BTreeSet<String> {
        self.seed_file_links(&mut read.pkg, Some(namespace));
        let open: BTreeSet<_> = self.open_packages().into_iter().filter_map(|(_, _, path, _)| path).chain([owner]).map(str::to_owned).collect();
        let members: Vec<_> = open.iter().map(String::as_str).chain([namespace]).map(materialcraft_formats::project::dependency_prefix).collect();

        // Vacant-slot installation requires discarding cached members of closed archives
        read.pkg.dependencies.retain(|path, _| {
            open.contains(path.as_str())
                || path.starts_with("sbs://")
                || self.library_sources.contains_key(path)
                || members.iter().any(|prefix| path.starts_with(prefix))
        });
        read.warnings.extend(self.load_file_links(&mut read.pkg, Some(owner)));

        // A missing file must not reappear when the shared snapshots are attached again
        let mut changed = BTreeSet::new();
        for path in crate::linked_packages::reachable(&read.pkg, &read.pkg.dependencies) {
            let previous = self.linked_sources.get(path);
            let current = read.pkg.dependencies.get(path);
            if previous != current {
                changed.insert(path.to_owned());
                if current.is_none() {
                    self.linked_sources.remove(path);
                }
            }

            if !open.contains(path) && !path.contains("://") {
                // A reloaded closed archive owns only the members returned by its new read
                let prefix = materialcraft_formats::project::dependency_prefix(path);
                let obsolete: Vec<_> = self
                    .linked_sources
                    .range(prefix.clone()..)
                    .take_while(|(key, _)| key.starts_with(&prefix))
                    .filter(|(key, _)| !read.pkg.dependencies.contains_key(*key))
                    .map(|(key, _)| key.clone())
                    .collect();
                for key in obsolete {
                    self.linked_sources.remove(&key);
                    changed.insert(key);
                }
            }
        }

        changed
    }

    pub(crate) fn load_file_links(&mut self, package: &mut Package, owner: Option<&str>) -> Vec<String> {
        let pending = references(package);
        self.load_sources(package, owner, pending)
    }

    fn load_sources(&mut self, package: &mut Package, owner: Option<&str>, pending: Vec<String>) -> Vec<String> {
        resolve_with_catalog(package, owner, pending, &load_file, |uri, source| {
            // Track loaded catalog sources without claiming caller-provided snapshots
            self.library_sources.insert(uri.to_owned(), Arc::clone(source));
        })
    }

    /// After Save As, resolve portable links beside the new destination without replacing
    /// the editable graph or its undo history. Confined callers supply their own read capability.
    pub fn adopt_saved_path(&mut self, path: &str, read: Option<DependencyRead<'_>>) {
        let previous = self.file_identity(self.document_id).or(self.recovery_origin.as_deref());
        let same_folder = previous.is_some_and(|old| std::path::Path::new(old).parent() == std::path::Path::new(path).parent());
        self.path = Some(path.to_owned());
        self.resolved_path = None;
        if same_folder || (!aliases::has_aliases(&self.pkg) && !crate::linked_packages::references(&self.pkg).any(|path| path.starts_with("sbs://"))) {
            return;
        }

        let mut package = std::mem::take(&mut self.pkg);
        let warnings = self.resolve_saved_aliases(&mut package, path, read);
        self.pkg = package;
        self.refresh_links();
        self.library_installed();
        self.dirty = true;
        self.cook_epoch = self.cook_epoch.wrapping_add(1);
        for warning in warnings {
            self.warn(warning.clone());
            self.load_warnings.push(warning);
        }
    }

    fn resolve_saved_aliases(&mut self, package: &mut Package, path: &str, read: Option<DependencyRead<'_>>) -> Vec<String> {
        restore_aliases(package);
        let pending: Vec<_> = crate::linked_packages::references(package).filter(|file| file.starts_with("sbs://")).map(str::to_owned).collect();
        if pending.is_empty() {
            return Vec::new();
        }

        let warnings = match read {
            Some(read) => load_scoped_sources(package, Some(path), pending, read),
            None => self.load_sources(package, Some(path), pending),
        };
        self.linked_sources.extend(package.dependencies.clone());
        warnings
    }

    /// Record a successful save at its resolved destination. Confined callers must
    /// not trigger catalog reads or use the workspace-relative name as a cache key.
    pub fn record_saved_header(&mut self, path: &str) {
        self.update_saved_header(path);
        if self.linked_sources.contains_key(path) {
            self.refresh_saved_snapshot(path, None, BTreeSet::new());
        }
    }

    /// Publish a project and any migrated SBS dependencies without reading from the host.
    pub fn record_saved_sbs(&mut self, path: &str, mut dependency_paths: BTreeMap<String, String>) {
        if dependency_paths.is_empty() {
            self.record_saved_header(path);
            return;
        }

        let changed = self.remap_saved_sbs(path, &mut dependency_paths);
        self.update_saved_header(path);
        self.refresh_saved_snapshot(path, None, changed);
    }

    fn refresh_saved_snapshot(&mut self, path: &str, snapshot: Option<Package>, mut changed: BTreeSet<String>) {
        let modified = self.modified;
        changed.extend(self.replace_saved_link(path, snapshot));
        self.refresh_links_from(changed);
        self.modified = modified;
        self.library_installed();
    }

    fn remap_saved_sbs(&mut self, path: &str, dependency_paths: &mut BTreeMap<String, String>) -> BTreeSet<String> {
        let changed = self.install_saved_sbs_dependencies(path, dependency_paths);

        // Future refreshes of the open source must keep the same links as its saved root
        materialcraft_formats::project::remap_package_references(&mut self.pkg, dependency_paths);
        self.history.migrated_packages.append(dependency_paths);
        changed
    }

    fn install_saved_sbs_dependencies(&mut self, path: &str, dependency_paths: &mut BTreeMap<String, String>) -> BTreeSet<String> {
        use materialcraft_formats::project::remap_package_references;
        use std::path::{MAIN_SEPARATOR_STR, Path};

        // The destination was resolved before saving; use the committed filenames directly
        let folder = Path::new(path).parent().unwrap_or(Path::new(""));
        for filename in dependency_paths.values_mut() {
            *filename = folder.join(filename.replace('/', MAIN_SEPARATOR_STR)).to_string_lossy().into_owned();
        }

        let mut changed = BTreeSet::new();
        for (source, destination) in dependency_paths.iter() {
            if let Some(source) = self.pkg.dependencies.get(source) {
                let mut snapshot = source.as_ref().clone();
                snapshot.dependencies.clear();
                remap_package_references(&mut snapshot, dependency_paths);
                snapshot.format_version = Some(materialcraft_formats::sbs::output_format_version(snapshot.format_version.as_deref()).to_owned());
                if self.linked_sources.get(destination).is_none_or(|previous| previous.as_ref() != &snapshot) {
                    self.linked_sources.insert(destination.clone(), Arc::new(snapshot));
                    changed.insert(destination.clone());
                }
            }
        }

        changed
    }

    fn update_saved_header(&mut self, path: &str) {
        if let Some(version) = self.pkg.format_version.as_deref()
            && path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case(materialcraft_formats::sbs::SBS_EXT))
        {
            self.pkg.format_version = Some(materialcraft_formats::sbs::output_format_version(Some(version)).to_owned());
        }
    }

    /// Publish the package we just wrote. A second read can fail even after a successful write.
    fn replace_saved_link(&mut self, path: &str, snapshot: Option<Package>) -> BTreeSet<String> {
        let mut changed = BTreeSet::new();
        if crate::file_cmds::is_mcraft(path) {
            self.remove_archive_members(path);
        }
        if let Some(previous) = self.linked_sources.get_mut(path) {
            let mut source = snapshot.unwrap_or_else(|| self.pkg.clone());
            source.dependencies.clear();
            if !crate::file_cmds::is_mcraft(path) {
                source.format_version = Some(materialcraft_formats::sbs::output_format_version(source.format_version.as_deref()).to_owned());
            }
            if previous.graphs != source.graphs || previous.resources != source.resources || previous.name != source.name {
                changed.insert(path.to_owned());
            }
            if previous.as_ref() != &source {
                *previous = Arc::new(source);
            }
        }
        changed
    }

    fn remove_archive_members(&mut self, path: &str) {
        let prefix = materialcraft_formats::project::dependency_prefix(path);
        self.linked_sources.retain(|key, _| !key.starts_with(&prefix));
    }

    /// A native Save Copy can change the source of another open document
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn record_saved_copy(&mut self, path: &str, mut dependency_paths: BTreeMap<String, String>) {
        if !self.linked_sources.contains_key(path) {
            return;
        }

        // Resolve beside the copy without changing the original document's paths
        let mut snapshot = self.pkg.clone();
        for warning in self.resolve_saved_aliases(&mut snapshot, path, None) {
            self.warn(warning);
        }

        let changed = self.install_saved_sbs_dependencies(path, &mut dependency_paths);
        materialcraft_formats::project::remap_package_references(&mut snapshot, &dependency_paths);
        self.refresh_saved_snapshot(path, Some(snapshot), changed);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn release_unused_catalog_links(&mut self, mut previous: BTreeSet<String>, changed: &mut BTreeSet<String>) {
        use crate::linked_packages::references;

        if previous.is_empty() {
            return;
        }

        // A migrated dependency can still be shared by a different document or library entry
        let mut keep = Vec::new();
        for (document, package, _, _) in self.open_packages() {
            keep.extend(self.file_identity(document));
            keep.extend(references(package));
        }
        for (file, package) in &self.linked_sources {
            if !previous.contains(file) {
                keep.extend(references(package));
            }
        }
        while let Some(file) = keep.pop() {
            if previous.remove(file)
                && let Some(package) = self.linked_sources.get(file)
            {
                keep.extend(references(package));
            }
        }

        for file in previous {
            self.linked_sources.remove(&file);
            self.library_sources.remove(&file);
            changed.insert(file);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn refresh_saved_links(&mut self, path: &str, mut dependency_paths: BTreeMap<String, String>) {
        use materialcraft_formats::sbs::library;
        use std::path::Path;

        let mut changed = BTreeSet::new();
        if !dependency_paths.is_empty() {
            changed.extend(self.remap_saved_sbs(path, &mut dependency_paths));
            self.library_installed();
        }

        self.update_saved_header(path);
        let file = Path::new(path);
        changed.extend(self.replace_saved_link(path, None));
        if let Ok(root) = library::root().canonicalize()
            && file.starts_with(&root)
        {
            // A canonical saved path can have several catalog aliases
            let locate = library::package_locator();
            let aliases: Vec<_> = self
                .library_sources
                .iter()
                .filter(|(uri, owned)| {
                    self.linked_sources.get(*uri).is_some_and(|source| Arc::ptr_eq(source, owned)) && locate(&root, uri).is_ok_and(|path| path == file)
                })
                .map(|(uri, _)| uri.clone())
                .collect();

            if !aliases.is_empty() {
                let mut registry = Package { dependencies: self.linked_sources.clone(), ..Default::default() };
                let mut previous_members = Vec::new();
                let mut previous_links = BTreeSet::new();
                for uri in &aliases {
                    if let Some(previous) = registry.dependencies.remove(uri) {
                        // Catalog reloads own their top-level entries. A save also owns links
                        // discovered only while loading the previous version of this entry.
                        for file in crate::linked_packages::reachable(&previous, &self.linked_sources) {
                            if file.starts_with("sbs://")
                                && !self.library.packages.contains_key(file)
                                && self.library_sources.get(file).zip(self.linked_sources.get(file)).is_some_and(|(a, b)| Arc::ptr_eq(a, b))
                            {
                                previous_links.insert(file.to_owned());
                            }
                        }
                    }
                    let prefix = materialcraft_formats::project::dependency_prefix(uri);
                    for (name, owned) in self.library_sources.range(prefix.clone()..).take_while(|(name, _)| name.starts_with(&prefix)) {
                        if registry.dependencies.get(name).is_some_and(|source| Arc::ptr_eq(source, owned)) {
                            registry.dependencies.remove(name);
                            previous_members.push((uri, name.clone()));
                        }
                    }
                }

                // Keep relative links anchored to the alias's own directory
                for warning in self.load_sources(&mut registry, None, aliases.clone()) {
                    self.warn(warning);
                }

                // Keep the old snapshot when a refreshed alias could not be loaded
                for (uri, name) in previous_members {
                    if registry.dependencies.contains_key(uri) && !registry.dependencies.contains_key(&name) {
                        self.linked_sources.remove(&name);
                        self.library_sources.remove(&name);
                        changed.insert(name);
                    }
                }

                changed.extend(
                    aliases.into_iter().filter(|uri| registry.dependencies.get(uri).is_some_and(|source| self.linked_sources.get(uri) != Some(source))),
                );
                self.linked_sources.extend(registry.dependencies);
                self.release_unused_catalog_links(previous_links, &mut changed);
                self.library_installed();
            }
        }

        self.refresh_links_from(changed);
    }

    /// A discarded document can change the entire chain of links below it.
    pub(crate) fn reload_closed_source(&mut self, path: &str) {
        let changed = BTreeSet::from([path.to_string()]);

        // A member can change in place without changing its archive key
        self.remove_archive_members(path);
        self.linked_sources.remove(path);
        self.pkg.dependencies.remove(path);
        for document in self.documents.values_mut() {
            document.pkg.dependencies.remove(path);
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            use crate::linked_packages::reachable;

            // Only the affected source and its new dependencies need disk reads
            if self.open_packages().into_iter().any(|(_, package, _, _)| reachable(package, &self.linked_sources).any(|file| file == path)) {
                let mut package = Package { dependencies: self.linked_sources.clone(), ..Default::default() };
                for warning in self.load_sources(&mut package, None, vec![path.to_owned()]) {
                    self.warn(warning);
                }
                self.linked_sources.extend(package.dependencies);
            }
        }

        self.refresh_links_from(changed);
        self.library_installed();
    }
}

fn references(package: &Package) -> Vec<String> {
    package
        .graphs
        .iter()
        .flat_map(|graph| graph.instances())
        .map(|instance| instance.package.as_str())
        .chain(package.metadata_dependencies())
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Seed the registry with already parsed library packages before traversing dependencies. The
/// registry stays flat so shared dependencies are parsed once and cannot form Arc ownership cycles.
pub(crate) fn load_references(package: &mut Package, pending: Vec<String>) -> Vec<String> {
    resolve(package, pending, &load_file)
}

pub(crate) fn load_scoped(package: &mut Package, owner: Option<&str>, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Vec<String> {
    load_scoped_sources(package, owner, references(package), read)
}

fn load_scoped_sources(package: &mut Package, owner: Option<&str>, pending: Vec<String>, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Vec<String> {
    resolve_with_catalog(
        package,
        owner,
        pending,
        &|path| {
            if path.starts_with("sbs://") {
                return load_file(path);
            }

            let bytes = read(path).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("missing or inaccessible dependency `{path}`")))?;
            let assets = |reference: &str| read(&document_path::resolve(path, reference));
            crate::file_cmds::read_package_bytes(&bytes, path, &assets).map_err(io::Error::other)
        },
        |_, _| {},
    )
}

fn load_file(path: &str) -> io::Result<SbsRead> {
    let bytes = if path.starts_with("sbs://") {
        materialcraft_formats::sbs::library::read(path).map_err(io::Error::other)?
    } else {
        #[cfg(target_arch = "wasm32")]
        return Err(io::Error::other("external file is unavailable in the browser"));
        #[cfg(not(target_arch = "wasm32"))]
        crate::linked_resource::read_regular(std::path::Path::new(path))?
    };
    crate::file_cmds::read_package_bytes(&bytes, path, &crate::file_cmds::linked_files(path)).map_err(io::Error::other)
}

const MAX_DEPENDENCY_READS: usize = 4096;

fn resolve(package: &mut Package, pending: Vec<String>, read: &dyn Fn(&str) -> io::Result<SbsRead>) -> Vec<String> {
    resolve_with_catalog(package, None, pending, read, |_, _| {})
}

fn resolve_with_catalog(
    package: &mut Package,
    owner: Option<&str>,
    pending: Vec<String>,
    read: &dyn Fn(&str) -> io::Result<SbsRead>,
    mut catalog_read: impl FnMut(&str, &Arc<Package>),
) -> Vec<String> {
    let mut reader = dependency_reader::DependencyReader::new(read, MAX_DEPENDENCY_READS);
    let mut warnings = Vec::new();
    let mut visited = BTreeSet::new();
    let mut reported = BTreeSet::new();
    let mut work = vec![(None::<String>, pending)];
    let mut sources = std::mem::take(&mut package.dependencies);

    // Resolve a caller's direct references together so a relative recovery belongs only to that caller
    while let Some((key, paths)) = work.pop() {
        let caller_path = key.as_deref().or(owner);
        let mut moved = BTreeMap::new();
        let mut checked = BTreeSet::new();
        for path in paths.iter().rev() {
            // Different callers may resolve the same alias to different local files
            if !checked.insert(path) || (visited.contains(path) && !path.starts_with("sbs://")) {
                continue;
            }

            // The archive reader has already warned about absent members. Never try them on disk
            if path.starts_with("mcraft://") && !sources.contains_key(path) {
                continue;
            }

            let caller = key.as_ref().and_then(|key| sources.get(key)).map_or(&*package, AsRef::as_ref);
            let (target, loaded) = match reader.resolve(path, caller_path, caller, &sources) {
                Ok(resolved) => resolved,
                Err(failed) => {
                    if reader.exhausted {
                        break;
                    }

                    if reported.insert(failed.clone())
                        && let Some(warning) = reader.warning(&failed)
                    {
                        warnings.push(warning);
                    }

                    if &failed != path {
                        moved.insert(path.clone(), failed);
                    }
                    continue;
                }
            };

            if let Some(loaded) = loaded {
                warnings.extend(loaded.warnings);
                install(&mut sources, &target, loaded.pkg, &mut catalog_read);
            }

            if &target != path {
                // A library's .sbs link is its stable name even when the bytes live in a .mcraft file
                if recovery::is_library_storage(path, &target)
                    && let Some(source) = sources.get(&target)
                {
                    sources.insert(path.clone(), Arc::clone(source));
                } else {
                    moved.insert(path.clone(), target.clone());
                }
            }

            if !visited.insert(target.clone()) {
                continue;
            }

            if let Some(source) = sources.get(&target) {
                let children = references(source);
                if !children.is_empty() {
                    work.push((Some(target), children));
                }
            }
        }

        if let Some(key) = key {
            if (!key.contains("://") || !moved.is_empty())
                && let Some(source) = sources.get(&key)
                && let Some(repaired) = recovery::reconnect(source, &sources, &moved, &mut warnings)
            {
                sources.insert(key, Arc::new(repaired));
            }
        } else if let Some(repaired) = recovery::reconnect(package, &sources, &moved, &mut warnings) {
            *package = repaired;
        }

        if reader.exhausted {
            warnings.push("linked material exceeds the package dependency read limit".into());
            break;
        }
    }

    package.dependencies = sources;
    warnings
}

fn install(sources: &mut BTreeMap<String, Arc<Package>>, path: &str, package: Package, catalog_read: &mut impl FnMut(&str, &Arc<Package>)) {
    let catalog_source = path.starts_with("sbs://");
    for (name, dependency) in &package.dependencies {
        if let std::collections::btree_map::Entry::Vacant(entry) = sources.entry(name.clone()) {
            entry.insert(Arc::clone(dependency));
            if catalog_source {
                catalog_read(name, dependency);
            }
        }
    }

    let source = Arc::new(package);
    if catalog_source {
        catalog_read(path, &source);
    }
    sources.insert(path.to_owned(), source);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, sync::Arc};

    #[test]
    fn metadata_aliases_follow_each_entry_even_when_keys_and_targets_match() {
        use materialcraft_core::{MetadataEntry, MetadataKind};

        let mut package = Package::new("Source");
        let names = ["sbs://one/local.sbs", "sbs://two/local.sbs"];
        package.metadata =
            names.map(|file| MetadataEntry { key: "key".into(), kind: MetadataKind::Url, value: "resource".into(), package: file.into() }).to_vec();
        apply_aliases(&mut package, &BTreeMap::from(names.map(|name| (name.to_owned(), "local.mcraft".into()))));
        let mut next = package.metadata.clone();
        next[0].key = "renamed".into();
        edit_metadata(&mut package.dependency_aliases, &package.metadata, &next);
        package.metadata = next;
        let mut saved = package.clone();
        restore_aliases(&mut saved);
        assert_eq!(saved.metadata[0].package, names[0]);
        assert_eq!(saved.metadata[1].package, names[1]);

        let next = package.metadata[1..].to_vec();
        edit_metadata(&mut package.dependency_aliases, &package.metadata, &next);
        package.metadata = next;
        restore_aliases(&mut package);
        assert_eq!(package.metadata[0].package, names[1]);
    }

    #[test]
    fn private_helper_aliases_survive_removing_an_earlier_parameter_function() {
        use materialcraft_core::{FunctionGraph, Graph, GraphInstance, MetadataEntry, MetadataKind};

        let mut source = Package::new("Helper");
        let mut graph = Graph::new("Graph");
        let node = graph.add_node("uniform", [0.; 2]);
        let first = "sbs://one/local.sbs";
        let second = "sbs://two/local.sbs";
        for (key, name) in [("a", first), ("b", second)] {
            let mut body = FunctionGraph::default();
            body.output = Some(body.add("instance", &[], None));
            body.nodes[0].instance = Some(GraphInstance {
                package: name.into(),
                graph: "fn".into(),
                label: String::new(),
                defaults: Default::default(),
                inputs: vec![],
                outputs: vec![],
            });
            graph.node_mut(node).unwrap().functions.insert(key.into(), body);
        }
        source.graphs.push(graph);
        apply_aliases(&mut source, &BTreeMap::from([first, second].map(|name| (name.to_owned(), "local.mcraft".into()))));
        source.graphs[0].node_mut(node).unwrap().functions.remove("a");
        let source = Arc::new(source);
        let member = "mcraft://test/helper.sbs";
        let mut package = Package::new("Caller");
        package.metadata.push(MetadataEntry { key: "thumbnail".into(), kind: MetadataKind::Url, value: "image".into(), package: member.into() });
        package.dependencies.insert(member.into(), source.clone());
        restore_private_aliases(&mut package).unwrap();
        assert_eq!(package.dependencies[member].graphs[0].instances().next().unwrap().package, second);
        assert_eq!(source.graphs[0].instances().next().unwrap().package, "local.mcraft");
    }

    #[test]
    fn saving_corrects_release_headers_and_preserves_other_schema_revisions() {
        let mut session = crate::Session::new(Package::new("Source"));
        for version in ["1.2.3.4", "a.b.c", "99.0.0"] {
            session.pkg.format_version = Some(version.into());
            session.record_saved_header("source.SBS");

            assert_eq!(session.pkg.format_version.as_deref(), Some(materialcraft_formats::sbs::output_format_version(Some(version))));
        }
    }

    #[test]
    fn cached_legacy_links_stay_quiet_without_reading_unrelated_sources() {
        let mut root = Package::new("Caller");
        let mut old = Package::new("Old");
        old.format_version = Some("0.1.3".into());
        let old = Arc::new(old);
        for path in ["linked.SBS", "unrelated.sbs", "mcraft://archive/member.sbs", "sbs://library.sbs", "bundle.mcraft"] {
            root.dependencies.insert(path.into(), Arc::clone(&old));
        }
        let pending = vec!["linked.SBS".into(), "mcraft://archive/member.sbs".into(), "linked.SBS".into(), "sbs://library.sbs".into(), "bundle.mcraft".into()];
        let reads = Cell::new(0);

        let report = resolve(&mut root, pending, &|_| {
            reads.set(reads.get() + 1);
            Err(std::io::Error::other("unavailable"))
        });

        assert_eq!(reads.get(), 0);
        assert!(report.is_empty());
        assert_eq!(root.dependencies["linked.SBS"].format_version.as_deref(), Some("0.1.3"));
    }

    #[test]
    fn cached_paths_do_not_spend_the_new_dependency_read_budget() {
        for cached_first in [true, false] {
            let mut package = Package::new("root");
            let mut pending = vec!["new".to_string()];
            for i in 0..MAX_DEPENDENCY_READS {
                let name = format!("cached{i}");
                package.dependencies.insert(name.clone(), Arc::new(Package::new(&name)));
                pending.push(name);
            }
            if !cached_first {
                pending.reverse();
            }
            let calls = Cell::new(0);
            let report = resolve(&mut package, pending, &|path| {
                calls.set(calls.get() + 1);
                assert_eq!(path, "new");
                Ok(materialcraft_formats::sbs::SbsRead { pkg: Package::new(path), warnings: vec![] })
            });

            assert!(report.is_empty(), "{report:?}");
            assert_eq!(calls.get(), 1);
            assert!(package.dependencies.contains_key("new"));
        }
    }

    #[test]
    fn failed_new_reads_still_spend_the_budget_and_duplicates_do_not() {
        let calls = Cell::new(0);
        let pending = (0..=MAX_DEPENDENCY_READS).flat_map(|i| [format!("missing{i}"), format!("missing{i}")]).collect();
        let report = resolve(&mut Package::new("root"), pending, &|_| {
            calls.set(calls.get() + 1);
            Err(std::io::Error::other("missing"))
        });

        assert_eq!(calls.get(), MAX_DEPENDENCY_READS);
        assert!(report.last().unwrap().contains("dependency read limit"));
    }
}

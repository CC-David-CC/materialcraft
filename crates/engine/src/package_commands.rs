use crate::{
    OpenDocument, Result, Session, cmd,
    commands::{CommandSpec, always, bad, u64p},
};
use materialcraft_core::Package;
use serde_json::{Value, json};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "package.activate",
            "Open package",
            [],
            None,
            "{document} activates an open package without losing edits or history",
            always,
            |session, parameters| {
                let id = u64p(parameters, "document").ok_or_else(|| bad("package.activate", "document is required"))?;
                session.activate_document(id)?;
                Ok(json!({"document": session.document_id}))
            }
        ),
        cmd!(
            "package.close",
            "Close package",
            [],
            None,
            "{document?, discard?: bool} closes a package; modified packages require explicit discard",
            always,
            |session, parameters| {
                let id = u64p(parameters, "document").unwrap_or(session.document_id);
                let (_, _, path, modified) =
                    session.open_packages().into_iter().find(|entry| entry.0 == id).ok_or_else(|| bad("package.close", "the package is no longer open"))?;

                if modified && parameters.get("discard").and_then(Value::as_bool) != Some(true) {
                    return Err(bad("package.close", "save the package or explicitly discard its edits"));
                }

                let path = path.map(str::to_owned);
                if id != session.document_id {
                    session.documents.remove(&id);
                } else if let Some(id) = session.documents.keys().next().copied() {
                    if let Some(mut document) = session.documents.remove(&id) {
                        document.exchange(session);
                    }
                } else {
                    session.clear_documents();
                }

                if session.has_package()
                    && modified
                    && let Some(path) = path
                {
                    session.reload_closed_source(&path);
                }

                Ok(Value::Null)
            }
        ),
        cmd!(
            "package.closeAll",
            "Close all packages",
            [],
            None,
            "{discard?: bool} closes all packages; modified packages require explicit discard",
            always,
            |session, parameters| {
                if session.open_packages().iter().any(|entry| entry.3) && parameters.get("discard").and_then(Value::as_bool) != Some(true) {
                    return Err(bad("package.closeAll", "save the packages or explicitly discard their edits"));
                }

                session.clear_documents();
                Ok(Value::Null)
            }
        ),
    ]
}

impl Session {
    /// Whether the workspace contains an active project, including an empty unsaved package.
    pub fn has_package(&self) -> bool {
        self.document_open
    }

    fn clear_documents(&mut self) {
        self.documents.clear();
        self.linked_sources.clear();
        crate::file_cmds::reset_package(self, Package::default(), None);
        self.document_open = false;
        self.cook_epoch = self.cook_epoch.wrapping_add(1);
        self.release_cook_resources();
    }

    pub fn package(&self, document: u64) -> Result<&Package> {
        if self.document_open && document == self.document_id {
            return Ok(&self.pkg);
        }

        self.documents.get(&document).map(|document| &document.pkg).ok_or_else(|| bad("package", "The inspected package is no longer open"))
    }

    pub(crate) fn edit_package<T>(&mut self, document: u64, label: &str, key: Option<&str>, edit: impl FnOnce(&mut Package) -> Result<T>) -> Result<T> {
        if key.is_none() {
            self.finish_edit();
        }
        if document == self.document_id {
            return match key {
                Some(key) => self.edit_merged(key, label, |session| edit(&mut session.pkg)),
                None => self.edit(label, |session| edit(&mut session.pkg)),
            };
        }

        let document = self.documents.get_mut(&document).ok_or_else(|| bad("package", "The inspected package is no longer open"))?;
        let result = document.edit(label, key, self.history_prefs.undo_limit as usize, edit)?;
        self.refresh_links();
        Ok(result)
    }

    /// Makes package `id` the active one and gives its open graph a tab, for callers outside a command; a command
    /// switches with [`Self::switch_document`] and leaves the tabs to the update after it.
    pub fn activate_document(&mut self, id: u64) -> Result<()> {
        self.switch_document(id)?;
        self.sync_graph_tabs();
        Ok(())
    }

    /// Makes package `id` the active one, leaving the graph tabs as they are: a command that passes through other
    /// packages (Save all) must not give their graphs tabs.
    pub(crate) fn switch_document(&mut self, id: u64) -> Result<()> {
        if self.document_open && id == self.document_id {
            return Ok(());
        }

        if !self.documents.contains_key(&id) {
            return Err(bad("package.activate", "the package is no longer open"));
        }

        // Publish pending source edits while the destination is still among the open dependents
        self.end_group();
        let mut document = self.documents.remove(&id).ok_or_else(|| bad("package.activate", "the package is no longer open"))?;
        document.exchange(self);
        self.documents.insert(document.id, document);
        self.refresh_links();
        Ok(())
    }

    pub(crate) fn check_open_capacity(&self) -> Result<()> {
        const MAX_OPEN_PACKAGES: usize = 64;

        if self.documents.len() + usize::from(self.document_open) >= MAX_OPEN_PACKAGES {
            return Err(bad("file.open", format!("at most {MAX_OPEN_PACKAGES} packages can be open at once")));
        }

        if self.next_document_id == u64::MAX {
            return Err(bad("file.open", "document identifiers exhausted"));
        }

        Ok(())
    }

    pub(crate) fn open_package(&mut self, package: Package, path: Option<String>) -> Result<()> {
        self.check_open_capacity()?;

        let id = self.next_document_id;
        self.next_document_id += 1;
        self.linked_sources.extend(package.dependencies.clone());
        let had_document = self.document_open;
        let mut document = OpenDocument::new(id, package, path, self.default_view3d.clone().unwrap_or_default(), self.view_outputs_on_open);
        document.exchange(self);
        self.document_open = true;
        self.acquire_cook_executor();
        if had_document {
            self.documents.insert(document.id, document);
        }

        self.refresh_links();

        Ok(())
    }

    /// Keep the caller's file name for display and the resolved destination for document ownership.
    pub fn set_file_path(&mut self, path: String, resolved: String) {
        self.resolved_path = (path != resolved).then_some(resolved);
        self.path = Some(path);
    }

    /// Return a confined session to its window, where Save uses the full file name.
    pub fn use_resolved_file_path(&mut self) {
        if let Some(path) = self.resolved_path.take() {
            self.path = Some(path);
        }
    }

    /// The same relative name can refer to different files under separate read and write roots.
    pub fn file_identity(&self, document: u64) -> Option<&str> {
        if self.document_open && document == self.document_id {
            return self.resolved_path.as_deref().or(self.path.as_deref());
        }

        let document = self.documents.get(&document)?;
        document.resolved_path.as_deref().or(document.path.as_deref())
    }

    pub fn open_packages(&self) -> Vec<(u64, &Package, Option<&str>, bool)> {
        let mut packages = Vec::new();
        if self.document_open {
            packages.push((self.document_id, &self.pkg, self.path.as_deref(), self.modified));
        }
        packages.extend(self.documents.values().map(|document| (document.id, &document.pkg, document.path.as_deref(), document.modified)));
        packages.sort_by_key(|entry| entry.0);
        packages
    }

    /// A read-only window view of a graph and its breadcrumb packages. It shares immutable
    /// resources without switching the editing session or disturbing its cook and undo history.
    pub fn graph_view_snapshot(&self, target: crate::GraphTarget, ancestors: &[u64]) -> Result<Self> {
        target.get(self)?;
        let mut snapshot = Self::with_library(target.package(self)?.clone(), self.library.clone());
        snapshot.document_id = target.document;
        snapshot.graph = target.graph;
        snapshot.environment = self.environment;
        for (id, package, path, modified) in self.open_packages() {
            if id == target.document {
                snapshot.path = path.map(str::to_owned);
                snapshot.modified = modified;
            } else if ancestors.contains(&id) {
                let background = OpenDocument::new(id, package.clone(), path.map(str::to_owned), Default::default(), false);
                snapshot.documents.insert(id, background);
            }
        }

        if target.document == self.document_id {
            if target.graph == self.graph {
                snapshot.cooked.clone_from(&self.cooked);
            } else if let Some(cooked) = self.material_cooked.get(&target.graph) {
                snapshot.cooked.clone_from(cooked);
            }
        }

        Ok(snapshot)
    }

    pub fn inspect_documents(&self) -> Value {
        json!(self.open_packages().into_iter().map(|(id, package, path, modified)| json!({
            "id": id, "name": package.name, "path": path, "modified": modified,
            "active": id == self.document_id,
            "folders": package.folder_paths(),
            "graphs": package.graphs.iter().enumerate().map(|(index, graph)| json!({"index": index, "name": graph.name, "path": graph.sbs_path(), "kind": graph.kind()})).collect::<Vec<_>>()
        })).collect::<Vec<_>>())
    }
}

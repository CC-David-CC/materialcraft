use crate::snapshot::Snapshot;
use materialcraft_core::Package;
use std::collections::BTreeMap;

/// Snapshot stacks and gesture boundaries shared by active and inactive documents
#[derive(Default)]
pub(crate) struct DocumentHistory {
    /// Counts edits even if a gesture merges or the retained stack is already full
    pub(crate) edits: u64,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    merge_key: Option<String>,
    /// Sidecars committed while older snapshots were on either history stack.
    pub(crate) migrated_packages: BTreeMap<String, String>,
}

impl DocumentHistory {
    pub(crate) fn record(&mut self, snapshot: Snapshot, key: Option<&str>, limit: usize) {
        self.edits = self.edits.wrapping_add(1);

        // Retain the state before a gesture, while each edit still has its own rollback snapshot
        if key.is_none() || self.merge_key.as_deref() != key || self.undo.is_empty() {
            self.undo.push(snapshot);
        }

        self.redo.clear();
        self.trim(limit);
        self.merge_key = key.map(str::to_owned);
    }

    pub(crate) fn trim(&mut self, limit: usize) {
        // Both stacks pop from the end, so discard their most distant states first
        self.undo.drain(..self.undo.len().saturating_sub(limit));
        self.redo.drain(..self.redo.len().saturating_sub(limit));
    }

    pub(crate) fn finish_edit(&mut self) {
        self.merge_key = None;
    }

    /// Takes back the gesture still open (merged edits since the last [`Self::finish_edit`]): the state before it,
    /// leaving no undo or redo step. `None` when no gesture is open.
    pub(crate) fn cancel(&mut self) -> Option<Snapshot> {
        self.merge_key.take()?;
        self.undo.pop()
    }

    pub(crate) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// A successful save supersedes every previous clean state, including one on
    /// the redo stack. A delayed write may have saved a state already in history.
    pub(crate) fn move_save_point(&mut self, saved: impl Fn(&Package) -> bool) {
        for snapshot in self.undo.iter_mut().chain(&mut self.redo) {
            snapshot.modified = !saved(&snapshot.pkg);
        }
    }

    /// The package of the newest recorded state that was unmodified: a save point the redo stack holds (an undo past a
    /// save), else the one the undo stack holds (the state the first edit after an open or a save started from).
    pub(crate) fn unmodified(&self) -> Option<&Package> {
        self.redo.iter().rev().chain(self.undo.iter().rev()).find(|snapshot| !snapshot.modified).map(|snapshot| &snapshot.pkg)
    }

    pub(crate) fn labels(&self) -> Vec<String> {
        self.undo.iter().map(|snapshot| snapshot.label.clone()).collect()
    }

    // Resolve only the restored snapshot so a save does not copy every shared graph in history
    fn restore_links(&self, snapshot: &mut Package, current: &Package) {
        materialcraft_formats::project::remap_package_references(snapshot, &self.migrated_packages);
        let mut targets = crate::linked_files::alias_targets(snapshot);
        let active = crate::linked_files::alias_targets(current);
        if targets != active {
            // An absent link may be the one being undeleted. Only supersede its old target
            // when the current document resolved that alias, including a library fallback.
            for file in crate::linked_packages::references(current).filter(|file| file.starts_with("sbs://")) {
                targets.remove(file);
            }
            targets.extend(active);
            crate::linked_files::restore_aliases(snapshot);
            crate::linked_files::apply_aliases(snapshot, &targets);
        }
    }

    pub(crate) fn undo(&mut self, mut current: Snapshot, limit: usize) -> Option<Snapshot> {
        let mut snapshot = self.undo.pop()?;
        self.restore_links(&mut snapshot.pkg, &current.pkg);
        current.label.clone_from(&snapshot.label);
        self.redo.push(current);
        self.trim(limit);
        self.finish_edit();
        Some(snapshot)
    }

    pub(crate) fn redo(&mut self, mut current: Snapshot, limit: usize) -> Option<Snapshot> {
        let mut snapshot = self.redo.pop()?;
        self.restore_links(&mut snapshot.pkg, &current.pkg);
        current.label.clone_from(&snapshot.label);
        self.undo.push(current);
        self.trim(limit);
        self.finish_edit();
        Some(snapshot)
    }

    pub(crate) fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.migrated_packages.clear();
        self.finish_edit();
    }
}

//! The folders and filters the user added to the library tree.

use serde::{Deserialize, Serialize};

use super::{FilterRule, UserItem, UserItemKind};

/// The tree key prefix of a user folder or filter.
pub const USER_PREFIX: &str = "@user/";

/// The folders and filters the user added to the library tree, in the order they were added. Kept with the window
/// state, so they come back in the next session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LibraryUserItems {
    /// Every folder and filter.
    pub items: Vec<UserItem>,
    /// The next ID to try when extending the current range.
    pub next_id: u32,
}

impl LibraryUserItems {
    /// The most folders and filters kept.
    pub const MAX_ITEMS: usize = 512;
    /// The most rules a filter keeps.
    pub const MAX_RULES: usize = 32;
    /// The most characters a name keeps.
    pub const MAX_NAME: usize = 128;

    /// The tree key of the item `id`.
    pub fn key(id: u32) -> String {
        format!("{USER_PREFIX}{id}")
    }

    /// Whether `key` names a user item.
    pub fn is_user(key: &str) -> bool {
        key.starts_with(USER_PREFIX)
    }

    /// The item the tree key `key` names.
    pub fn get(&self, key: &str) -> Option<&UserItem> {
        let id = key.strip_prefix(USER_PREFIX)?.parse::<u32>().ok()?;
        self.items.iter().find(|item| item.id == id)
    }

    /// The item the tree key `key` names, to change.
    pub fn get_mut(&mut self, key: &str) -> Option<&mut UserItem> {
        let id = key.strip_prefix(USER_PREFIX)?.parse::<u32>().ok()?;
        self.items.iter_mut().find(|item| item.id == id)
    }

    /// The items under the row `parent`, in the order they were added.
    pub fn children<'a>(&'a self, parent: &'a str) -> impl Iterator<Item = &'a UserItem> + 'a {
        self.items.iter().filter(move |item| item.parent == parent)
    }

    /// The first name `stem`, `stem 2`, `stem 3`... that no item under `parent` has, or for a numbered stem the first
    /// of `stem 1`, `stem 2`...
    fn free_name(&self, parent: &str, stem: &str, numbered: bool) -> String {
        let taken = |name: &str| self.children(parent).any(|item| item.name == name);
        let first = if numbered { 1 } else { 2 };
        if !numbered && !taken(stem) {
            return stem.to_string();
        }

        (first..).map(|n| format!("{stem} {n}")).find(|name| !taken(name)).unwrap_or_else(|| stem.to_string())
    }

    /// Adds `kind` named `name` under `parent` and returns its key, or `None` once the list is full.
    fn add(&mut self, parent: &str, name: String, kind: UserItemKind) -> Option<String> {
        if self.items.len() >= Self::MAX_ITEMS {
            return None;
        }

        let highest_id = self.items.iter().map(|item| item.id).max();
        let id = match highest_id {
            // The item cap leaves at least one free ID below it when the counter saturates
            Some(u32::MAX) => (0..Self::MAX_ITEMS as u32).find(|id| self.items.iter().all(|item| item.id != *id))?,
            highest => self.next_id.max(highest.map_or(0, |id| id + 1)),
        };

        self.next_id = id.saturating_add(1);
        self.items.push(UserItem { id, parent: parent.to_string(), name, kind });

        Some(Self::key(id))
    }

    /// Adds a folder at the root, named `stem 1`, `stem 2`... (`stem` is the translated "Folder"), and returns its key.
    pub fn add_folder(&mut self, stem: &str) -> Option<String> {
        let name = self.free_name("", stem, true);
        self.add("", name, UserItemKind::Folder)
    }

    /// Adds a filter under `parent` with one rule that passes every entry, named `stem` (the translated "Filter"), and
    /// returns its key.
    pub fn add_filter(&mut self, parent: &str, stem: &str) -> Option<String> {
        let name = self.free_name(parent, stem, false);
        self.add(parent, name, UserItemKind::Filter { rules: vec![FilterRule::default()] })
    }

    /// Removes the item `key` and everything under it; returns whether anything went.
    pub fn remove(&mut self, key: &str) -> bool {
        let mut gone = vec![key.to_string()];
        let mut at = 0;
        while let Some(parent) = gone.get(at).cloned() {
            // Visit each key once even if saved parents form a cycle
            for child in self.children(&parent).map(|item| Self::key(item.id)) {
                if !gone.contains(&child) {
                    gone.push(child);
                }
            }
            at += 1;
        }

        let before = self.items.len();
        self.items.retain(|item| !gone.contains(&Self::key(item.id)));

        self.items.len() != before
    }

    /// Renames the item `key` to `name`, trimmed and cut to the longest name kept; an empty name changes nothing.
    pub fn rename(&mut self, key: &str, name: &str) -> bool {
        let name: String = name.trim().chars().take(Self::MAX_NAME).collect();

        match self.get_mut(key) {
            Some(item) if !name.is_empty() && item.name != name => {
                item.name = name;
                true
            }
            _ => false,
        }
    }

    /// The rules of the filter `key`, or `None` for a folder or another key.
    pub fn rules(&self, key: &str) -> Option<&[FilterRule]> {
        match &self.get(key)?.kind {
            UserItemKind::Filter { rules } => Some(rules),
            UserItemKind::Folder => None,
        }
    }

    /// The rules of the filter `key`, to change.
    pub fn rules_mut(&mut self, key: &str) -> Option<&mut Vec<FilterRule>> {
        match &mut self.get_mut(key)?.kind {
            UserItemKind::Filter { rules } => Some(rules),
            UserItemKind::Folder => None,
        }
    }
}

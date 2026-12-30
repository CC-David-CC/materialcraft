//! A folder or filter the user added to the library tree.

use serde::{Deserialize, Serialize};

use super::UserItemKind;

/// A folder or filter the user added to the library tree, under a top category, under a folder, or at the root.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserItem {
    /// Unique among the user's items; the tree key is `@user/<id>`.
    pub id: u32,
    /// The tree key of the row it sits under: a top category, a folder's key, or empty for the root.
    pub parent: String,
    /// The name the tree shows.
    pub name: String,
    /// What it is.
    #[serde(flatten)]
    pub kind: UserItemKind,
}

impl UserItem {
    /// Whether the item is a filter.
    pub fn is_filter(&self) -> bool {
        matches!(self.kind, UserItemKind::Filter { .. })
    }
}

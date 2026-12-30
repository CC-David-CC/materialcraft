//! What a folder or filter of the library holds.

use serde::{Deserialize, Serialize};

use super::FilterRule;

/// A user row of the library tree: a folder that holds filters, or a filter that shows the entries passing its rules.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum UserItemKind {
    /// A folder: it shows no entries of its own.
    Folder,
    /// A filter over the whole library.
    Filter {
        /// The rules every shown entry passes.
        rules: Vec<FilterRule>,
    },
}

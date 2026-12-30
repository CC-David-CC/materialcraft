use serde::{Deserialize, Serialize};

/// The alternate ways New Graph can group its template list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TemplateGrouping {
    Package,
    Directory,
}

impl TemplateGrouping {
    // The public settings field predates the serialized directory name
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Package => "package",
            Self::Directory => "folder",
        }
    }

    pub(crate) fn from_key(key: &str) -> Option<Self> {
        match key {
            "package" => Some(Self::Package),
            "folder" => Some(Self::Directory),
            _ => None,
        }
    }
}

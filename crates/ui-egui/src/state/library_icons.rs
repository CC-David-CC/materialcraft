use serde::{Deserialize, Serialize};

/// How big the Library's tiles are
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LibraryIcons {
    /// Large pictures with their names under them.
    Large,
    /// Medium pictures with their names under them, the reference's default.
    #[default]
    Medium,
    /// Small pictures with their names beside them, in columns.
    Small,
    /// Icons with their names beside them on one line, in columns.
    Tiny,
}

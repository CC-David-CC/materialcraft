use serde::{Deserialize, Serialize};

/// The alternate ways New Graph can group its template list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TemplateGrouping {
    Package,
    Directory,
}

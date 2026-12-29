use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
pub struct NewGraphParams {
    /// Built-in or open-package template identifier returned by graph.templates
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Parent width in pixels, from 1 to 8192
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    /// Parent height in pixels. Defaults to the template's aspect ratio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Material, function or package, in lowercase. Omit to infer from the template.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Destination package ID. Omit for the current package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<u64>,
    /// Create in a fresh package instead of an existing document.
    #[serde(default, rename = "newPackage", skip_serializing_if = "Option::is_none")]
    pub new_package: Option<bool>,
}

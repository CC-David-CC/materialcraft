use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{MaterialValue, Shader};

/// A material added to the 3D view's scene besides the default one: its own shader and parameter values, painted on the
/// mesh parts it is given. Every material reads the same graph outputs
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SceneMaterial {
    pub name: String,
    /// The mesh's material groups (OBJ `usemtl`, glTF materials, the built-in meshes' parts) it paints; the default
    /// material paints the rest
    pub parts: Vec<String>,
    pub shader: Shader,
    /// Material overrides by id, including explicit defaults for graph values.
    pub material: BTreeMap<String, MaterialValue>,
    /// Ids of parameters switched off
    pub disabled: BTreeSet<String>,
}

impl SceneMaterial {
    /// Its values differ from a new material's
    pub fn overridden(&self) -> bool {
        !self.material.is_empty() || !self.disabled.is_empty()
    }
}

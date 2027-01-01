use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct NodeAddParams {
    /// Node definition id from `library_list`, e.g. `uniform`, `blend`, `levels`, `normal`, `output`
    pub def: String,
    /// Graph position `[x, y]` (default: right of `connectFrom`, else the origin)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f32; 2]>,
    /// Parameter values by id (see `library_list`): numbers, `[x, y]`, `"#rrggbb"`, enum indices
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
    /// Wire an existing node's output into the new node's first compatible input.
    #[serde(default, rename = "connectFrom", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "connection_schema")]
    pub connect_from: Option<Value>,
}

fn connection_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": "object",
        "required": ["node"],
        "properties": {
            "node": {"type": "integer", "minimum": 0, "description": "Source ID returned by node_add or session_inspect"},
            "port": {"type": "string", "default": "output"}
        }
    })
}

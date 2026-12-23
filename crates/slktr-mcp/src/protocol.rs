//! JSON-RPC 2.0 and MCP message types.

use serde::Serialize;
use serde_json::Value;

/// Newest first. A client asking for anything else is offered the newest.
pub const PROTOCOL_VERSIONS: [&str; 2] = ["2025-03-26", "2024-11-05"];
/// Largest accepted input line, excluding the newline.
pub const MAX_FRAME_BYTES: usize = 512 * 1024;

pub const PARSE_ERROR: i32 = -32700;
pub const INVALID_REQUEST: i32 = -32600;
pub const METHOD_NOT_FOUND: i32 = -32601;
/// Also an unknown tool, as MCP specifies.
pub const INVALID_PARAMS: i32 = -32602;
pub const INTERNAL_ERROR: i32 = -32603;
/// MCP: unknown resource URI.
pub const RESOURCE_NOT_FOUND: i32 = -32002;

/// One entry of `tools/list`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDefinition {
    pub name: &'static str,
    /// Written for the model: what it does, when to use it, what it returns.
    pub description: &'static str,
    pub input_schema: Value,
    pub annotations: ToolAnnotations,
}

/// Hints clients use to decide what needs the user's approval.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolAnnotations {
    pub title: &'static str,
    pub read_only_hint: bool,
    pub destructive_hint: bool,
    pub idempotent_hint: bool,
    pub open_world_hint: bool,
}

//! The tool catalog.

mod args;
mod equipment;
pub mod library;
pub mod live;
mod rules;
#[cfg(test)]
mod tests;
mod transfer;

use crate::context::Context;
use crate::protocol::{ToolAnnotations, ToolDefinition};
use serde::Serialize;
use serde_json::{Value, json};
use slktr_core::ops::OpError;
use slktr_ipc::IpcError;

#[derive(Debug)]
pub enum ToolError {
    /// No such tool. JSON-RPC `INVALID_PARAMS`.
    UnknownTool,
    /// The arguments do not fit the schema or contradict each other. JSON-RPC `INVALID_PARAMS`.
    /// The message says what to change.
    InvalidParams(String),
    /// The tool ran and could not do it. A normal result with `isError: true` and this payload.
    Failed(Failure),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Failure {
    /// `not_running`, `refused`, `timeout`, `busy`, `unauthorized`, `config` or `ipc` from the
    /// app connection; `failed` for library, file and lookup problems.
    pub kind: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rpc_code: Option<i32>,
}

impl ToolError {
    fn failed(message: impl Into<String>) -> Self {
        Self::Failed(Failure {
            kind: "failed",
            message: message.into(),
            rpc_code: None,
        })
    }
}

impl From<OpError> for ToolError {
    fn from(error: OpError) -> Self {
        match error {
            OpError::Invalid(message) => Self::InvalidParams(message),
            OpError::Failed(message) => Self::failed(message),
        }
    }
}

impl From<IpcError> for ToolError {
    fn from(error: IpcError) -> Self {
        let kind = error.kind();
        let rpc_code = match &error {
            IpcError::Rpc(rpc) => Some(rpc.code),
            _ => None,
        };
        let mut message = error.to_string();
        match kind {
            "not_running" => message.push_str(
                "; start SLKTR, then try again (right after launch, retrying for a few seconds \
                 is enough)",
            ),
            "unauthorized" => message.push_str(
                "; set SLKTR_IPC_TOKEN for this MCP server to the token SLKTR was started with",
            ),
            _ => {}
        }
        Self::Failed(Failure {
            kind,
            message,
            rpc_code,
        })
    }
}

/// All tools, in a stable order. Each `input_schema` is a JSON Schema object with
/// `additionalProperties: false`, a description per property, and the bounds the handler enforces.
pub fn definitions() -> Vec<ToolDefinition> {
    let mut tools = live::definitions();
    tools.extend(library::definitions());
    tools.extend(equipment::definitions());
    tools
}

/// Runs a tool. `arguments` is an object; the server passes `{}` when the client sent none.
/// The value is serialized into the text content by the server, which also redacts it.
pub fn call(ctx: &Context, name: &str, arguments: Value) -> Result<Value, ToolError> {
    let tool = definitions()
        .into_iter()
        .find(|tool| tool.name == name)
        .ok_or(ToolError::UnknownTool)?;
    let arguments = args::check(&tool.input_schema, arguments)?;
    if name.starts_with("slktr_test_") {
        equipment::call(ctx, name, arguments)
    } else if name.starts_with("slktr_deck_")
        || name.starts_with("slktr_app_")
        || name.starts_with("slktr_mic_")
        || name.starts_with("slktr_fx_")
        || name.starts_with("slktr_audio_")
        || name.starts_with("slktr_dvs_")
        || name.starts_with("slktr_midi_")
        || name.starts_with("slktr_record_")
        || name.starts_with("slktr_update_")
        || name == "slktr_status"
    {
        live::call(ctx, name, arguments)
    } else if name == "slktr_usb_export" {
        transfer::call(ctx, name, arguments)
    } else {
        library::call(ctx, name, arguments)
    }
}

fn to_value(result: &impl Serialize) -> Result<Value, ToolError> {
    serde_json::to_value(result)
        .map_err(|error| ToolError::failed(format!("cannot encode the result: {error}")))
}

/// An object schema that accepts nothing but `properties`.
fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

#[derive(Clone, Copy)]
enum Effect {
    Read,
    /// Additive or reversible.
    Change,
    /// Can overwrite something the user made.
    Overwrite,
}

fn tool(
    name: &'static str,
    title: &'static str,
    effect: Effect,
    idempotent: bool,
    description: &'static str,
    input_schema: Value,
) -> ToolDefinition {
    ToolDefinition {
        name,
        description,
        input_schema,
        annotations: ToolAnnotations {
            title,
            read_only_hint: matches!(effect, Effect::Read),
            destructive_hint: matches!(effect, Effect::Overwrite),
            idempotent_hint: idempotent,
            open_world_hint: false,
        },
    }
}

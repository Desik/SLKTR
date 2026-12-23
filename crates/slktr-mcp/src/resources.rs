//! Read-only snapshots: `slktr://status`, `slktr://crates` and `slktr://smart-crates`.

use crate::context::Context;
use crate::tools::{Failure, ToolError, library, live};
use serde::Serialize;
use serde_json::{Value, json};

const STATUS: &str = "slktr://status";
const CRATES: &str = "slktr://crates";
const SMART_CRATES: &str = "slktr://smart-crates";

/// The `resources` array of `resources/list`.
pub fn list() -> Value {
    let entry = |uri: &str, name: &str, description: &str| {
        json!({
            "uri": uri,
            "name": name,
            "description": description,
            "mimeType": "application/json",
        })
    };
    json!([
        entry(
            STATUS,
            "SLKTR status",
            "Whether SLKTR is running and, if so, what both decks and the mixer are doing",
        ),
        entry(
            CRATES,
            "Crates",
            "The library's crates and their track counts"
        ),
        entry(
            SMART_CRATES,
            "Smart Crates",
            "The library's Smart Crates, their rules and matching track counts",
        ),
    ])
}

/// The JSON behind a URI, or `None` when the URI is unknown.
///
/// `slktr://status` is `{"running":true, ...the slktr_status result}` or `{"running":false}` when
/// SLKTR is not running; other problems are errors. The crate resources equal the results of
/// `slktr_crates_list` and `slktr_smart_crates_list`.
pub fn read(ctx: &Context, uri: &str) -> Option<Result<Value, ToolError>> {
    match uri {
        STATUS => Some(status(ctx)),
        CRATES => Some(library::crates_list(ctx).and_then(to_json)),
        SMART_CRATES => Some(library::smart_crates_list(ctx).and_then(to_json)),
        _ => None,
    }
}

fn status(ctx: &Context) -> Result<Value, ToolError> {
    match live::status(ctx) {
        Ok(status) => {
            let mut status = to_json(status)?;
            if let Value::Object(members) = &mut status {
                members.insert("running".into(), Value::Bool(true));
            }
            Ok(status)
        }
        Err(ToolError::Failed(failure)) if failure.kind == "not_running" => {
            Ok(json!({ "running": false }))
        }
        Err(error) => Err(error),
    }
}

fn to_json<T: Serialize>(report: T) -> Result<Value, ToolError> {
    serde_json::to_value(report).map_err(|error| {
        ToolError::Failed(Failure {
            kind: "failed",
            message: format!("cannot encode the result: {error}"),
            rpc_code: None,
        })
    })
}

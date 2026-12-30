//! The stdio loop and method routing.

use crate::context::Context;
use crate::protocol::{
    INTERNAL_ERROR, INVALID_PARAMS, INVALID_REQUEST, MAX_FRAME_BYTES, METHOD_NOT_FOUND,
    PARSE_ERROR, PROTOCOL_VERSIONS, RESOURCE_NOT_FOUND,
};
use crate::tools::{self, ToolError};
use crate::{redact, resources};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::io::{self, BufRead, Write};
use std::panic::{self, AssertUnwindSafe};

/// Told to the model on connection.
const INSTRUCTIONS: &str = "\
Controls the SLKTR DJ and dub app and its music library. \
Tracks are identified by their path_key, as returned by the library tools. \
A track loaded on a deck is left paused; start playback separately. \
Deck commands return before the audio engine has applied them, so read the status again to \
confirm a change. \
Library tools work without the app running; deck and status tools need it. \
Right after launching the app they may fail with not_running for a few seconds; retry then. \
Analysis runs in small batches: repeat the call while tracks remain. \
BPM values include the user's half/double correction. Keys use standard notation such as Am, \
with the Camelot code (such as 8A) alongside. \
Guided equipment tests: give the person one step at a time in their language, say when a step \
waits for them, and never answer an eye or ear question for them. Ask before anything that \
makes sound, start only when the person agrees with the speakers low, and read the report to \
them before they share it.";

/// Serves until end of input. Returns an error only when input or output breaks; a closed output
/// counts as the client having left.
///
/// - One JSON-RPC message or batch per line, answered in order and flushed at once.
/// - An oversized line is answered with `INVALID_REQUEST` and skipped without buffering it.
/// - Notifications are never answered.
/// - A panic in a tool becomes `INTERNAL_ERROR`; the server goes on.
pub fn serve(ctx: &Context, input: &mut dyn BufRead, output: &mut dyn Write) -> io::Result<()> {
    let mut line = Vec::new();
    loop {
        let reply = match read_line(input, &mut line)? {
            Line::End => return Ok(()),
            Line::Oversized => Some(error_response(
                Value::Null,
                RpcError::new(
                    INVALID_REQUEST,
                    format!("message exceeds {MAX_FRAME_BYTES} bytes"),
                ),
            )),
            Line::Complete => handle_line(ctx, &line),
        };
        let Some(reply) = reply else {
            continue;
        };
        let mut frame = reply.to_string().into_bytes();
        frame.push(b'\n');
        match output.write_all(&frame).and_then(|()| output.flush()) {
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
            outcome => outcome?,
        }
    }
}

enum Line {
    Complete,
    /// Longer than [`MAX_FRAME_BYTES`]; already consumed through its newline.
    Oversized,
    End,
}

/// Reads one line into `line`, without its `\n` or `\r\n`. The last line needs no newline.
fn read_line(input: &mut dyn BufRead, line: &mut Vec<u8>) -> io::Result<Line> {
    line.clear();
    let mut oversized = false;
    loop {
        let chunk = match input.fill_buf() {
            Ok(chunk) => chunk,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if chunk.is_empty() {
            if line.is_empty() && !oversized {
                return Ok(Line::End);
            }
            break;
        }
        let newline = chunk.iter().position(|&byte| byte == b'\n');
        let part = &chunk[..newline.unwrap_or(chunk.len())];
        // One byte of slack for the `\r`.
        if !oversized && line.len() + part.len() <= MAX_FRAME_BYTES + 1 {
            line.extend_from_slice(part);
        } else {
            oversized = true;
            line.clear();
        }
        let used = newline.map_or(chunk.len(), |at| at + 1);
        input.consume(used);
        if newline.is_some() {
            break;
        }
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(if oversized || line.len() > MAX_FRAME_BYTES {
        Line::Oversized
    } else {
        Line::Complete
    })
}

// ── JSON-RPC ──────────────────────────────────────────────────────────────────────────────

struct RpcError {
    code: i32,
    message: String,
    data: Option<Value>,
}

impl RpcError {
    fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
}

/// The only way to build an error answer, so nothing in one escapes redaction.
fn error_response(id: Value, error: RpcError) -> Value {
    let mut body = json!({ "code": error.code, "message": redact::text(&error.message) });
    if let Some(mut data) = error.data {
        redact::value(&mut data);
        body["data"] = data;
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": body })
}

fn handle_line(ctx: &Context, line: &[u8]) -> Option<Value> {
    if line.iter().all(u8::is_ascii_whitespace) {
        return None;
    }
    let message = std::str::from_utf8(line)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(text).ok());
    match message {
        None => Some(error_response(
            Value::Null,
            RpcError::new(PARSE_ERROR, "invalid JSON"),
        )),
        Some(Value::Array(batch)) if batch.is_empty() => Some(error_response(
            Value::Null,
            RpcError::new(INVALID_REQUEST, "empty batch"),
        )),
        Some(Value::Array(batch)) => {
            let replies: Vec<Value> = batch
                .into_iter()
                .filter_map(|message| handle_message(ctx, message, true))
                .collect();
            (!replies.is_empty()).then_some(Value::Array(replies))
        }
        Some(message) => handle_message(ctx, message, false),
    }
}

/// `None` for notifications and for responses, which get no answer.
fn handle_message(ctx: &Context, message: Value, in_batch: bool) -> Option<Value> {
    let invalid =
        |id: Value, why: &str| Some(error_response(id, RpcError::new(INVALID_REQUEST, why)));
    let Value::Object(mut message) = message else {
        return invalid(Value::Null, "a message must be a JSON object");
    };
    if !message.contains_key("method")
        && (message.contains_key("result") || message.contains_key("error"))
    {
        return None;
    }
    let id = match message.remove("id")? {
        id @ Value::String(_) => id,
        Value::Number(id) if id.is_i64() || id.is_u64() => Value::Number(id),
        _ => return invalid(Value::Null, "id must be a string or an integer"),
    };
    if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return invalid(id, "jsonrpc must be \"2.0\"");
    }
    let Some(Value::String(method)) = message.remove("method") else {
        return invalid(id, "method must be a string");
    };
    if in_batch && method == "initialize" {
        return invalid(id, "initialize cannot be part of a batch");
    }
    // Some clients send `null` for "none", here and for tool arguments.
    let outcome = match message.remove("params") {
        None | Some(Value::Null) => dispatch_guarded(ctx, &method, Map::new()),
        Some(Value::Object(params)) => dispatch_guarded(ctx, &method, params),
        Some(_) => Err(RpcError::new(INVALID_PARAMS, "params must be an object")),
    };
    Some(match outcome {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(error) => error_response(id, error),
    })
}

/// A panic fails its request only. The panic hook has already logged it.
fn dispatch_guarded(
    ctx: &Context,
    method: &str,
    params: Map<String, Value>,
) -> Result<Value, RpcError> {
    panic::catch_unwind(AssertUnwindSafe(|| dispatch(ctx, method, params)))
        .unwrap_or_else(|_| Err(RpcError::new(INTERNAL_ERROR, "internal error")))
}

// ── MCP ───────────────────────────────────────────────────────────────────────────────────

/// Requests are served even before `initialize`: many tools probe a server without it, and no
/// method depends on what it negotiates.
fn dispatch(ctx: &Context, method: &str, params: Map<String, Value>) -> Result<Value, RpcError> {
    match method {
        "initialize" => initialize(&params),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": encode(&tools::definitions())? })),
        "tools/call" => call_tool(ctx, params),
        "resources/list" => Ok(json!({ "resources": resources::list() })),
        // Clients probe it.
        "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
        "resources/read" => read_resource(ctx, &params),
        _ => Err(RpcError::new(
            METHOD_NOT_FOUND,
            format!("unknown method: {method}"),
        )),
    }
}

fn encode<T: Serialize>(value: &T) -> Result<Value, RpcError> {
    serde_json::to_value(value)
        .map_err(|error| RpcError::new(INTERNAL_ERROR, format!("cannot encode: {error}")))
}

fn string_param<'a>(params: &'a Map<String, Value>, name: &str) -> Result<&'a str, RpcError> {
    params
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::new(INVALID_PARAMS, format!("{name} must be a string")))
}

fn initialize(params: &Map<String, Value>) -> Result<Value, RpcError> {
    let requested = string_param(params, "protocolVersion")?;
    let version = PROTOCOL_VERSIONS
        .into_iter()
        .find(|&version| version == requested)
        .unwrap_or(PROTOCOL_VERSIONS[0]);
    Ok(json!({
        "protocolVersion": version,
        "capabilities": { "tools": {}, "resources": {} },
        "serverInfo": { "name": "slktr-mcp", "version": env!("CARGO_PKG_VERSION") },
        "instructions": INSTRUCTIONS,
    }))
}

fn call_tool(ctx: &Context, mut params: Map<String, Value>) -> Result<Value, RpcError> {
    let arguments = match params.remove("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(arguments @ Value::Object(_)) => arguments,
        Some(_) => return Err(RpcError::new(INVALID_PARAMS, "arguments must be an object")),
    };
    let name = string_param(&params, "name")?;
    let (mut payload, is_error) = match tools::call(ctx, name, arguments) {
        Ok(result) => (result, false),
        Err(ToolError::Failed(failure)) => (json!({ "error": encode(&failure)? }), true),
        Err(ToolError::UnknownTool) => {
            return Err(RpcError::new(
                INVALID_PARAMS,
                format!("unknown tool: {name}; see tools/list"),
            ));
        }
        Err(ToolError::InvalidParams(problem)) => {
            return Err(RpcError::new(
                INVALID_PARAMS,
                format!("invalid arguments for {name}: {problem}"),
            ));
        }
    };
    // Before serializing, so escaping cannot hide a token.
    redact::value(&mut payload);
    Ok(json!({
        "content": [{ "type": "text", "text": payload.to_string() }],
        "isError": is_error,
    }))
}

fn read_resource(ctx: &Context, params: &Map<String, Value>) -> Result<Value, RpcError> {
    let uri = string_param(params, "uri")?;
    match resources::read(ctx, uri) {
        None => Err(RpcError {
            code: RESOURCE_NOT_FOUND,
            message: format!("resource not found: {uri}"),
            data: Some(json!({ "uri": uri })),
        }),
        Some(Ok(mut payload)) => {
            redact::value(&mut payload);
            Ok(json!({
                "contents": [{
                    "uri": redact::text(uri),
                    "mimeType": "application/json",
                    "text": payload.to_string(),
                }],
            }))
        }
        Some(Err(ToolError::Failed(failure))) => Err(RpcError {
            code: INTERNAL_ERROR,
            data: Some(encode(&failure)?),
            message: failure.message,
        }),
        // Resources take no arguments, so neither can come from the client.
        Some(Err(ToolError::UnknownTool | ToolError::InvalidParams(_))) => {
            Err(RpcError::new(INTERNAL_ERROR, "internal error"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;
    use std::path::PathBuf;

    /// Only methods that touch neither the library nor the app.
    fn replies(input: &[u8]) -> Vec<Value> {
        let ctx = Context {
            db: PathBuf::new(),
            target: Err("no app in tests".into()),
            no_reload: true,
        };
        let mut output = Vec::new();
        // A small buffer, so lines arrive in pieces.
        serve(&ctx, &mut BufReader::with_capacity(7, input), &mut output).unwrap();
        std::str::from_utf8(&output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn ping(id: u32) -> String {
        format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"ping"}}"#)
    }

    #[test]
    fn messages_are_framed_and_answered_by_the_protocol_rules() {
        // Line limit and missing final newline.
        {
            let at_limit = ping(1) + &" ".repeat(MAX_FRAME_BYTES - ping(1).len());
            let over = "x".repeat(MAX_FRAME_BYTES + 1);
            let huge = "x".repeat(3 * MAX_FRAME_BYTES);
            let input = format!("{at_limit}\r\n{over}\n\n{huge}\n{}", ping(2));
            let replies = replies(input.as_bytes());
            let summary: Vec<_> = replies
                .iter()
                .map(|r| (r["id"].as_u64(), r["error"]["code"].as_i64()))
                .collect();
            let too_long = (None, Some(i64::from(INVALID_REQUEST)));
            assert_eq!(
                summary,
                [(Some(1), None), too_long, too_long, (Some(2), None)]
            );

            let mut line = Vec::new();
            let mut input = BufReader::with_capacity(64, huge.as_bytes());
            assert!(matches!(
                read_line(&mut input, &mut line),
                Ok(Line::Oversized)
            ));
            assert!(line.capacity() <= 2 * (MAX_FRAME_BYTES + 1));
        }
        // Requests batches and invalid messages are answered but notifications are not.
        {
            let note = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
            let init = r#"{"jsonrpc":"2.0","id":9,"method":"initialize","params":{}}"#;
            let nope = r#"{"jsonrpc":"2.0","id":"m","method":"nope"}"#;
            let ping = ping(1);
            let bad = INVALID_REQUEST;
            for (line, expected) in [
                (ping.as_str(), json!([[1, null]])),
                (nope, json!([["m", METHOD_NOT_FOUND]])),
                ("{not json", json!([[null, PARSE_ERROR]])),
                ("5", json!([[null, bad]])),
                (
                    r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#,
                    json!([[1, bad]]),
                ),
                (
                    r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#,
                    json!([[null, bad]]),
                ),
                (
                    r#"{"jsonrpc":"2.0","id":1.5,"method":"ping"}"#,
                    json!([[null, bad]]),
                ),
                (
                    r#"{"jsonrpc":"2.0","id":{},"method":"ping"}"#,
                    json!([[null, bad]]),
                ),
                // Nothing to answer: a notification, a response, a blank line.
                (note, json!([])),
                (r#"{"jsonrpc":"2.0","id":3,"result":{}}"#, json!([])),
                ("   \r", json!([])),
                ("[]", json!([[null, bad]])),
                (&format!("[{note},{note}]"), json!([])),
                (
                    &format!("[{ping},{note},{nope},{init},5]"),
                    json!([[[1, null], ["m", METHOD_NOT_FOUND], [9, bad], [null, bad]]]),
                ),
            ] {
                assert_eq!(answers(line), expected, "{line}");
            }
        }
    }

    /// The id and error code of each answer to `line`; the code is null for a result.
    fn answers(line: &str) -> Value {
        fn summary(reply: &Value) -> Value {
            if let Value::Array(batch) = reply {
                return batch.iter().map(summary).collect();
            }
            assert_ne!(reply.get("result").is_some(), reply.get("error").is_some());
            json!([reply["id"], reply["error"]["code"]])
        }
        replies(line.as_bytes()).iter().map(summary).collect()
    }
}

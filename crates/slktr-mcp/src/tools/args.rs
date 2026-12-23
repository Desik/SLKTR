//! Argument decoding. The schema is checked first, so messages name the field and what it takes.

use super::ToolError;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

fn invalid(message: impl Into<String>) -> ToolError {
    ToolError::InvalidParams(message.into())
}

/// Checks `arguments` against the subset of JSON Schema the tools use. `null` members count as
/// absent.
pub fn check(schema: &Value, arguments: Value) -> Result<Value, ToolError> {
    let Value::Object(mut arguments) = arguments else {
        return Err(invalid("arguments must be an object"));
    };
    arguments.retain(|_, value| !value.is_null());
    let none = Map::new();
    let properties = schema["properties"].as_object().unwrap_or(&none);
    if let Some(unknown) = arguments.keys().find(|key| !properties.contains_key(*key)) {
        let allowed: Vec<&str> = properties.keys().map(String::as_str).collect();
        return Err(invalid(if allowed.is_empty() {
            format!("unknown field `{unknown}`; this tool takes no arguments")
        } else {
            format!(
                "unknown field `{unknown}`; allowed fields: {}",
                allowed.join(", ")
            )
        }));
    }
    let required = schema["required"].as_array().into_iter().flatten();
    for name in required.filter_map(Value::as_str) {
        if !arguments.contains_key(name) {
            return Err(invalid(format!("missing required field `{name}`")));
        }
    }
    for (name, value) in &arguments {
        check_value(name, &properties[name], value)?;
    }
    Ok(Value::Object(arguments))
}

fn check_value(name: &str, schema: &Value, value: &Value) -> Result<(), ToolError> {
    let kind = schema["type"].as_str().unwrap_or_default();
    let fits = match kind {
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => true,
    };
    if !fits {
        let article = if matches!(kind, "integer" | "array" | "object") {
            "an"
        } else {
            "a"
        };
        return Err(invalid(format!("`{name}` must be {article} {kind}")));
    }
    if let Some(allowed) = schema["enum"].as_array()
        && !allowed.contains(value)
    {
        let allowed: Vec<&str> = allowed.iter().filter_map(Value::as_str).collect();
        return Err(invalid(format!(
            "`{name}` must be one of: {}",
            allowed.join(", ")
        )));
    }
    if let Some(number) = value.as_f64() {
        if let Some(min) = schema["minimum"].as_f64()
            && number < min
        {
            return Err(invalid(format!(
                "`{name}` must be at least {}",
                schema["minimum"]
            )));
        }
        if let Some(max) = schema["maximum"].as_f64()
            && number > max
        {
            return Err(invalid(format!(
                "`{name}` must be at most {}",
                schema["maximum"]
            )));
        }
    }
    if let Some(items) = value.as_array() {
        if schema["minItems"]
            .as_u64()
            .is_some_and(|min| (items.len() as u64) < min)
        {
            return Err(invalid(format!("`{name}` must not be empty")));
        }
        for (index, item) in items.iter().enumerate() {
            // Object items are decoded strictly by their own tool.
            if schema["items"]["type"] != "object" {
                check_value(&format!("{name}[{index}]"), &schema["items"], item)?;
            }
        }
    }
    Ok(())
}

/// Call after [`check`].
pub fn decode<T: DeserializeOwned>(arguments: Value) -> Result<T, ToolError> {
    serde_json::from_value(arguments)
        .map_err(|error| invalid(format!("invalid arguments: {error}")))
}

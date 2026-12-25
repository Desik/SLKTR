use super::*;
use serde_json::Map;

/// No library and no usable app connection, so nothing outside the arguments can be touched.
fn nowhere() -> Context {
    Context {
        db: std::env::temp_dir().join("slktr-mcp-no-such-dir/library.db"),
        target: Err("broken".into()),
        no_reload: true,
    }
}

fn sample(name: &str, schema: &Value) -> Value {
    let absolute = std::env::temp_dir().join("slktr-mcp-no-such-dir/x.wav");
    match (name, schema["type"].as_str()) {
        ("to_deck", _) => json!("b"),
        ("key", _) => json!("8A"),
        ("paths", _) => json!([absolute]),
        ("rules", _) => json!([{ "field": "bpm", "min": 90 }]),
        ("hpf_hz", _) => json!(90.0),
        _ if schema["enum"].is_array() => schema["enum"][0].clone(),
        (_, Some("integer")) => {
            let min = schema["minimum"].as_i64().unwrap_or(1);
            let max = schema["maximum"].as_i64().unwrap_or(100);
            json!(1_i64.clamp(min, max))
        }
        (_, Some("number")) => {
            let min = schema["minimum"].as_f64().unwrap_or(1.0);
            let max = schema["maximum"].as_f64().unwrap_or(100.0);
            json!(1.0_f64.clamp(min, max))
        }
        (_, Some("boolean")) => json!(true),
        (_, Some("array")) => json!(["x"]),
        _ => json!("x"),
    }
}

#[test]
fn schemas_and_handlers_agree() {
    let ctx = nowhere();
    let invalid = |name: &str, args: Map<String, Value>| {
        matches!(
            call(&ctx, name, Value::Object(args)),
            Err(ToolError::InvalidParams(_))
        )
    };
    for tool in definitions() {
        let schema = &tool.input_schema;
        assert_eq!(
            schema["additionalProperties"],
            json!(false),
            "{}",
            tool.name
        );
        let properties = schema["properties"].as_object().unwrap();
        let mut base: Map<String, Value> = schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .map(|name| (name.to_owned(), sample(name, &properties[name])))
            .collect();
        for name in base.keys() {
            let mut missing = base.clone();
            missing.remove(name);
            assert!(invalid(tool.name, missing), "{} without {name}", tool.name);
        }
        let mut unknown = base.clone();
        unknown.insert("nope".into(), json!(1));
        assert!(invalid(tool.name, unknown), "{}", tool.name);
        if tool.name == "slktr_library_tag" {
            base.insert("genre".into(), json!("dub"));
        }
        for (name, property) in properties {
            assert!(property["description"].is_string(), "{} {name}", tool.name);
            let mut args = base.clone();
            args.insert(name.clone(), sample(name, property));
            // Fields that only apply together.
            match (tool.name, name.as_str()) {
                ("slktr_library_search", "harmonic") => args.insert("key".into(), json!("8A")),
                ("slktr_library_analyze", "redo") => args.insert("tracks".into(), json!(["x"])),
                _ => None,
            };
            assert!(!invalid(tool.name, args), "{} with {name}", tool.name);
        }
    }
}

#[test]
fn rules_are_decoded_strictly_and_validated() {
    let good = vec![
        json!({"field": "bpm", "max": 146.5, "half_double": true}),
        json!({"field": "key", "key": "Am"}),
        json!({"field": "genre", "value": "dub"}),
        json!({"field": "riddim_tag", "op": "not_equals", "value": "x"}),
    ];
    assert_eq!(rules::parse(good).unwrap().len(), 4);
    for bad in [
        json!({"field": "bpm"}),
        json!({"field": "bpm", "min": 0}),
        json!({"field": "bpm", "min": 150, "max": 140}),
        json!({"field": "bpm", "min": 90, "halfdouble": true}),
        json!({"field": "key", "key": "H#"}),
        json!({"field": "key", "key": "Am", "value": "x"}),
        json!({"field": "genre", "value": " "}),
        json!({"field": "genre", "op": "like", "value": "dub"}),
        json!({"field": "mood", "value": "x"}),
        json!("bpm"),
    ] {
        assert!(
            matches!(
                rules::parse(vec![bad.clone()]),
                Err(ToolError::InvalidParams(_))
            ),
            "{bad}"
        );
    }
}

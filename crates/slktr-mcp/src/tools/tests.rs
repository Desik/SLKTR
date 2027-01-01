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

/// Values the schema allows: every enum member, or one of its type.
fn samples(name: &str, schema: &Value) -> Vec<Value> {
    if let Some(members) = schema["enum"].as_array() {
        return members.clone();
    }
    let absolute = std::env::temp_dir().join("slktr-mcp-no-such-dir/x.wav");
    vec![match (name, schema["type"].as_str()) {
        ("key", _) => json!("8A"),
        ("paths", _) => json!([absolute]),
        ("source" | "path" | "backup" | "folder" | "drive", _) => json!(absolute),
        ("folders", _) => json!([absolute]),
        ("rules", _) => json!([{ "field": "bpm", "min": 90 }]),
        ("hpf_hz", _) => json!(90.0),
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
        (_, Some("array")) => match schema["items"]["enum"].as_array().and_then(|m| m.first()) {
            Some(first) => json!([first.clone()]),
            None => json!(["x"]),
        },
        _ => json!("x"),
    }]
}

/// A temporary library with two tracks in the crate `Set`, and a made-up drive folder.
struct UsbLab {
    root: std::path::PathBuf,
    library: std::path::PathBuf,
    db: std::path::PathBuf,
    drive_root: std::path::PathBuf,
}

impl Drop for UsbLab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl UsbLab {
    fn new() -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "slktr-mcp-usb-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let library = root.join("library");
        let music = root.join("music");
        let drive_root = root.join("drive");
        for folder in [&library, &music, &drive_root] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(music.join("a.mp3"), b"aaaa").unwrap();
        std::fs::write(music.join("b.mp3"), b"bbbb").unwrap();
        let db = library.join("library.db");
        slktr_core::ops::scan::run(&db, std::slice::from_ref(&music), &mut |_| {}).unwrap();
        let mut handle = slktr_core::db::LibraryDb::open(&db).unwrap();
        handle
            .set_crate_tracks("Set", &[music.join("a.mp3"), music.join("b.mp3")])
            .unwrap();
        drop(handle);
        Self {
            root,
            library,
            db,
            drive_root,
        }
    }

    fn engine(&self) -> UsbTestEngine {
        UsbTestEngine {
            drive: slktr_core::usb_export::UsbDrive {
                root: self.drive_root.clone(),
                id: String::new(),
                label: "TEST".into(),
                format: "exFAT".into(),
                free: 100_000_000,
                size: 200_000_000,
                removable: true,
            },
        }
    }
}

/// The real USB engine with a made-up drive and identity, never the system's drives.
struct UsbTestEngine {
    drive: slktr_core::usb_export::UsbDrive,
}

impl slktr_core::ops::usb::UsbEngine for UsbTestEngine {
    fn drives(&self) -> Result<Vec<slktr_core::usb_export::UsbDrive>, String> {
        Ok(vec![self.drive.clone()])
    }

    fn plan(
        &self,
        exchange: slktr_core::exchange::LibraryExchange,
        chosen: &[String],
        drive: &slktr_core::usb_export::UsbDrive,
        options: &slktr_core::usb_export::UsbOptions,
        progress: &mut dyn FnMut(slktr_core::usb_export::UsbProgress),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<slktr_core::usb_export::UsbPlan, slktr_core::usb_export::UsbStop> {
        let identity = |_: &std::path::Path| Some("made-up".to_owned());
        slktr_core::usb_export::plan_with(
            exchange, chosen, drive, options, progress, cancelled, &identity,
        )
    }

    fn run(
        &self,
        plan: &slktr_core::usb_export::UsbPlan,
        backups: &std::path::Path,
        progress: &mut dyn FnMut(slktr_core::usb_export::UsbProgress),
        cancelled: &dyn Fn() -> bool,
    ) -> slktr_core::usb_export::UsbReport {
        let identity = |_: &std::path::Path| Some("made-up".to_owned());
        slktr_core::usb_export::run_with(plan, backups, progress, cancelled, &identity)
    }
}

#[test]
fn usb_export_is_a_dry_run_by_default_and_applies_only_when_asked() {
    let lab = UsbLab::new();
    let ctx = Context {
        db: lab.db.clone(),
        target: Err("broken".into()),
        no_reload: true,
    };
    let engine = lab.engine();
    let drive = lab.drive_root.display().to_string();
    let call = |more: Value| {
        let mut args = json!({"drive": drive});
        args.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let args: transfer::UsbExportArgs = args::decode(args).unwrap();
        transfer::usb_export_with(&ctx, args, &engine, &|| false).unwrap()
    };

    // The dry run tells everything and writes nothing.
    let told = call(json!({"crates": ["Set"], "lists": []}));
    assert_eq!(
        (&told["applied"], &told["dry_run"], &told["counts"]["new"]),
        (&json!(false), &json!(true), &json!(2))
    );
    assert_eq!((&told["copied"], &told["lists"]), (&json!(0), &json!(0)));
    assert!(told["changed_lists"].as_array().unwrap().is_empty());
    assert_eq!(told["drive"]["file_system"], "exfat");
    const ENGINE_WARNING: &str =
        "Engine DJ is a test. No player has confirmed it yet. Try it before a gig.";
    assert!(
        !told["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!(ENGINE_WARNING))
    );
    let experimental = call(json!({"crates": ["Set"], "lists": ["engine_dj"]}));
    assert_eq!(experimental["dry_run"], true);
    assert!(experimental["left_out"].as_array().unwrap().is_empty());
    assert!(
        experimental["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!(ENGINE_WARNING))
    );
    assert!(std::fs::read_dir(&lab.drive_root).unwrap().next().is_none());

    // Apply copies the music and writes the M3U8 playlist.
    let done = call(json!({"crates": ["Set"], "apply": true}));
    assert_eq!(
        (&done["applied"], &done["dry_run"], &done["copied"]),
        (&json!(true), &json!(false), &json!(2))
    );
    assert_eq!(done["counts"]["new"], 2);
    assert!(done["failed"].as_array().unwrap().is_empty());
    assert!(done["stopped"].is_null());
    let playlists: Vec<_> = std::fs::read_dir(lab.drive_root.join("SLKTR/Playlists"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(playlists.len(), 1, "{playlists:?} {done}");
    assert_eq!(playlists[0].extension().unwrap().to_string_lossy(), "m3u8");
    assert!(
        !lab.library.join("backups").exists(),
        "no list was replaced, so no copy was saved"
    );

    // Routing sends the tool name to the USB handler, which needs an absolute drive.
    let error = super::call(
        &ctx,
        "slktr_usb_export",
        json!({"drive": "drive", "apply": true}),
    )
    .unwrap_err();
    assert!(
        matches!(&error, ToolError::InvalidParams(message) if message.contains("must be absolute")),
        "{error:?}"
    );
}

/// A handler that accepts its arguments goes on to `Failed`, as there is nothing to work on.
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
            .map(|name| (name.to_owned(), samples(name, &properties[name]).remove(0)))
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
            // `args::check` does not look inside nested objects.
            assert_ne!(property["type"], "object", "{} {name}", tool.name);
            for value in samples(name, property) {
                let mut args = base.clone();
                args.insert(name.clone(), value.clone());
                // Fields that only apply together.
                match (tool.name, name.as_str()) {
                    ("slktr_audio_set", "force") => args.insert("cue_pair".into(), json!("3/4")),
                    ("slktr_dvs_set", "deck") => args.insert("mode".into(), json!("rel")),
                    ("slktr_deck_instant_double", "to_deck") => {
                        let other = if value == "a" { "b" } else { "a" };
                        args.insert("from_deck".into(), json!(other))
                    }
                    ("slktr_library_search", "harmonic") => args.insert("key".into(), json!("8A")),
                    ("slktr_library_analyze", "redo") => args.insert("tracks".into(), json!(["x"])),
                    ("slktr_test_answer", "text") => args.insert("answer".into(), json!("note")),
                    _ => None,
                };
                let result = call(&ctx, tool.name, Value::Object(args));
                assert!(
                    matches!(result, Err(ToolError::Failed(_))),
                    "{} {name}={value}: {result:?}",
                    tool.name
                );
            }
        }
    }
}

#[test]
fn every_record_tool_reaches_the_live_handler() {
    let ctx = nowhere();
    let names: Vec<_> = definitions()
        .into_iter()
        .map(|tool| tool.name)
        .filter(|name| name.starts_with("slktr_record_"))
        .collect();
    assert_eq!(names.len(), 4);
    for name in names {
        // Only the live handler reports the unusable connection settings.
        let result = call(&ctx, name, json!({}));
        assert!(
            matches!(&result, Err(ToolError::Failed(failure)) if failure.kind == "config"),
            "{name}: {result:?}"
        );
    }
}

#[test]
fn bad_arguments_and_rules_are_refused_before_anything_happens() {
    // Refused before the library or the app is reached, which would be `Failed` here.
    // Bad arguments are refused before anything happens.
    {
        let ctx = nowhere();
        let bind = |mut extra: Value| {
            extra["target"] = json!("param:x");
            ("slktr_midi_learn_bind", extra)
        };
        for (tool, arguments) in [
            ("slktr_deck_status", json!({"deck": "c"})),
            ("slktr_deck_beat_jump", json!({"deck": "a", "beats": 0})),
            ("slktr_mic_set", json!({})),
            ("slktr_app_set", json!({})),
            ("slktr_mic_set", json!({"hpf_hz": 10.0})),
            ("slktr_fx_set", json!({})),
            ("slktr_fx_set", json!({"echo_time_mode": "digital"})),
            ("slktr_fx_set", json!({"return_hpf_hz": 999.0})),
            ("slktr_audio_set", json!({"force": true})),
            ("slktr_audio_set", json!({"booth_gain_db": 7})),
            ("slktr_dvs_set", json!({"deck": "a"})),
            ("slktr_dvs_set", json!({"deck": "a", "hold_ms": 2001})),
            (
                "slktr_dvs_telemetry",
                json!({"deck": "a", "scope_points": 513}),
            ),
            ("slktr_midi_set", json!({})),
            ("slktr_midi_learn_start", json!({"target": " "})),
            (
                "slktr_midi_learn_start",
                json!({"target": "param:x", "timeout_ms": 0}),
            ),
            bind(json!({"cc": 128})),
            bind(json!({"cc": 1, "channel": 17})),
            bind(json!({"cc": 1, "note": 1})),
            bind(json!({"note": 1, "fourteen_bit": true})),
            ("slktr_midi_preset_load", json!({"name": ""})),
            ("slktr_record_marker", json!({"title": "a\u{7}b"})),
            ("slktr_record_marker", json!({"title": "x".repeat(201)})),
            (
                "slktr_test_start",
                json!({"tests": [], "person_agreed": true}),
            ),
            ("slktr_test_start", json!({"tests": ["A1"]})),
            (
                "slktr_test_start",
                json!({"tests": [1], "person_agreed": true}),
            ),
            (
                "slktr_test_start",
                json!({"tests": ["A1"], "person_agreed": "yes"}),
            ),
            ("slktr_test_wait", json!({"seconds": 0})),
            ("slktr_test_wait", json!({"seconds": 21})),
            ("slktr_test_wait", json!({"seconds": "5"})),
            ("slktr_test_answer", json!({"answer": "maybe"})),
            ("slktr_test_answer", json!({"answer": "next", "text": "x"})),
            ("slktr_test_answer", json!({"answer": "note", "text": 3})),
            ("slktr_test_list", json!({"has": ["turnable"]})),
            ("slktr_test_list", json!({"has": "turntable"})),
            ("slktr_test_finish", json!({"overwrite": "yes"})),
            ("slktr_library_search", json!({"limit": "5"})),
            ("slktr_library_search", json!({"harmonic": true})),
            ("slktr_library_scan", json!({"paths": ["music"]})),
            ("slktr_library_analyze", json!({"redo": true})),
            ("slktr_library_import", json!({"source": "music"})),
            ("slktr_library_restore", json!({"backup": "b.zip"})),
            (
                "slktr_library_export",
                json!({"format": "serato", "path": "_Serato_"}),
            ),
            ("slktr_smart_crates_save", json!({"name": "x", "rules": []})),
        ] {
            let result = call(&ctx, tool, arguments.clone());
            assert!(
                matches!(result, Err(ToolError::InvalidParams(_))),
                "{tool} {arguments}: {result:?}"
            );
        }
    }
    // Rules are decoded strictly and validated.
    {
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
}

#[test]
fn experimental_usb_format_is_explicitly_listed_in_the_schema() {
    let tool = definitions()
        .into_iter()
        .find(|tool| tool.name == "slktr_usb_export")
        .unwrap();
    assert!(
        tool.input_schema["properties"]["lists"]["items"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("engine_dj"))
    );
}

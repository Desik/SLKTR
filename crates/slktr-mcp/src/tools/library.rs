//! Tools that work directly on `library.db` through [`slktr_core::ops`].

use super::live::{self, Reload};
use super::{Effect, ToolError, args, object, rules, to_value, tool, transfer};
use crate::context::Context;
use crate::protocol::ToolDefinition;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slktr_core::ops::report::{CrateList, SmartCrateList, TrackInfo};
use slktr_core::ops::{self, crates, open_existing};
use slktr_core::smart_crate::{MatchMode, SmartCrate};
use std::path::{Path, PathBuf};
use std::time::Duration;

const DEFAULT_LIMIT: u32 = 50;
const MAX_LIMIT: u32 = 200;
const DEFAULT_ANALYZE: u32 = 10;
const MAX_ANALYZE: u32 = 50;
/// The call blocks the whole server, and clients give up on slow tools.
const ANALYZE_BUDGET: Duration = Duration::from_secs(40);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    query: Option<String>,
    bpm_min: Option<f64>,
    bpm_max: Option<f64>,
    key: Option<String>,
    #[serde(default)]
    harmonic: bool,
    genre: Option<String>,
    riddim: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TagArgs {
    track: String,
    genre: Option<String>,
    riddim: Option<String>,
    #[serde(default)]
    add_tags: Vec<String>,
    #[serde(default)]
    remove_tags: Vec<String>,
    set_tags: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScanArgs {
    paths: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnalyzeArgs {
    #[serde(default)]
    tracks: Vec<String>,
    #[serde(default)]
    redo: bool,
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShowArgs {
    crate_id_or_name: String,
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EvalArgs {
    smart_crate: String,
    limit: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveArgs {
    id: Option<String>,
    name: String,
    #[serde(default)]
    match_mode: MatchMode,
    rules: Vec<Value>,
}

/// A report of a write, with what the running app made of it.
#[derive(Serialize)]
struct Written<T: Serialize> {
    #[serde(flatten)]
    report: T,
    #[serde(flatten)]
    reload: Reload,
}

#[derive(Serialize)]
struct CrateTracks {
    name: String,
    /// All tracks in the crate, before the limit.
    total: usize,
    tracks: Vec<TrackInfo>,
}

#[derive(Serialize)]
struct Saved {
    #[serde(flatten)]
    smart_crate: SmartCrate,
    created: bool,
    total: usize,
}

pub(super) fn written(
    ctx: &Context,
    report: impl Serialize,
    changed: bool,
) -> Result<Value, ToolError> {
    let reload = if changed {
        live::reload(ctx)
    } else {
        Reload::default()
    };
    to_value(&Written { report, reload })
}

/// `slktr_crates_list`, also used by the crates resource.
pub fn crates_list(ctx: &Context) -> Result<CrateList, ToolError> {
    let (_, snapshot) = open_existing(&ctx.db)?;
    Ok(crates::list(&snapshot))
}

/// `slktr_smart_crates_list`, also used by the Smart Crates resource.
pub fn smart_crates_list(ctx: &Context) -> Result<SmartCrateList, ToolError> {
    let (_, snapshot) = open_existing(&ctx.db)?;
    Ok(crates::smart_list(&snapshot))
}

fn search(ctx: &Context, args: SearchArgs) -> Result<Value, ToolError> {
    if args.harmonic && args.key.is_none() {
        return Err(ToolError::InvalidParams(
            "`harmonic` only applies together with `key`".into(),
        ));
    }
    let args = ops::search::SearchArgs {
        query: args.query,
        bpm_min: args.bpm_min,
        bpm_max: args.bpm_max,
        key: args.key,
        harmonic: args.harmonic,
        genre: args.genre,
        riddim: args.riddim,
        tags: args.tags,
        limit: Some(args.limit.unwrap_or(DEFAULT_LIMIT)),
    };
    // A bad condition is reported even when there is no database.
    args.check()?;
    let (_, snapshot) = open_existing(&ctx.db)?;
    to_value(&ops::search::run(&snapshot, &args)?)
}

fn tag(ctx: &Context, args: TagArgs) -> Result<Value, ToolError> {
    let adds_or_removes = !args.add_tags.is_empty() || !args.remove_tags.is_empty();
    if args.set_tags.is_some() && adds_or_removes {
        return Err(ToolError::InvalidParams(
            "`set_tags` replaces all tags; do not combine it with `add_tags` or `remove_tags`"
                .into(),
        ));
    }
    if args.genre.is_none() && args.riddim.is_none() && args.set_tags.is_none() && !adds_or_removes
    {
        return Err(ToolError::InvalidParams(
            "nothing to change: give `genre`, `riddim`, `add_tags`, `remove_tags` or `set_tags`"
                .into(),
        ));
    }
    let args = ops::tag::TagArgs {
        track: args.track,
        genre: args.genre,
        riddim: args.riddim,
        add_tags: args.add_tags,
        remove_tags: args.remove_tags,
        set_tags: args.set_tags,
    };
    let (mut db, snapshot) = open_existing(&ctx.db)?;
    let report = ops::tag::run(&mut db, &snapshot, &args)?;
    let changed = report.changed;
    written(ctx, report, changed)
}

fn scan(ctx: &Context, args: ScanArgs) -> Result<Value, ToolError> {
    let paths: Vec<PathBuf> = args.paths.into_iter().map(PathBuf::from).collect();
    if let Some(path) = paths.iter().find(|path| !Path::is_absolute(path)) {
        return Err(ToolError::InvalidParams(format!(
            "`paths` must be absolute; \"{}\" is not",
            path.display()
        )));
    }
    let report = ops::scan::run(&ctx.db, &paths, &mut |_| {})?;
    let changed = report.changed;
    written(ctx, report, changed)
}

fn analyze(ctx: &Context, args: AnalyzeArgs) -> Result<Value, ToolError> {
    if args.redo && args.tracks.is_empty() {
        return Err(ToolError::InvalidParams(
            "`redo` needs `tracks`; the whole library cannot be re-analyzed from here".into(),
        ));
    }
    let args = ops::analyze::AnalyzeArgs {
        all: false,
        // The CLI redoes named tracks; here that could overwrite hand-corrected beat grids.
        missing_only: !args.tracks.is_empty() && !args.redo,
        limit: Some(args.limit.unwrap_or(DEFAULT_ANALYZE)),
        budget: Some(ANALYZE_BUDGET),
        tracks: args.tracks,
    };
    let (mut db, snapshot) = open_existing(&ctx.db)?;
    let report = ops::analyze::run(&mut db, &snapshot, &args, &mut |_| {})?;
    let changed = !report.analyzed.is_empty();
    written(ctx, report, changed)
}

fn show(ctx: &Context, args: ShowArgs) -> Result<Value, ToolError> {
    let (_, snapshot) = open_existing(&ctx.db)?;
    let mut report = crates::show(&snapshot, &args.crate_id_or_name)?;
    let total = report.tracks.len();
    report
        .tracks
        .truncate(args.limit.unwrap_or(DEFAULT_LIMIT) as usize);
    to_value(&CrateTracks {
        name: report.name,
        total,
        tracks: report.tracks,
    })
}

fn eval(ctx: &Context, args: EvalArgs) -> Result<Value, ToolError> {
    let (_, snapshot) = open_existing(&ctx.db)?;
    let limit = Some(args.limit.unwrap_or(DEFAULT_LIMIT));
    to_value(&crates::smart_eval(&snapshot, &args.smart_crate, limit)?)
}

fn save(ctx: &Context, args: SaveArgs) -> Result<Value, ToolError> {
    let rules = rules::parse(args.rules)?;
    for (field, value) in [("name", Some(&args.name)), ("id", args.id.as_ref())] {
        if value.is_some_and(|value| value.trim().is_empty()) {
            return Err(ToolError::InvalidParams(format!(
                "`{field}` must not be blank"
            )));
        }
    }
    let (mut db, _) = open_existing(&ctx.db)?;
    let (smart_crate, created) = db
        .save_smart_crate(args.id.as_deref(), &args.name, args.match_mode, rules)
        .map_err(ToolError::failed)?;
    // The crate is saved whatever happens now, so tell the app before counting.
    let reload = live::reload(ctx);
    let snapshot = db.load().map_err(ToolError::failed)?;
    let total = crates::smart_eval(&snapshot, &smart_crate.id, Some(0))?.total;
    to_value(&Written {
        report: Saved {
            smart_crate,
            created,
            total,
        },
        reload,
    })
}

pub(super) fn call(ctx: &Context, name: &str, arguments: Value) -> Result<Value, ToolError> {
    match name {
        "slktr_library_search" => search(ctx, args::decode(arguments)?),
        "slktr_library_tag" => tag(ctx, args::decode(arguments)?),
        "slktr_library_scan" => scan(ctx, args::decode(arguments)?),
        "slktr_library_analyze" => analyze(ctx, args::decode(arguments)?),
        "slktr_crates_list" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&crates_list(ctx)?)
        }
        "slktr_crates_show" => show(ctx, args::decode(arguments)?),
        "slktr_smart_crates_list" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&smart_crates_list(ctx)?)
        }
        "slktr_smart_crates_eval" => eval(ctx, args::decode(arguments)?),
        "slktr_smart_crates_save" => save(ctx, args::decode(arguments)?),
        _ => transfer::call(ctx, name, arguments),
    }
}

pub(super) fn definitions() -> Vec<ToolDefinition> {
    let text = |description: &str| json!({"type": "string", "description": description});
    let texts = |description: &str| json!({"type": "array", "items": {"type": "string"}, "description": description});
    let limit = || json!({"type": "integer", "minimum": 1, "maximum": MAX_LIMIT, "default": DEFAULT_LIMIT, "description": "Most tracks to return."});
    let bpm =
        |description: &str| json!({"type": "number", "minimum": 0, "description": description});
    let rule = object(
        json!({
            "field": {"type": "string", "enum": ["bpm", "key", "genre", "riddim_tag"], "description": "What the rule tests; it decides which other members apply."},
            "min": {"type": "number", "exclusiveMinimum": 0, "description": "bpm: lowest tempo, inclusive."},
            "max": {"type": "number", "exclusiveMinimum": 0, "description": "bpm: highest tempo, inclusive."},
            "half_double": {"type": "boolean", "default": false, "description": "bpm: also match half and double the track tempo."},
            "key": text("key: Am, 8A or 1m notation."),
            "harmonic": {"type": "boolean", "default": false, "description": "key: also match keys that mix with it."},
            "op": {"type": "string", "enum": ["contains", "equals", "not_contains", "not_equals"], "default": "contains", "description": "genre, riddim_tag: comparison, ignoring case."},
            "value": text("genre, riddim_tag: text to compare with."),
        }),
        &["field"],
    );
    let mut tools = vec![
        tool(
            "slktr_library_search",
            "Search the music library",
            Effect::Read,
            true,
            "Finds tracks in the SLKTR library; all given conditions must match, none returns \
             everything. Returns `total` matches and up to `limit` tracks ordered by title, each \
             with path_key, path, title, artist, duration, BPM, key, genre, riddim and tags. Use \
             path_key to name a track in other tools. Works with SLKTR closed.",
            object(
                json!({
                    "query": text("Words to find in title, artist, genre, riddim, tags or file name."),
                    "bpm_min": bpm("Lowest BPM, inclusive."),
                    "bpm_max": bpm("Highest BPM, inclusive."),
                    "key": text("Musical key in Am, 8A or 1m notation."),
                    "harmonic": {"type": "boolean", "default": false, "description": "Also match keys that mix with `key`; needs `key`."},
                    "genre": text("Part of the genre."),
                    "riddim": text("Part of the riddim name."),
                    "tags": texts("Exact tags the track must all have."),
                    "limit": limit(),
                }),
                &[],
            ),
        ),
        tool(
            "slktr_library_tag",
            "Edit a track's tags",
            Effect::Overwrite,
            true,
            "Changes one track's genre, riddim or tags in the library (not the audio file). Give \
             at least one edit. Returns the track afterwards, `changed`, and `reloaded` (whether \
             the running app picked it up). Removal happens before addition.",
            object(
                json!({
                    "track": text("The track's path_key or file path."),
                    "genre": text("New genre; empty string clears it."),
                    "riddim": text("New riddim name; empty string clears it."),
                    "add_tags": texts("Tags to add."),
                    "remove_tags": texts("Tags to remove."),
                    "set_tags": texts("Replaces all tags; [] clears them. Not with add_tags or remove_tags."),
                }),
                &["track"],
            ),
        ),
        tool(
            "slktr_library_scan",
            "Add music to the library",
            Effect::Change,
            true,
            "Adds folders (searched recursively) and audio files to the library, creating the \
             library if needed. Files are not modified. Returns how many audio files were found, \
             added and skipped, `truncated` if a folder was too large, and `reloaded`. New tracks \
             have no BPM or key until analyzed.",
            object(
                json!({
                    "paths": {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "Absolute paths of folders or audio files."},
                }),
                &["paths"],
            ),
        ),
        tool(
            "slktr_library_analyze",
            "Analyze BPM and key",
            Effect::Overwrite,
            false,
            "Detects BPM, key and beat grid and stores them. Without `tracks`, takes tracks that \
             still need analysis. With `tracks`, those already analyzed are left alone unless \
             `redo` is true, which overwrites them, including beat grids corrected by hand: only \
             redo when the user asks. Takes up to about 40 s plus the tracks in progress. Returns \
             `analyzed`, `failed` and `remaining` (selected but not done): call again for the \
             rest, and with `redo` pass only the tracks not yet in `analyzed`.",
            object(
                json!({
                    "tracks": {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "path_keys or file paths of library tracks."},
                    "redo": {"type": "boolean", "default": false, "description": "Analyze the given tracks again; needs `tracks`."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": MAX_ANALYZE, "default": DEFAULT_ANALYZE, "description": "Most tracks to analyze in this call."},
                }),
                &[],
            ),
        ),
        tool(
            "slktr_crates_list",
            "List crates",
            Effect::Read,
            true,
            "The user's hand-built crates: list number, name and track count.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_crates_show",
            "Show a crate",
            Effect::Read,
            true,
            "Tracks of one crate in crate order. Returns name, `total` and up to `limit` tracks.",
            object(
                json!({
                    "crate_id_or_name": text("Crate name, or its list number as a string."),
                    "limit": limit(),
                }),
                &["crate_id_or_name"],
            ),
        ),
        tool(
            "slktr_smart_crates_list",
            "List Smart Crates",
            Effect::Read,
            true,
            "Rule-based Smart Crates with id, name, match_mode, rules and matching track count.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_smart_crates_eval",
            "Show a Smart Crate's tracks",
            Effect::Read,
            true,
            "Evaluates a saved Smart Crate now. Returns id, name, `total` and up to `limit` \
             matching tracks.",
            object(
                json!({
                    "smart_crate": text("Smart Crate id or name."),
                    "limit": limit(),
                }),
                &["smart_crate"],
            ),
        ),
        tool(
            "slktr_smart_crates_save",
            "Create or replace a Smart Crate",
            Effect::Overwrite,
            true,
            "Saves a rule-based Smart Crate. An existing one with the same name (ignoring case) is \
             replaced, rules and match_mode included; give its `id` to rename it. Returns the \
             saved crate, `created`, `total` tracks matching now and `reloaded`. Rule shapes: \
             {\"field\":\"bpm\",\"min\":138,\"max\":146,\"half_double\":true} (min, max or both); \
             {\"field\":\"key\",\"key\":\"8A\",\"harmonic\":true}; \
             {\"field\":\"genre\",\"op\":\"contains\",\"value\":\"dub\"}; \
             {\"field\":\"riddim_tag\",\"op\":\"equals\",\"value\":\"sleng teng\"} (riddim or tags).",
            object(
                json!({
                    "id": text("Id of the Smart Crate to replace; omit to match by name or create."),
                    "name": text("Smart Crate name."),
                    "match_mode": {"type": "string", "enum": ["all", "any"], "default": "all", "description": "Whether all rules must match, or any one."},
                    "rules": {"type": "array", "items": rule, "minItems": 1, "description": "One or more rules."},
                }),
                &["name", "rules"],
            ),
        ),
    ];
    tools.extend(transfer::definitions());
    tools
}

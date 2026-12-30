//! Single-file `slktr-settings.json` export and import.
//!
//! The file carries the settings, the default sound preset and mapping, the user MIDI presets and
//! the user skins. The library, caches, locks, recordings, hardware test results and backups belong
//! to one machine and are never read or written.

use crate::midi::mapping::{MappingProfile, MappingTable};
use crate::midi::presets::validate_preset_name;
use crate::preset::{AppSettings, SETTINGS_SCHEMA_VERSION, SoundPreset};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const PORTABLE_SCHEMA_VERSION: u32 = 1;

const SETTINGS_FILE: &str = "settings.json";
const PRESET_FILE: &str = "preset.json";
const MAPPING_FILE: &str = "mapping.json";
const MIDI_DIR: &str = "midi";
const SKINS_DIR: &str = "skins";
/// The only skin schema version that `slktr-ui` reads.
const SKIN_SCHEMA_VERSION: u64 = 1;
const SKIN_NAME_MAX: usize = 128;

/// The contents of one `slktr-settings.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PortableSettingsFile {
    pub schema_version: u32,
    pub app_version: String,
    /// ISO 8601, UTC.
    pub created_utc: String,
    #[serde(default)]
    pub settings: Option<Value>,
    #[serde(default)]
    pub default_preset: Option<Value>,
    #[serde(default)]
    pub default_mapping: Option<Value>,
    /// User MIDI presets by file stem.
    #[serde(default)]
    pub midi_presets: BTreeMap<String, Value>,
    /// User skins by file stem.
    #[serde(default)]
    pub skins: BTreeMap<String, Value>,
}

/// What an import wrote, and where the replaced files were saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportSummary {
    pub settings: bool,
    pub default_preset: bool,
    pub default_mapping: bool,
    pub midi_presets: usize,
    pub skins: usize,
    pub backup_dir: PathBuf,
}

#[derive(Debug)]
pub enum PortableError {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    UnsupportedSchemaVersion(u32),
    /// A MIDI preset or skin name that is not safe as a file name.
    InvalidName {
        section: &'static str,
        name: String,
    },
    /// A file or embedded section that SLKTR cannot load.
    InvalidPayload {
        what: String,
        message: String,
    },
    /// A write failed. The earlier writes were undone unless `not_restored` lists files.
    ImportFailed {
        cause: Box<PortableError>,
        backup_dir: PathBuf,
        not_restored: Vec<PathBuf>,
    },
}

impl fmt::Display for PortableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(f, "could not access {}: {source}", path.display())
            }
            Self::UnsupportedSchemaVersion(version) => write!(
                f,
                "unsupported settings file version {version} (expected {PORTABLE_SCHEMA_VERSION})"
            ),
            Self::InvalidName { section, name } => {
                write!(f, "invalid name {name:?} in {section}")
            }
            Self::InvalidPayload { what, message } => write!(f, "invalid {what}: {message}"),
            Self::ImportFailed {
                cause,
                backup_dir,
                not_restored,
            } => {
                write!(f, "import failed: {cause}. ")?;
                if not_restored.is_empty() {
                    f.write_str("Your earlier files were restored.")
                } else {
                    let files: Vec<String> = not_restored
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect();
                    write!(
                        f,
                        "These files could not be restored: {}. Copies are in {}.",
                        files.join(", "),
                        backup_dir.display()
                    )
                }
            }
        }
    }
}

impl std::error::Error for PortableError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::ImportFailed { cause, .. } => Some(cause.as_ref()),
            _ => None,
        }
    }
}

impl PortableSettingsFile {
    /// Checks the version, every name and every embedded payload. Touches no files.
    pub fn validate(&self) -> Result<(), PortableError> {
        if self.schema_version != PORTABLE_SCHEMA_VERSION {
            return Err(PortableError::UnsupportedSchemaVersion(self.schema_version));
        }
        check_names("midi_presets", self.midi_presets.keys(), |name| {
            validate_preset_name(name).is_ok()
        })?;
        check_names("skins", self.skins.keys(), is_safe_skin_name)?;
        if let Some(value) = &self.settings {
            check_settings(value).map_err(|message| invalid("settings", message))?;
        }
        if let Some(value) = &self.default_preset {
            check_preset(value).map_err(|message| invalid("default_preset", message))?;
        }
        if let Some(value) = &self.default_mapping {
            check_mapping(value).map_err(|message| invalid("default_mapping", message))?;
        }
        for (name, value) in &self.midi_presets {
            check_mapping(value)
                .map_err(|message| invalid(&format!("MIDI preset {name:?}"), message))?;
        }
        for (name, value) in &self.skins {
            check_skin(value).map_err(|message| invalid(&format!("skin {name:?}"), message))?;
        }
        Ok(())
    }
}

/// Reads the portable files of `config_dir`.
///
/// A damaged settings, default preset or default mapping file is an error. A MIDI preset or skin
/// that SLKTR could not load is left out, as the app leaves it out too.
pub fn export_from_config_dir(
    config_dir: &Path,
    app_version: &str,
) -> Result<PortableSettingsFile, PortableError> {
    Ok(PortableSettingsFile {
        schema_version: PORTABLE_SCHEMA_VERSION,
        app_version: app_version.to_owned(),
        created_utc: iso_utc(unix_seconds()),
        settings: read_optional(&config_dir.join(SETTINGS_FILE), check_settings)?,
        default_preset: read_optional(&config_dir.join(PRESET_FILE), check_preset)?,
        default_mapping: read_optional(&config_dir.join(MAPPING_FILE), check_mapping)?,
        midi_presets: read_folder(
            &config_dir.join(MIDI_DIR),
            |name| validate_preset_name(name).is_ok(),
            check_mapping,
        )?,
        skins: read_folder(&config_dir.join(SKINS_DIR), is_safe_skin_name, check_skin)?,
    })
}

pub fn write_portable_file(
    path: &Path,
    bundle: &PortableSettingsFile,
) -> Result<(), PortableError> {
    bundle.validate()?;
    write_atomic(path, &to_json(bundle, "settings file")?)
}

/// Reads and validates a `slktr-settings.json`.
pub fn read_portable_file(path: &Path) -> Result<PortableSettingsFile, PortableError> {
    let value = read_value(path)?;
    let what = || path.display().to_string();
    // Check the version first: a newer file may not match this version's layout.
    let version = value
        .get("schema_version")
        .and_then(Value::as_u64)
        .and_then(|version| u32::try_from(version).ok())
        .ok_or_else(|| invalid(&what(), "not a SLKTR settings file".to_owned()))?;
    if version != PORTABLE_SCHEMA_VERSION {
        return Err(PortableError::UnsupportedSchemaVersion(version));
    }
    let bundle: PortableSettingsFile =
        serde_json::from_value(value).map_err(|error| invalid(&what(), error.to_string()))?;
    bundle.validate()?;
    Ok(bundle)
}

/// Writes `bundle` over the files of `config_dir`.
///
/// Everything is validated first, then the current files are copied to
/// `backups/pre-import-<time>/`. If a write fails, the files already replaced are put back.
/// MIDI presets and skins that the bundle does not name are kept.
pub fn import_into_config_dir(
    config_dir: &Path,
    bundle: &PortableSettingsFile,
) -> Result<ImportSummary, PortableError> {
    bundle.validate()?;

    let mut writes: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    for (file, value) in [
        (SETTINGS_FILE, &bundle.settings),
        (PRESET_FILE, &bundle.default_preset),
        (MAPPING_FILE, &bundle.default_mapping),
    ] {
        if let Some(value) = value {
            writes.push((PathBuf::from(file), to_json(value, file)?));
        }
    }
    for (dir, files) in [(MIDI_DIR, &bundle.midi_presets), (SKINS_DIR, &bundle.skins)] {
        for (name, value) in files {
            let relative = Path::new(dir).join(format!("{name}.json"));
            writes.push((relative, to_json(value, name)?));
        }
    }

    let backup_dir = back_up(config_dir)?;
    let mut replaced: Vec<(&Path, bool)> = Vec::new();
    for (relative, bytes) in &writes {
        let target = config_dir.join(relative);
        let existed = target.is_file();
        if let Err(cause) = write_atomic(&target, bytes) {
            let not_restored = roll_back(config_dir, &backup_dir, &replaced);
            return Err(PortableError::ImportFailed {
                cause: Box::new(cause),
                backup_dir,
                not_restored,
            });
        }
        replaced.push((relative, existed));
    }

    Ok(ImportSummary {
        settings: bundle.settings.is_some(),
        default_preset: bundle.default_preset.is_some(),
        default_mapping: bundle.default_mapping.is_some(),
        midi_presets: bundle.midi_presets.len(),
        skins: bundle.skins.len(),
        backup_dir,
    })
}

fn invalid(what: &str, message: String) -> PortableError {
    PortableError::InvalidPayload {
        what: what.to_owned(),
        message,
    }
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> PortableError {
    let path = path.to_owned();
    move |source| PortableError::Io { path, source }
}

fn check_names<'a>(
    section: &'static str,
    names: impl Iterator<Item = &'a String>,
    is_valid: impl Fn(&str) -> bool,
) -> Result<(), PortableError> {
    // Names that differ only in case are one file on Windows and macOS.
    let mut seen = BTreeSet::new();
    for name in names {
        if !is_valid(name) || !seen.insert(name.to_lowercase()) {
            return Err(PortableError::InvalidName {
                section,
                name: name.clone(),
            });
        }
    }
    Ok(())
}

/// Whether `name` can be a file stem on every supported system, without leaving its folder.
fn is_safe_skin_name(name: &str) -> bool {
    let device = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let numbered_port = device.len() == 4
        && (device.starts_with("com") || device.starts_with("lpt"))
        && device.ends_with(|c: char| c.is_ascii_digit());
    !name.is_empty()
        && name.len() <= SKIN_NAME_MAX
        && !name.starts_with(['.', ' '])
        && !name.ends_with(['.', ' '])
        && !name.contains("..")
        && !name.contains(|c: char| c.is_control() || r#"/\<>:"|?*"#.contains(c))
        && !numbered_port
        && !matches!(device.as_str(), "con" | "prn" | "aux" | "nul")
}

fn check_settings(value: &Value) -> Result<(), String> {
    let mut settings = AppSettings::deserialize(value).map_err(|error| error.to_string())?;
    // The same checks as loading `settings.json`, which also accepts older versions.
    if !(1..=SETTINGS_SCHEMA_VERSION).contains(&settings.schema_version) {
        return Err(format!(
            "unsupported settings schema version {}",
            settings.schema_version
        ));
    }
    settings.sync_legacy_routing_fields();
    settings.audio_routing.validate()
}

fn check_preset(value: &Value) -> Result<(), String> {
    SoundPreset::deserialize(value)
        .map_err(|error| error.to_string())?
        .validate()
}

fn check_mapping(value: &Value) -> Result<(), String> {
    let profile = MappingProfile::deserialize(value).map_err(|error| error.to_string())?;
    MappingTable::from_profile(&profile).map(drop)
}

fn check_skin(value: &Value) -> Result<(), String> {
    if value.get("schema_version").and_then(Value::as_u64) != Some(SKIN_SCHEMA_VERSION) {
        return Err(format!("schema_version must be {SKIN_SCHEMA_VERSION}"));
    }
    for field in ["id", "name"] {
        let text = value.get(field).and_then(Value::as_str);
        if text.is_none_or(|text| text.trim().is_empty()) {
            return Err(format!("{field} is missing or empty"));
        }
    }
    let colors = value
        .get("colors")
        .and_then(Value::as_object)
        .filter(|colors| !colors.is_empty())
        .ok_or("colors is missing or empty")?;
    for (key, color) in colors {
        let valid = match color {
            // An optional colour may be written as null.
            Value::Null => true,
            Value::Array(items) => items.iter().all(is_hex_color),
            other => is_hex_color(other),
        };
        if !valid {
            return Err(format!("colour {key:?} is not #RRGGBB"));
        }
    }
    Ok(())
}

fn is_hex_color(value: &Value) -> bool {
    value
        .as_str()
        .and_then(|text| text.strip_prefix('#'))
        .is_some_and(|digits| digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn read_value(path: &Path) -> Result<Value, PortableError> {
    let text = std::fs::read_to_string(path).map_err(io_error(path))?;
    serde_json::from_str(&text)
        .map_err(|error| invalid(&path.display().to_string(), error.to_string()))
}

fn read_optional(
    path: &Path,
    check: fn(&Value) -> Result<(), String>,
) -> Result<Option<Value>, PortableError> {
    if !path.try_exists().map_err(io_error(path))? {
        return Ok(None);
    }
    let value = read_value(path)?;
    check(&value).map_err(|message| invalid(&path.display().to_string(), message))?;
    Ok(Some(value))
}

/// The `*.json` files directly inside `dir`, sorted. A missing folder is empty.
fn json_files(dir: &Path) -> Result<Vec<PathBuf>, PortableError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error(dir)(error)),
    };
    let mut files = Vec::new();
    for entry in entries {
        let path = entry.map_err(io_error(dir))?.path();
        if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
            && path.is_file()
        {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

fn read_folder(
    dir: &Path,
    is_valid_name: fn(&str) -> bool,
    check: fn(&Value) -> Result<(), String>,
) -> Result<BTreeMap<String, Value>, PortableError> {
    let mut out = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for path in json_files(dir)? {
        let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if is_valid_name(name)
            && let Ok(value) = read_value(&path)
            && check(&value).is_ok()
            && seen.insert(name.to_lowercase())
        {
            out.insert(name.to_owned(), value);
        }
    }
    Ok(out)
}

fn to_json<T: Serialize>(value: &T, what: &str) -> Result<Vec<u8>, PortableError> {
    serde_json::to_vec_pretty(value).map_err(|error| invalid(what, error.to_string()))
}

/// Replaces `path` through a temporary file beside it, so a failure leaves the old contents.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), PortableError> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(io_error(parent))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".import-tmp");
    let tmp = PathBuf::from(tmp);
    let write = || -> io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    };
    write().map_err(|error| {
        let _ = std::fs::remove_file(&tmp);
        io_error(path)(error)
    })
}

/// Copies every file an import may replace into a new `backups/pre-import-<time>/` folder.
fn back_up(config_dir: &Path) -> Result<PathBuf, PortableError> {
    let backups = config_dir.join("backups");
    std::fs::create_dir_all(&backups).map_err(io_error(&backups))?;
    let stamp = backup_stamp(unix_seconds());
    let mut attempt = 1_u32;
    let backup_dir = loop {
        let name = if attempt == 1 {
            format!("pre-import-{stamp}")
        } else {
            format!("pre-import-{stamp}-{attempt}")
        };
        let dir = backups.join(name);
        match std::fs::create_dir(&dir) {
            Ok(()) => break dir,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => attempt += 1,
            Err(error) => return Err(io_error(&dir)(error)),
        }
    };

    let mut files: Vec<PathBuf> = [SETTINGS_FILE, PRESET_FILE, MAPPING_FILE]
        .iter()
        .map(|name| config_dir.join(name))
        .filter(|path| path.is_file())
        .collect();
    files.extend(json_files(&config_dir.join(MIDI_DIR))?);
    files.extend(json_files(&config_dir.join(SKINS_DIR))?);
    for source in files {
        let Ok(relative) = source.strip_prefix(config_dir) else {
            continue;
        };
        let target = backup_dir.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(io_error(parent))?;
        }
        std::fs::copy(&source, &target).map_err(io_error(&source))?;
    }
    Ok(backup_dir)
}

/// Puts back the files an import replaced, newest first. Returns those it could not restore.
fn roll_back(config_dir: &Path, backup_dir: &Path, replaced: &[(&Path, bool)]) -> Vec<PathBuf> {
    let mut failed = Vec::new();
    for &(relative, existed) in replaced.iter().rev() {
        let target = config_dir.join(relative);
        let restored = if existed {
            let saved = backup_dir.join(relative);
            std::fs::read(&saved)
                .map_err(io_error(&saved))
                .and_then(|bytes| write_atomic(&target, &bytes))
                .is_ok()
        } else {
            std::fs::remove_file(&target).is_ok()
        };
        if !restored {
            failed.push(target);
        }
    }
    failed
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// UTC year, month, day, hour, minute and second of a Unix time.
fn utc_parts(seconds: u64) -> [u64; 6] {
    // Howard Hinnant's `civil_from_days`, for dates from 1970 on.
    let days = seconds / 86_400 + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    let time = seconds % 86_400;
    [year, month, day, time / 3_600, time / 60 % 60, time % 60]
}

fn iso_utc(seconds: u64) -> String {
    let [year, month, day, hour, minute, second] = utc_parts(seconds);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn backup_stamp(seconds: u64) -> String {
    let [year, month, day, hour, minute, second] = utc_parts(seconds);
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midi::mapping::RelativeEncoding;
    use crate::preset::PRESET_SCHEMA_VERSION;
    use serde_json::json;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "slktr-portable-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn put(dir: &Path, relative: &str, text: &str) {
        let path = dir.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn text(dir: &Path, relative: &str) -> String {
        std::fs::read_to_string(dir.join(relative)).unwrap()
    }

    fn mapping(name: &str) -> Value {
        serde_json::to_value(MappingProfile {
            name: name.to_owned(),
            ..MappingProfile::default()
        })
        .unwrap()
    }

    fn skin(name: &str) -> Value {
        json!({
            "schema_version": 1,
            "id": "mine",
            "name": name,
            "colors": { "bg": "#101010", "slot_accents": ["#000000", "#111111", "#222222", "#333333"] }
        })
    }

    fn settings() -> AppSettings {
        let mut settings = AppSettings::default();
        settings.midi.learn_fourteen_bit = false;
        settings.midi.learn_relative = Some(RelativeEncoding::SignMagnitude);
        settings.layout_config.mirrored_decks = true;
        settings.layout_config.show_sampler = false;
        settings
    }

    fn filled_config() -> TempDir {
        let dir = TempDir::new();
        let preset = json!({
            "schema_version": PRESET_SCHEMA_VERSION,
            "name": "Mine",
            "parameters": {}
        });
        put(
            &dir.0,
            SETTINGS_FILE,
            &serde_json::to_string(&settings()).unwrap(),
        );
        put(&dir.0, PRESET_FILE, &preset.to_string());
        put(&dir.0, MAPPING_FILE, &mapping("SLKTR").to_string());
        put(&dir.0, "midi/My Deck.json", &mapping("My Deck").to_string());
        put(&dir.0, "midi/default.json", &mapping("default").to_string());
        put(&dir.0, "skins/mine.json", &skin("Mine").to_string());
        dir
    }

    const LOCAL_FILES: [&str; 6] = [
        "library.db",
        "art_cache/a.jpg",
        "update_check.json",
        "equipment-tests/run.json",
        "asio_test.lock",
        "recovery-1.wav",
    ];

    #[test]
    fn export_import_round_trips_backs_up_and_leaves_machine_files() {
        {
            // Export and import round trip.
            let source = filled_config();
            let bundle = export_from_config_dir(&source.0, "0.2.3").unwrap();
            let file = source.0.join("out/slktr-settings.json");
            write_portable_file(&file, &bundle).unwrap();
            let read = read_portable_file(&file).unwrap();
            assert_eq!(read, bundle);

            let target = TempDir::new();
            let summary = import_into_config_dir(&target.0, &read).unwrap();
            assert!(summary.settings && summary.default_preset && summary.default_mapping);
            assert_eq!((summary.midi_presets, summary.skins), (2, 1));

            let again = export_from_config_dir(&target.0, "0.2.3").unwrap();
            assert_eq!(again.settings, bundle.settings);
            assert_eq!(again.default_preset, bundle.default_preset);
            assert_eq!(again.default_mapping, bundle.default_mapping);
            assert_eq!(again.midi_presets, bundle.midi_presets);
            assert_eq!(again.skins, bundle.skins);
            let loaded: AppSettings =
                serde_json::from_str(&text(&target.0, SETTINGS_FILE)).unwrap();
            assert_eq!(loaded.midi, settings().midi);
            assert_eq!(loaded.layout_config, settings().layout_config);
        }
        {
            // Machine local files are not exported or changed.
            let dir = filled_config();
            for name in LOCAL_FILES {
                put(&dir.0, name, "local-only");
            }
            let bundle = export_from_config_dir(&dir.0, "0.2.3").unwrap();
            assert!(
                !serde_json::to_string(&bundle)
                    .unwrap()
                    .contains("local-only")
            );

            let summary = import_into_config_dir(&dir.0, &bundle).unwrap();
            for name in LOCAL_FILES {
                assert_eq!(text(&dir.0, name), "local-only", "{name}");
                assert!(!summary.backup_dir.join(name).exists(), "{name}");
            }
        }
        {
            // Import backs up the replaced files.
            let bundle = good_bundle();
            let dir = TempDir::new();
            put(&dir.0, SETTINGS_FILE, "old settings");
            put(&dir.0, "midi/Old.json", "old preset");

            let first = import_into_config_dir(&dir.0, &bundle).unwrap().backup_dir;
            assert!(first.starts_with(dir.0.join("backups")));
            let name = first.file_name().unwrap().to_str().unwrap();
            assert!(name.starts_with("pre-import-"), "{name}");
            assert_eq!(text(&first, SETTINGS_FILE), "old settings");
            assert_eq!(text(&first, "midi/Old.json"), "old preset");
            assert_eq!(text(&dir.0, "midi/Old.json"), "old preset");

            let second = import_into_config_dir(&dir.0, &bundle).unwrap().backup_dir;
            assert_ne!(first, second);
        }
    }

    /// Importing `bundle` fails and leaves the settings and the folder list as they were.
    fn assert_rejected(bundle: &PortableSettingsFile) {
        let dir = TempDir::new();
        put(&dir.0, SETTINGS_FILE, "keep");
        assert!(
            import_into_config_dir(&dir.0, bundle).is_err(),
            "{bundle:?}"
        );
        assert_eq!(text(&dir.0, SETTINGS_FILE), "keep");
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    fn good_bundle() -> PortableSettingsFile {
        let source = filled_config();
        export_from_config_dir(&source.0, "0.2.3").unwrap()
    }

    #[test]
    fn bad_payloads_are_rejected_before_any_write() {
        {
            // Wrong schema version is rejected without writing.
            for version in [0, PORTABLE_SCHEMA_VERSION + 1] {
                let mut bundle = good_bundle();
                bundle.schema_version = version;
                assert_rejected(&bundle);
            }
        }
        {
            // Path traversal names are rejected without writing.
            for name in ["../evil", "a/b", "a\\b", "", "..", ".hidden", "a\0b", "CON"] {
                let mut bundle = good_bundle();
                bundle.midi_presets.insert(name.to_owned(), mapping("x"));
                assert_rejected(&bundle);

                let mut bundle = good_bundle();
                bundle.skins.insert(name.to_owned(), skin("x"));
                assert_rejected(&bundle);
            }
        }
        {
            // Corrupt payloads are rejected before any write.
            let mut bad_color = skin("x");
            bad_color["colors"]["bg"] = json!("red");
            let cases: [fn(&mut PortableSettingsFile, Value); 3] = [
                |bundle, _| bundle.settings = Some(json!({ "schema_version": "two" })),
                |bundle, _| {
                    bundle
                        .midi_presets
                        .insert("bad".to_owned(), json!({ "name": 4 }));
                },
                |bundle, color| {
                    bundle.skins.insert("bad".to_owned(), color);
                },
            ];
            for corrupt in cases {
                let mut bundle = good_bundle();
                corrupt(&mut bundle, bad_color.clone());
                assert_rejected(&bundle);
            }
        }
    }

    #[test]
    fn failed_write_restores_the_earlier_files() {
        let bundle = good_bundle();
        let dir = TempDir::new();
        put(&dir.0, SETTINGS_FILE, "old settings");
        // A folder where the last file goes makes that write fail.
        std::fs::create_dir_all(dir.0.join("skins/mine.json")).unwrap();

        let error = import_into_config_dir(&dir.0, &bundle).unwrap_err();
        assert!(
            matches!(&error, PortableError::ImportFailed { not_restored, .. } if not_restored.is_empty()),
            "{error}"
        );
        assert_eq!(text(&dir.0, SETTINGS_FILE), "old settings");
        assert!(!dir.0.join(PRESET_FILE).exists());
        assert!(!dir.0.join("midi/My Deck.json").exists());
    }
}

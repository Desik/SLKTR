//! Read-only Windows ASIO driver detection without `unsafe` code.
//!
//! ASIO drivers register themselves under `HKLM\SOFTWARE\ASIO`. This module lists that key with
//! the built-in `reg` tool and parses the result. It never downloads, installs or changes drivers.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// Official FlexASIO release page, opened only when the user presses its button.
pub const FLEXASIO_URL: &str = "https://github.com/dechamps/FlexASIO/releases";
/// Official ASIO4ALL page, opened only when the user presses its button.
pub const ASIO4ALL_URL: &str = "https://asio4all.org/";
/// SLKTR's audio setup guide.
pub const SLKTR_ASIO_GUIDE_URL: &str = "https://slktr.app/docs/audio-setup/";

/// A Windows audio backend. Anything unknown in a saved file reads as WASAPI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioBackend {
    AsioNew,
    AsioLegacy,
    #[default]
    #[serde(other)]
    Wasapi,
}

impl AudioBackend {
    /// Backends compiled into this build for Windows. WASAPI always comes first.
    pub fn compiled() -> &'static [AudioBackend] {
        #[cfg(all(windows, feature = "asio-new", feature = "asio"))]
        const BACKENDS: &[AudioBackend] = &[
            AudioBackend::Wasapi,
            AudioBackend::AsioNew,
            AudioBackend::AsioLegacy,
        ];
        #[cfg(all(windows, feature = "asio-new", not(feature = "asio")))]
        const BACKENDS: &[AudioBackend] = &[AudioBackend::Wasapi, AudioBackend::AsioNew];
        #[cfg(all(windows, not(feature = "asio-new"), feature = "asio"))]
        const BACKENDS: &[AudioBackend] = &[AudioBackend::Wasapi, AudioBackend::AsioLegacy];
        #[cfg(any(not(windows), all(not(feature = "asio-new"), not(feature = "asio"))))]
        const BACKENDS: &[AudioBackend] = &[AudioBackend::Wasapi];
        BACKENDS
    }

    pub const fn is_asio(self) -> bool {
        !matches!(self, Self::Wasapi)
    }

    pub const fn caption(self) -> &'static str {
        match self {
            Self::AsioNew => "ASIO",
            Self::AsioLegacy => "ASIO SDK",
            Self::Wasapi => "WASAPI",
        }
    }

    pub fn from_device_id(id: &str) -> Self {
        if strip_prefix_ignore_case(id, "asionew:").is_some() {
            Self::AsioNew
        } else if strip_prefix_ignore_case(id, "asio:").is_some() {
            Self::AsioLegacy
        } else {
            Self::Wasapi
        }
    }

    pub fn from_host(name: &str) -> Self {
        let name = name.trim();
        if name.eq_ignore_ascii_case("ASIOnew") {
            Self::AsioNew
        } else if name.eq_ignore_ascii_case("ASIO") {
            Self::AsioLegacy
        } else {
            Self::Wasapi
        }
    }

    pub fn or_available(self, compiled: &[AudioBackend]) -> Self {
        if compiled.contains(&self) {
            self
        } else {
            Self::Wasapi
        }
    }
}

/// One installed ASIO driver, read from the Windows registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AsioDriver {
    pub name: String,
    pub clsid: Option<String>,
}

impl AsioDriver {
    /// The `cpal` device ID for this driver, without loading it.
    pub fn device_id(&self, backend: AudioBackend) -> Option<String> {
        match backend {
            AudioBackend::AsioNew => self.clsid.as_ref().map(|clsid| format!("asionew:{clsid}")),
            AudioBackend::AsioLegacy => Some(format!("asio:{}", self.name)),
            AudioBackend::Wasapi => None,
        }
    }
}

/// What the app knows about Windows ASIO support on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AsioProbeSnapshot {
    pub drivers: Vec<AsioDriver>,
    pub backends: Vec<AudioBackend>,
    pub platform_supported: bool,
}

impl AsioProbeSnapshot {
    pub fn build_enabled(&self) -> bool {
        self.backends.iter().any(|backend| backend.is_asio())
    }
}

/// Status badge and explanation for the ASIO section of the audio settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AsioStatusCopy {
    pub badge: &'static str,
    pub summary: String,
    pub show_driver_links: bool,
}

/// Builds the ASIO status badge, summary and whether to offer driver install links.
pub fn asio_status_copy(snapshot: Option<&AsioProbeSnapshot>, probing: bool) -> AsioStatusCopy {
    if snapshot.is_some_and(|s| !s.platform_supported) || (snapshot.is_none() && !cfg!(windows)) {
        return AsioStatusCopy {
            badge: "WINDOWS ONLY",
            summary: "ASIO audio is available in Windows builds only.".to_owned(),
            show_driver_links: false,
        };
    }
    if probing || snapshot.is_none() {
        return AsioStatusCopy {
            badge: "SCANNING",
            summary: "Scanning Windows for installed ASIO drivers...".to_owned(),
            show_driver_links: false,
        };
    }

    let s = snapshot.unwrap();
    let count = s.drivers.len();
    let plural = if count == 1 { "driver" } else { "drivers" };
    let ready_badge = if s.backends.contains(&AudioBackend::AsioNew) {
        "ASIO READY"
    } else {
        "ASIO READY (SDK)"
    };
    match (s.build_enabled(), count > 0) {
        (false, true) => AsioStatusCopy {
            badge: "WASAPI ONLY",
            summary: format!(
                "{count} ASIO {plural} found on Windows, but this build is WASAPI-only. Use an ASIO build to enable them."
            ),
            show_driver_links: false,
        },
        (false, false) => AsioStatusCopy {
            badge: "WASAPI ONLY",
            summary: "No ASIO drivers found on Windows, and this build is WASAPI-only.".to_owned(),
            show_driver_links: true,
        },
        (true, true) => AsioStatusCopy {
            badge: ready_badge,
            summary: format!(
                "{count} ASIO {plural} ready. Switch to ASIO in the OUTPUT row above to use them."
            ),
            show_driver_links: false,
        },
        (true, false) => AsioStatusCopy {
            badge: ready_badge,
            summary: "ASIO is enabled in this build, but no Windows ASIO drivers were detected."
                .to_owned(),
            show_driver_links: true,
        },
    }
}

/// Looks for installed ASIO drivers and records the compiled ASIO backends.
///
/// Outside Windows this returns an empty list with `platform_supported: false`, so callers stay
/// platform-neutral and never need `cfg` branches.
pub fn probe_asio(backends: &[AudioBackend]) -> AsioProbeSnapshot {
    AsioProbeSnapshot {
        drivers: installed_asio_drivers(),
        backends: backends.to_vec(),
        platform_supported: cfg!(windows),
    }
}

/// Lists the ASIO drivers registered under `HKLM\SOFTWARE\ASIO`. Empty outside Windows.
pub fn installed_asio_drivers() -> Vec<AsioDriver> {
    #[cfg(windows)]
    {
        query_windows_asio_drivers()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Lists the subkeys under `HKLM\SOFTWARE\ASIO` with their values, without showing a console
/// window.
#[cfg(windows)]
fn query_windows_asio_drivers() -> Vec<AsioDriver> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const ASIO_KEY: &str = r"HKLM\SOFTWARE\ASIO";

    let output = Command::new("reg")
        .args(["query", ASIO_KEY, "/s"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match output {
        Ok(output) if output.status.success() => {
            parse_reg_query_asio(&String::from_utf8_lossy(&output.stdout))
        }
        _ => Vec::new(),
    }
}

const ASIO_KEY_PATH: &str = r"HKEY_LOCAL_MACHINE\SOFTWARE\ASIO";

fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        Some(&text[prefix.len()..])
    } else {
        None
    }
}

/// Turns `reg query HKLM\SOFTWARE\ASIO /s` output into sorted, unique ASIO drivers.
///
/// Handles both the full key path lines `reg.exe` normally prints and indented subkey listings.
/// Root key lines, unrelated keys, blank lines and error text are ignored. Only the first segment
/// below the ASIO key is kept, so nested subkeys map back to their driver. A `CLSID` value is
/// attached only while the current key is the driver itself, not one of its nested subkeys.
pub fn parse_reg_query_asio(stdout: &str) -> Vec<AsioDriver> {
    let mut drivers: Vec<AsioDriver> = Vec::new();
    let mut current_driver: Option<usize> = None;

    for raw_line in stdout.lines() {
        let line = raw_line.trim_end_matches('\r');
        let indented = matches!(line.as_bytes().first(), Some(b' ' | b'\t'));
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Some(rest) = strip_prefix_ignore_case(trimmed, ASIO_KEY_PATH) {
            current_driver = None;
            if rest.is_empty() {
                continue; // The root key line itself.
            }
            let Some(path) = rest.strip_prefix('\\') else {
                continue; // A different key whose name only starts with the same text.
            };
            let mut segments = path.split('\\').filter(|part| !part.trim().is_empty());
            let Some(segment) = segments.next() else {
                continue;
            };
            let name = segment.trim();
            if name.is_empty() || name.eq_ignore_ascii_case(ASIO_KEY_PATH) {
                continue;
            }
            let index = driver_index(&mut drivers, name);
            if segments.next().is_none() {
                // The driver key itself, so the values that follow belong to this driver.
                current_driver = Some(index);
            }
            continue;
        }

        if !indented {
            continue;
        }
        if is_value_line(trimmed) {
            let Some(parsed_clsid) = clsid_from_value_line(trimmed) else {
                continue;
            };
            if let (Some(index), Some(clsid)) = (current_driver, parsed_clsid)
                && drivers[index].clsid.is_none()
            {
                drivers[index].clsid = Some(clsid);
            }
            continue;
        }
        current_driver = Some(driver_index(&mut drivers, trimmed));
    }

    drivers.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    drivers
}

/// Finds a driver by case-insensitive name, or adds a new one and returns its index.
fn driver_index(drivers: &mut Vec<AsioDriver>, name: &str) -> usize {
    if let Some(index) = drivers
        .iter()
        .position(|driver| driver.name.eq_ignore_ascii_case(name))
    {
        index
    } else {
        drivers.push(AsioDriver {
            name: name.to_owned(),
            clsid: None,
        });
        drivers.len() - 1
    }
}

/// Whether an indented line is a registry value entry instead of a subkey name.
fn is_value_line(trimmed: &str) -> bool {
    let mut tokens = trimmed.split_whitespace();
    let Some(first) = tokens.next() else {
        return true;
    };
    first == "(Default)"
        || first.starts_with("REG_")
        || tokens.any(|token| token.starts_with("REG_"))
}

/// Reads a `CLSID    REG_SZ    {GUID}` value line. Returns `None` when the line is not a CLSID
/// value, `Some(None)` when it is malformed, and `Some(Some(clsid))` for a well-formed GUID.
fn clsid_from_value_line(trimmed: &str) -> Option<Option<String>> {
    let mut tokens = trimmed.split_whitespace();
    if !tokens.next()?.eq_ignore_ascii_case("CLSID") {
        return None;
    }
    let Some(kind) = tokens.next() else {
        return Some(None);
    };
    if !kind.eq_ignore_ascii_case("REG_SZ") {
        return Some(None);
    }
    let Some(data) = tokens.next() else {
        return Some(None);
    };
    if tokens.next().is_some() {
        return Some(None);
    }
    Some(normalize_clsid(data))
}

/// Turns `{8-4-4-4-12}` hex in braces into uppercase `8-4-4-4-12` without braces.
fn normalize_clsid(raw: &str) -> Option<String> {
    let inner = raw.strip_prefix('{')?.strip_suffix('}')?;
    const GROUP_LENGTHS: [usize; 5] = [8, 4, 4, 4, 12];
    let mut groups = inner.split('-');
    for length in GROUP_LENGTHS {
        let group = groups.next()?;
        if group.len() != length || !group.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
    }
    if groups.next().is_some() {
        return None;
    }
    Some(inner.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn driver(name: &str, clsid: Option<&str>) -> AsioDriver {
        AsioDriver {
            name: name.to_owned(),
            clsid: clsid.map(str::to_owned),
        }
    }

    #[test]
    fn reg_query_output_parses_and_ignores_junk() {
        {
            // Parses full key paths with crlf and sorts case insensitively.
            let output = concat!(
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\Voicemeeter Virtual ASIO\r\n",
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\beta Driver\r\n",
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\Ableton Move\r\n",
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\Alpha Driver\r\n",
            );
            assert_eq!(
                parse_reg_query_asio(output),
                [
                    driver("Ableton Move", None),
                    driver("Alpha Driver", None),
                    driver("beta Driver", None),
                    driver("Voicemeeter Virtual ASIO", None),
                ]
            );
        }
        {
            // Parses clsid values and ignores nested subkey clsid.
            let output = concat!(
                "\r\n",
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\r\n",
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\Realtek ASIO\r\n",
                "    CLSID    REG_SZ    {a80362ff-ce76-4dd9-874a-704c57bf0d6a}\r\n",
                "    Description    REG_SZ    Realtek ASIO\r\n",
                "\r\n",
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\FlexASIO\\Settings\r\n",
                "    clsid    REG_SZ    {11111111-1111-1111-1111-111111111111}\r\n",
                "    BufferSize    REG_DWORD    0x100\r\n",
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\FlexASIO\r\n",
                "    CLSID    REG_SZ    {00000000-0000-0000-0000-000000000000}\r\n",
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\FlexASIO\r\n",
            );
            assert_eq!(
                parse_reg_query_asio(output),
                [
                    driver("FlexASIO", Some("00000000-0000-0000-0000-000000000000")),
                    driver("Realtek ASIO", Some("A80362FF-CE76-4DD9-874A-704C57BF0D6A")),
                ],
                "nested subkey CLSIDs do not attach to the driver"
            );
        }
        {
            // Ignores malformed clsid values and stray clsid lines.
            let output = concat!(
                "    CLSID    REG_SZ    {A80362FF-CE76-4DD9-874A-704C57BF0D6A}\r\n",
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\Short GUID\r\n",
                "    CLSID    REG_SZ    {A80362FF-CE76-4DD9-874A-704C57BF0D6}\r\n",
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\Not Hex\r\n",
                "    CLSID    REG_SZ    {Z80362FF-CE76-4DD9-874A-704C57BF0D6A}\r\n",
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\No Braces\r\n",
                "    CLSID    REG_SZ    A80362FF-CE76-4DD9-874A-704C57BF0D6A\r\n",
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\Wrong Type\r\n",
                "    CLSID    REG_DWORD    0x1\r\n",
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\Extra Data\r\n",
                "    CLSID    REG_SZ    {A80362FF-CE76-4DD9-874A-704C57BF0D6A} more\r\n",
            );
            assert_eq!(
                parse_reg_query_asio(output),
                [
                    driver("Extra Data", None),
                    driver("No Braces", None),
                    driver("Not Hex", None),
                    driver("Short GUID", None),
                    driver("Wrong Type", None),
                ]
            );
        }
        {
            // Parses indented subkey listing and deduplicates case insensitively.
            let output = concat!(
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\r\n",
                "    FlexASIO\r\n",
                "    ASIO4ALL v2\r\n",
                "    flexasio\r\n",
                "    (Default)    REG_SZ    something\r\n",
            );
            assert_eq!(
                parse_reg_query_asio(output),
                [driver("ASIO4ALL v2", None), driver("FlexASIO", None)]
            );
        }
        {
            // Ignores empty output errors root and unrelated keys.
            assert!(parse_reg_query_asio("").is_empty());
            assert!(parse_reg_query_asio("   \r\n\r\n").is_empty());
            assert!(parse_reg_query_asio("HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\r\n").is_empty());
            assert!(
                parse_reg_query_asio(
                    "ERROR: The system was unable to find the specified registry key or value.\r\n"
                )
                .is_empty()
            );
            assert!(
                parse_reg_query_asio(concat!(
                    "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO64\\OtherDriver\r\n",
                    "HKEY_LOCAL_MACHINE\\SOFTWARE\\Other\\ASIO\\FakeDriver\r\n",
                ))
                .is_empty()
            );
        }
        {
            // Strips nested paths after mixed case root.
            let output = "hkey_local_machine\\Software\\Asio\\My Driver\\Parameters\r\n";
            assert_eq!(parse_reg_query_asio(output), [driver("My Driver", None)]);
        }
    }

    #[test]
    fn backends_map_persist_and_fall_back_safely() {
        {
            // Device ids match the backend.
            let realtek = driver("Realtek ASIO", Some("A80362FF-CE76-4DD9-874A-704C57BF0D6A"));
            assert_eq!(
                realtek.device_id(AudioBackend::AsioNew).as_deref(),
                Some("asionew:A80362FF-CE76-4DD9-874A-704C57BF0D6A")
            );
            assert_eq!(
                realtek.device_id(AudioBackend::AsioLegacy).as_deref(),
                Some("asio:Realtek ASIO")
            );
            assert_eq!(realtek.device_id(AudioBackend::Wasapi), None);

            let no_clsid = driver("No CLSID", None);
            assert_eq!(no_clsid.device_id(AudioBackend::AsioNew), None);
            assert_eq!(
                no_clsid.device_id(AudioBackend::AsioLegacy).as_deref(),
                Some("asio:No CLSID")
            );
            assert_eq!(no_clsid.device_id(AudioBackend::Wasapi), None);
        }
        {
            // Backends map from device ids and host names.
            assert_eq!(
                AudioBackend::from_device_id("asionew:A80362FF-CE76-4DD9-874A-704C57BF0D6A"),
                AudioBackend::AsioNew
            );
            assert_eq!(
                AudioBackend::from_device_id("ASIONEW:abc"),
                AudioBackend::AsioNew
            );
            assert_eq!(
                AudioBackend::from_device_id("asio:Realtek ASIO"),
                AudioBackend::AsioLegacy
            );
            assert_eq!(
                AudioBackend::from_device_id("ASIO:Realtek ASIO"),
                AudioBackend::AsioLegacy
            );
            assert_eq!(
                AudioBackend::from_device_id("wasapi:{0.0.0.00000000}"),
                AudioBackend::Wasapi
            );
            assert_eq!(AudioBackend::from_device_id(""), AudioBackend::Wasapi);

            assert_eq!(AudioBackend::from_host("ASIOnew"), AudioBackend::AsioNew);
            assert_eq!(AudioBackend::from_host("asionew"), AudioBackend::AsioNew);
            assert_eq!(AudioBackend::from_host("ASIO"), AudioBackend::AsioLegacy);
            assert_eq!(AudioBackend::from_host("asio"), AudioBackend::AsioLegacy);
            assert_eq!(AudioBackend::from_host("WASAPI"), AudioBackend::Wasapi);
            assert_eq!(AudioBackend::from_host("ASIO extra"), AudioBackend::Wasapi);
        }
        {
            // Or available keeps listed backends and falls back to wasapi.
            assert_eq!(
                AudioBackend::AsioNew.or_available(&[AudioBackend::Wasapi, AudioBackend::AsioNew]),
                AudioBackend::AsioNew
            );
            assert_eq!(
                AudioBackend::AsioNew
                    .or_available(&[AudioBackend::Wasapi, AudioBackend::AsioLegacy]),
                AudioBackend::Wasapi
            );
            assert_eq!(
                AudioBackend::AsioLegacy.or_available(&[AudioBackend::Wasapi]),
                AudioBackend::Wasapi
            );
            assert_eq!(
                AudioBackend::AsioLegacy
                    .or_available(&[AudioBackend::Wasapi, AudioBackend::AsioLegacy]),
                AudioBackend::AsioLegacy
            );
            assert_eq!(
                AudioBackend::Wasapi.or_available(&[AudioBackend::Wasapi]),
                AudioBackend::Wasapi
            );
        }
        {
            // Compiled backends start with wasapi and describe themselves.
            let mut expected = vec![AudioBackend::Wasapi];
            if cfg!(all(windows, feature = "asio-new")) {
                expected.push(AudioBackend::AsioNew);
            }
            if cfg!(all(windows, feature = "asio")) {
                expected.push(AudioBackend::AsioLegacy);
            }
            assert_eq!(AudioBackend::compiled(), expected.as_slice());
            assert_eq!(
                AudioBackend::compiled().first(),
                Some(&AudioBackend::Wasapi)
            );

            assert_eq!(AudioBackend::Wasapi.caption(), "WASAPI");
            assert_eq!(AudioBackend::AsioNew.caption(), "ASIO");
            assert_eq!(AudioBackend::AsioLegacy.caption(), "ASIO SDK");
            assert!(!AudioBackend::Wasapi.is_asio());
            assert!(AudioBackend::AsioNew.is_asio());
            assert!(AudioBackend::AsioLegacy.is_asio());
        }
        {
            // Backend serde round trips and unknown names read as wasapi.
            for (backend, text) in [
                (AudioBackend::Wasapi, "\"wasapi\""),
                (AudioBackend::AsioNew, "\"asio_new\""),
                (AudioBackend::AsioLegacy, "\"asio_legacy\""),
            ] {
                let encoded = serde_json::to_string(&backend).unwrap();
                assert_eq!(encoded, text);
                assert_eq!(
                    serde_json::from_str::<AudioBackend>(&encoded).unwrap(),
                    backend
                );
            }
            assert_eq!(
                serde_json::from_str::<AudioBackend>("\"asio_future\"").unwrap(),
                AudioBackend::Wasapi
            );
            assert_eq!(AudioBackend::default(), AudioBackend::Wasapi);
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn probe_reports_windows_only_off_windows() {
        assert_eq!(
            probe_asio(&[AudioBackend::AsioNew]),
            AsioProbeSnapshot {
                drivers: Vec::new(),
                backends: vec![AudioBackend::AsioNew],
                platform_supported: false,
            }
        );
        assert!(installed_asio_drivers().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn probe_reports_windows_support_and_keeps_drivers_clean() {
        let snapshot = probe_asio(AudioBackend::compiled());
        assert_eq!(snapshot.backends, AudioBackend::compiled());
        assert_eq!(
            snapshot.build_enabled(),
            AudioBackend::compiled().iter().any(|b| b.is_asio())
        );
        assert!(snapshot.platform_supported);
        assert!(
            snapshot
                .drivers
                .iter()
                .all(|driver| !driver.name.trim().is_empty())
        );
        let lowered: Vec<String> = snapshot
            .drivers
            .iter()
            .map(|driver| driver.name.to_ascii_lowercase())
            .collect();
        let mut unique = lowered.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(lowered.len(), unique.len());
        for driver in &snapshot.drivers {
            if let Some(clsid) = &driver.clsid {
                assert_eq!(clsid.len(), 36);
                assert_eq!(clsid.to_ascii_uppercase(), *clsid);
            }
        }
    }

    fn windows_snapshot(backends: &[AudioBackend], drivers: &[&str]) -> AsioProbeSnapshot {
        AsioProbeSnapshot {
            drivers: drivers.iter().map(|name| driver(name, None)).collect(),
            backends: backends.to_vec(),
            platform_supported: true,
        }
    }

    fn assert_copy(actual: AsioStatusCopy, badge: &str, summary: &str, show_driver_links: bool) {
        assert_eq!(actual.badge, badge);
        assert_eq!(actual.summary, summary);
        assert_eq!(actual.show_driver_links, show_driver_links);
    }

    #[test]
    fn asio_panel_state_follows_build_drivers_and_platform() {
        {
            // Wasapi only build with drivers hides install links.
            let wasapi = [AudioBackend::Wasapi];
            let one = windows_snapshot(&wasapi, &["FlexASIO"]);
            assert_copy(
                asio_status_copy(Some(&one), false),
                "WASAPI ONLY",
                "1 ASIO driver found on Windows, but this build is WASAPI-only. Use an ASIO build to enable them.",
                false,
            );

            let two = windows_snapshot(&wasapi, &["ASIO4ALL v2", "FlexASIO"]);
            assert_copy(
                asio_status_copy(Some(&two), false),
                "WASAPI ONLY",
                "2 ASIO drivers found on Windows, but this build is WASAPI-only. Use an ASIO build to enable them.",
                false,
            );
        }
        {
            // Wasapi only build without drivers offers install links.
            let empty = windows_snapshot(&[AudioBackend::Wasapi], &[]);
            assert_copy(
                asio_status_copy(Some(&empty), false),
                "WASAPI ONLY",
                "No ASIO drivers found on Windows, and this build is WASAPI-only.",
                true,
            );
        }
        {
            // Asio build with drivers is ready and hides install links.
            let new = [AudioBackend::Wasapi, AudioBackend::AsioNew];
            let one = windows_snapshot(&new, &["FlexASIO"]);
            assert_copy(
                asio_status_copy(Some(&one), false),
                "ASIO READY",
                "1 ASIO driver ready. Switch to ASIO in the OUTPUT row above to use them.",
                false,
            );

            let both = [
                AudioBackend::Wasapi,
                AudioBackend::AsioNew,
                AudioBackend::AsioLegacy,
            ];
            let two = windows_snapshot(&both, &["ASIO4ALL v2", "FlexASIO"]);
            assert_copy(
                asio_status_copy(Some(&two), false),
                "ASIO READY",
                "2 ASIO drivers ready. Switch to ASIO in the OUTPUT row above to use them.",
                false,
            );
        }
        {
            // Sdk only build reports sdk ready without install links or with them.
            let sdk = [AudioBackend::Wasapi, AudioBackend::AsioLegacy];
            let one = windows_snapshot(&sdk, &["FlexASIO"]);
            assert_copy(
                asio_status_copy(Some(&one), false),
                "ASIO READY (SDK)",
                "1 ASIO driver ready. Switch to ASIO in the OUTPUT row above to use them.",
                false,
            );

            let empty = windows_snapshot(&sdk, &[]);
            assert_copy(
                asio_status_copy(Some(&empty), false),
                "ASIO READY (SDK)",
                "ASIO is enabled in this build, but no Windows ASIO drivers were detected.",
                true,
            );
        }
        {
            // Asio build without drivers is ready and offers install links.
            let empty = windows_snapshot(&[AudioBackend::Wasapi, AudioBackend::AsioNew], &[]);
            assert_copy(
                asio_status_copy(Some(&empty), false),
                "ASIO READY",
                "ASIO is enabled in this build, but no Windows ASIO drivers were detected.",
                true,
            );
        }
        {
            // Probing shows scanning state even with a windows snapshot.
            let snapshot = windows_snapshot(
                &[AudioBackend::Wasapi, AudioBackend::AsioNew],
                &["FlexASIO"],
            );
            assert_copy(
                asio_status_copy(Some(&snapshot), true),
                "SCANNING",
                "Scanning Windows for installed ASIO drivers...",
                false,
            );
            if cfg!(windows) {
                assert_copy(
                    asio_status_copy(None, true),
                    "SCANNING",
                    "Scanning Windows for installed ASIO drivers...",
                    false,
                );
            } else {
                assert_copy(
                    asio_status_copy(None, true),
                    "WINDOWS ONLY",
                    "ASIO audio is available in Windows builds only.",
                    false,
                );
            }
        }
        {
            // Missing snapshot on windows shows scanning state.
            let none = asio_status_copy(None, false);
            if cfg!(windows) {
                assert_copy(
                    none,
                    "SCANNING",
                    "Scanning Windows for installed ASIO drivers...",
                    false,
                );
            } else {
                assert_copy(
                    none,
                    "WINDOWS ONLY",
                    "ASIO audio is available in Windows builds only.",
                    false,
                );
            }
        }
        {
            // Unsupported platform reports windows only.
            let unsupported = AsioProbeSnapshot {
                drivers: vec![driver("Not A Real Driver", None)],
                backends: vec![AudioBackend::AsioNew],
                platform_supported: false,
            };
            for probing in [false, true] {
                assert_copy(
                    asio_status_copy(Some(&unsupported), probing),
                    "WINDOWS ONLY",
                    "ASIO audio is available in Windows builds only.",
                    false,
                );
            }

            let probed = probe_asio(AudioBackend::compiled());
            let expected_badge = if cfg!(windows) {
                if AudioBackend::compiled().contains(&AudioBackend::AsioNew) {
                    "ASIO READY"
                } else if AudioBackend::compiled().contains(&AudioBackend::AsioLegacy) {
                    "ASIO READY (SDK)"
                } else {
                    "WASAPI ONLY"
                }
            } else {
                "WINDOWS ONLY"
            };
            assert_eq!(asio_status_copy(Some(&probed), false).badge, expected_badge);
        }
    }
}

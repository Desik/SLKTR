//! Read-only Windows ASIO driver detection without `unsafe` code.
//!
//! ASIO drivers register themselves under `HKLM\SOFTWARE\ASIO`. This module lists that key with
//! the built-in `reg` tool and parses the result. It never downloads, installs or changes drivers.

#![forbid(unsafe_code)]

/// Official FlexASIO release page, opened only when the user presses its button.
pub const FLEXASIO_URL: &str = "https://github.com/dechamps/FlexASIO/releases";
/// Official ASIO4ALL page, opened only when the user presses its button.
pub const ASIO4ALL_URL: &str = "https://asio4all.org/";
/// SLKTR's audio setup guide.
pub const SLKTR_ASIO_GUIDE_URL: &str = "https://slktr.app/docs/audio-setup/";

/// What the app knows about Windows ASIO support on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AsioProbeSnapshot {
    pub drivers: Vec<String>,
    pub build_enabled: bool,
    pub platform_supported: bool,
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
    match (s.build_enabled, count > 0) {
        (false, true) => AsioStatusCopy {
            badge: "WASAPI MODE",
            summary: format!(
                "{count} ASIO {plural} found on Windows, but this build is WASAPI-only. Use an ASIO build to enable them."
            ),
            show_driver_links: false,
        },
        (false, false) => AsioStatusCopy {
            badge: "WASAPI MODE",
            summary: "No ASIO drivers found on Windows, and this build is WASAPI-only.".to_owned(),
            show_driver_links: true,
        },
        (true, true) => AsioStatusCopy {
            badge: "ASIO READY",
            summary: format!(
                "{count} ASIO {plural} ready. Switch to ASIO in the OUTPUT row above to use them."
            ),
            show_driver_links: false,
        },
        (true, false) => AsioStatusCopy {
            badge: "ASIO READY",
            summary: "ASIO is enabled in this build, but no Windows ASIO drivers were detected."
                .to_owned(),
            show_driver_links: true,
        },
    }
}

/// Looks for installed ASIO drivers.
///
/// Outside Windows this returns an empty list with `platform_supported: false`, so callers stay
/// platform-neutral and never need `cfg` branches.
pub fn probe_asio(build_enabled: bool) -> AsioProbeSnapshot {
    #[cfg(windows)]
    {
        AsioProbeSnapshot {
            drivers: query_windows_asio_drivers(),
            build_enabled,
            platform_supported: true,
        }
    }
    #[cfg(not(windows))]
    {
        AsioProbeSnapshot {
            drivers: Vec::new(),
            build_enabled,
            platform_supported: false,
        }
    }
}

/// Lists the subkeys under `HKLM\SOFTWARE\ASIO` without showing a console window.
#[cfg(windows)]
fn query_windows_asio_drivers() -> Vec<String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const ASIO_KEY: &str = r"HKLM\SOFTWARE\ASIO";

    let output = Command::new("reg")
        .args(["query", ASIO_KEY])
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

/// Turns `reg query HKLM\SOFTWARE\ASIO` output into sorted, unique driver names.
///
/// Handles both the full key path lines `reg.exe` normally prints and indented subkey listings.
/// Root key lines, value lines, blank lines and error text are ignored. Only the first segment
/// below the ASIO key is kept, so nested subkeys map back to their driver.
pub fn parse_reg_query_asio(stdout: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for raw_line in stdout.lines() {
        let line = raw_line.trim_end_matches('\r');
        let indented = matches!(line.as_bytes().first(), Some(b' ' | b'\t'));
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let candidate = if let Some(rest) = strip_prefix_ignore_case(trimmed, ASIO_KEY_PATH) {
            if rest.is_empty() {
                continue; // The root key line itself.
            }
            let Some(path) = rest.strip_prefix('\\') else {
                continue; // A different key whose name only starts with the same text.
            };
            let Some(segment) = path.split('\\').find(|part| !part.trim().is_empty()) else {
                continue;
            };
            segment.trim()
        } else {
            if !indented || is_value_line(trimmed) {
                continue;
            }
            trimmed
        };
        if candidate.is_empty() || candidate.eq_ignore_ascii_case(ASIO_KEY_PATH) {
            continue;
        }
        if names
            .iter()
            .any(|known| known.eq_ignore_ascii_case(candidate))
        {
            continue;
        }
        names.push(candidate.to_owned());
    }
    names.sort_by(|a, b| {
        a.to_ascii_lowercase()
            .cmp(&b.to_ascii_lowercase())
            .then_with(|| a.cmp(b))
    });
    names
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_key_paths_with_crlf_and_sorts_case_insensitively() {
        let output = concat!(
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\Voicemeeter Virtual ASIO\r\n",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\beta Driver\r\n",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\Ableton Move\r\n",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\Alpha Driver\r\n",
        );
        assert_eq!(
            parse_reg_query_asio(output),
            [
                "Ableton Move",
                "Alpha Driver",
                "beta Driver",
                "Voicemeeter Virtual ASIO",
            ]
        );
    }

    #[test]
    fn parses_recursive_output_with_values_and_nested_subkeys() {
        let output = concat!(
            "\r\n",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\r\n",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\Realtek ASIO\r\n",
            "    CLSID    REG_SZ    {A80362FF-CE76-4DD9-874A-704C57BF0D6A}\r\n",
            "    Description    REG_SZ    Realtek ASIO\r\n",
            "\r\n",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\FlexASIO\r\n",
            "    CLSID    REG_SZ    {00000000-0000-0000-0000-000000000000}\r\n",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\FlexASIO\\Settings\r\n",
            "    BufferSize    REG_DWORD    0x100\r\n",
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\\FlexASIO\r\n",
        );
        assert_eq!(
            parse_reg_query_asio(output),
            ["FlexASIO", "Realtek ASIO"],
            "nested subkeys and duplicate entries fold into one driver"
        );
    }

    #[test]
    fn parses_indented_subkey_listing_and_deduplicates_case_insensitively() {
        let output = concat!(
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\ASIO\r\n",
            "    FlexASIO\r\n",
            "    ASIO4ALL v2\r\n",
            "    flexasio\r\n",
            "    (Default)    REG_SZ    something\r\n",
        );
        assert_eq!(parse_reg_query_asio(output), ["ASIO4ALL v2", "FlexASIO"]);
    }

    #[test]
    fn ignores_empty_output_errors_root_and_unrelated_keys() {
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

    #[test]
    fn strips_nested_paths_after_mixed_case_root() {
        let output = "hkey_local_machine\\Software\\Asio\\My Driver\\Parameters\r\n";
        assert_eq!(parse_reg_query_asio(output), ["My Driver"]);
    }

    #[cfg(not(windows))]
    #[test]
    fn probe_reports_windows_only_off_windows() {
        assert_eq!(
            probe_asio(true),
            AsioProbeSnapshot {
                drivers: Vec::new(),
                build_enabled: true,
                platform_supported: false,
            }
        );
    }

    #[cfg(windows)]
    #[test]
    fn probe_reports_windows_support_and_keeps_drivers_clean() {
        let snapshot = probe_asio(true);
        assert!(snapshot.build_enabled);
        assert!(snapshot.platform_supported);
        assert!(
            snapshot
                .drivers
                .iter()
                .all(|driver| !driver.trim().is_empty())
        );
        let lowered: Vec<String> = snapshot
            .drivers
            .iter()
            .map(|driver| driver.to_ascii_lowercase())
            .collect();
        let mut unique = lowered.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(lowered.len(), unique.len());
    }

    fn windows_snapshot(build_enabled: bool, drivers: &[&str]) -> AsioProbeSnapshot {
        AsioProbeSnapshot {
            drivers: drivers.iter().map(|name| (*name).to_owned()).collect(),
            build_enabled,
            platform_supported: true,
        }
    }

    fn assert_copy(actual: AsioStatusCopy, badge: &str, summary: &str, show_driver_links: bool) {
        assert_eq!(actual.badge, badge);
        assert_eq!(actual.summary, summary);
        assert_eq!(actual.show_driver_links, show_driver_links);
    }

    #[test]
    fn wasapi_only_build_with_drivers_hides_install_links() {
        let one = windows_snapshot(false, &["FlexASIO"]);
        assert_copy(
            asio_status_copy(Some(&one), false),
            "WASAPI MODE",
            "1 ASIO driver found on Windows, but this build is WASAPI-only. Use an ASIO build to enable them.",
            false,
        );

        let two = windows_snapshot(false, &["ASIO4ALL v2", "FlexASIO"]);
        assert_copy(
            asio_status_copy(Some(&two), false),
            "WASAPI MODE",
            "2 ASIO drivers found on Windows, but this build is WASAPI-only. Use an ASIO build to enable them.",
            false,
        );
    }

    #[test]
    fn wasapi_only_build_without_drivers_offers_install_links() {
        let empty = windows_snapshot(false, &[]);
        assert_copy(
            asio_status_copy(Some(&empty), false),
            "WASAPI MODE",
            "No ASIO drivers found on Windows, and this build is WASAPI-only.",
            true,
        );
    }

    #[test]
    fn asio_build_with_drivers_is_ready_and_hides_install_links() {
        let one = windows_snapshot(true, &["FlexASIO"]);
        assert_copy(
            asio_status_copy(Some(&one), false),
            "ASIO READY",
            "1 ASIO driver ready. Switch to ASIO in the OUTPUT row above to use them.",
            false,
        );

        let two = windows_snapshot(true, &["ASIO4ALL v2", "FlexASIO"]);
        assert_copy(
            asio_status_copy(Some(&two), false),
            "ASIO READY",
            "2 ASIO drivers ready. Switch to ASIO in the OUTPUT row above to use them.",
            false,
        );
    }

    #[test]
    fn asio_build_without_drivers_is_ready_and_offers_install_links() {
        let empty = windows_snapshot(true, &[]);
        assert_copy(
            asio_status_copy(Some(&empty), false),
            "ASIO READY",
            "ASIO is enabled in this build, but no Windows ASIO drivers were detected.",
            true,
        );
    }

    #[test]
    fn probing_shows_scanning_state_even_with_a_windows_snapshot() {
        let snapshot = windows_snapshot(true, &["FlexASIO"]);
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

    #[test]
    fn missing_snapshot_on_windows_shows_scanning_state() {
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

    #[test]
    fn unsupported_platform_reports_windows_only() {
        let unsupported = AsioProbeSnapshot {
            drivers: vec!["Not A Real Driver".to_owned()],
            build_enabled: true,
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

        let probed = probe_asio(true);
        let expected_badge = if cfg!(windows) {
            "ASIO READY"
        } else {
            "WINDOWS ONLY"
        };
        assert_eq!(asio_status_copy(Some(&probed), false).badge, expected_badge);
    }
}

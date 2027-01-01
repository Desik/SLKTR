//! Names for files on a drive that Windows, macOS, Linux and players accept.

/// The longest folder and file name, in UTF-16 units as FAT32 and exFAT count. Together with the
/// folders around them they stay far below the 260 that many Windows programs allow.
const FOLDER: usize = 40;
const STEM: usize = 80;
const EXTENSION: usize = 10;

/// Why a file name on the drive differs from the one on the computer. The first reason that
/// applies is the one that is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameReason {
    /// Characters that a file name cannot have were replaced, or a leading dot, leading space or
    /// trailing dot or space was changed.
    Characters,
    /// The name is one that Windows keeps for a device, such as `CON`, `NUL` or `COM1`.
    ReservedName,
    /// Another file already had the name, so a number was added: `Song (2).mp3`.
    Duplicate,
    /// The name had to be shortened to the limit for folders, stems or extensions.
    TooLong,
}

pub(super) fn folder(name: &str) -> String {
    clean(name, FOLDER)
}

/// `number` makes a second file of the same name: `Version (2).mp3`.
pub(super) fn file(stem: &str, extension: &str, number: usize) -> String {
    let suffix = if number > 1 {
        format!(" ({number})")
    } else {
        String::new()
    };
    let stem = clean(stem, STEM - suffix.len());
    format!("{stem}{suffix}.{}", clean(extension, EXTENSION))
}

/// Why `chosen` differs from the source name, if it does. `chosen` is the file name on the drive.
pub(super) fn reason(stem: &str, extension: &str, chosen: &str) -> Option<RenameReason> {
    let original = if extension.is_empty() {
        stem.to_owned()
    } else {
        format!("{stem}.{extension}")
    };
    if chosen == original {
        return None;
    }
    if needs_cleaning(stem) || needs_cleaning(extension) {
        return Some(RenameReason::Characters);
    }
    let device = stem.split('.').next().unwrap_or_default().trim_end();
    if is_device(&device.to_uppercase()) {
        return Some(RenameReason::ReservedName);
    }
    let cleaned_extension = clean(extension, EXTENSION);
    let end = format!(".{cleaned_extension}");
    let chosen_stem = chosen.strip_suffix(&end).unwrap_or(chosen);
    let suffix = number_suffix_len(chosen_stem);
    if clean(stem, STEM.saturating_sub(suffix)) != stem || cleaned_extension != extension {
        return Some(RenameReason::TooLong);
    }
    Some(RenameReason::Duplicate)
}

/// What `clean` changes besides shortening: forbidden or control characters, a leading dot, a
/// leading space, or a trailing dot or space. An empty name also counts, because `clean` turns it
/// into `_`.
fn needs_cleaning(text: &str) -> bool {
    text.is_empty()
        || text
            .chars()
            .any(|c| c.is_control() || r#"/\:*?"<>|"#.contains(c))
        || text.trim_start().len() != text.len()
        || text.trim_end_matches(['.', ' ']).len() != text.len()
        || text.starts_with('.')
}

/// The length of a ` (2)` that a number added to the stem.
fn number_suffix_len(stem: &str) -> usize {
    let Some(open) = stem.rfind(" (") else {
        return 0;
    };
    let Some(number) = stem[open + 2..].strip_suffix(')') else {
        return 0;
    };
    let numbered = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    if numbered && number != "1" {
        stem.len() - open
    } else {
        0
    }
}

/// A name that needs no change. `..`, a name with a drive or stream in it, and a device never do.
pub(super) fn is_plain(name: &str) -> bool {
    !name.is_empty() && clean(name, 255) == name
}

fn clean(name: &str, limit: usize) -> String {
    let mut clean = String::with_capacity(name.len());
    let mut units = 0;
    let mut bytes = 0;
    for c in name.trim_start().chars() {
        let bad = c.is_control() || r#"/\:*?"<>|"#.contains(c);
        let c = if bad { '_' } else { c };
        units += c.len_utf16();
        bytes += c.len_utf8();
        // Linux file systems count bytes.
        if units > limit || bytes > 240 {
            break;
        }
        clean.push(c);
    }
    // Windows drops dots and spaces at the end. A dot at the start hides a file.
    clean.truncate(clean.trim_end_matches(['.', ' ']).len());
    if clean.starts_with('.') {
        clean.replace_range(..1, "_");
    }
    let device = clean.split('.').next().unwrap_or_default().trim_end();
    if is_device(&device.to_uppercase()) {
        let end = device.len();
        clean.insert(end, '_');
    }
    if clean.is_empty() {
        clean.push('_');
    }
    clean
}

/// Names that Windows keeps for devices, with any extension.
fn is_device(name: &str) -> bool {
    if matches!(
        name,
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) {
        return true;
    }
    ["COM", "LPT"].iter().any(|port| {
        let mut rest = name.strip_prefix(port).unwrap_or_default().chars();
        matches!(rest.next(), Some('0'..='9' | '¹' | '²' | '³')) && rest.next().is_none()
    })
}

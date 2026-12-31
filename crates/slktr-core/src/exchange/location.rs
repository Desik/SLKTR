//! Paths and `file:` addresses from Windows, macOS and Linux.
//!
//! Everything here is text work and touches no drive, so a library made on one system can be
//! read, checked and written on another.

use std::path::{Path, PathBuf};

/// Longer paths do not exist on any system SLKTR runs on.
const MAX_PATH_CHARS: usize = 32_767;

/// Why a location cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocationError {
    /// Empty, damaged, or a kind of name that is never a music file.
    Unsupported,
    /// An internet address.
    Stream,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    /// `C:\Music` or `\\server\share`.
    Windows,
    /// `/Users/dj/Music`.
    Posix,
}

/// The separator for a Windows path. Other systems read such a path too, and only find the file
/// name in it when it uses their own separator.
const WINDOWS_SEPARATOR: char = if cfg!(windows) { '\\' } else { '/' };

fn is_drive(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// `C:\` or `C:/` at the start. `C:name` depends on a current folder and is not absolute.
fn has_drive_root(text: &str) -> bool {
    text.get(..2).is_some_and(is_drive) && matches!(text.as_bytes().get(2), Some(b'/' | b'\\'))
}

fn is_unc(text: &str) -> bool {
    text.starts_with("\\\\") || text.starts_with("//")
}

fn style_of(text: &str) -> Option<Style> {
    if has_drive_root(text) || is_unc(text) {
        Some(Style::Windows)
    } else if text.starts_with('/') {
        Some(Style::Posix)
    } else {
        None
    }
}

/// The name before `://`, such as `https`.
fn has_scheme(text: &str) -> bool {
    text.split_once("://").is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme.as_bytes()[0].is_ascii_alphabetic()
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    })
}

/// Internet music, which can be left out of a library knowingly. Any other address, such as `smb:`
/// for a shared folder, may well stand for a file.
pub(super) fn is_stream(text: &str) -> bool {
    const STREAMS: [&str; 15] = [
        "http",
        "https",
        "rtmp",
        "rtsp",
        "mms",
        "streaming",
        "netsearch",
        "soundcloud",
        "beatport",
        "beatsource",
        "tidal",
        "spotify",
        "applemusic",
        "deezer",
        "qobuz",
    ];
    text.split_once(':')
        .is_some_and(|(scheme, _)| STREAMS.contains(&scheme.to_ascii_lowercase().as_str()))
}

fn is_file_uri(text: &str) -> bool {
    text.get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file:"))
}

/// Reads an absolute path or a `file:` address, as Rekordbox writes them.
pub fn parse_location(text: &str) -> Result<PathBuf, LocationError> {
    let text = text.trim();
    if is_file_uri(text) {
        return clean(&uri_to_path(text)?);
    }
    if has_scheme(text) {
        return Err(if is_stream(text) {
            LocationError::Stream
        } else {
            LocationError::Unsupported
        });
    }
    clean(text)
}

/// Reads an absolute path of a program that writes `/` on every system, as Mixxx does.
pub(super) fn parse_native(text: &str) -> Result<PathBuf, LocationError> {
    if style_of(text) == Some(Style::Windows) {
        return clean(&text.replace(['/', '\\'], WINDOWS_SEPARATOR.encode_utf8(&mut [0; 4])));
    }
    parse_location(text)
}

/// Reads one playlist line. Relative paths start in `base`, the folder of the playlist.
pub fn parse_entry(text: &str, base: &Path) -> Result<PathBuf, LocationError> {
    if is_file_uri(text) || has_scheme(text) || style_of(text).is_some() {
        return parse_location(text);
    }
    if text.is_empty() || text.get(..2).is_some_and(is_drive) {
        return Err(LocationError::Unsupported);
    }
    let base = base.to_string_lossy();
    // A playlist made on Windows can use `\` on every system.
    let foreign = !cfg!(windows) && text.contains('\\') && !text.contains('/');
    let entry = if cfg!(windows) {
        text.replace('/', "\\")
    } else if foreign {
        text.replace('\\', "/")
    } else {
        text.to_owned()
    };
    let separator = std::path::MAIN_SEPARATOR;
    let joined = if base.is_empty() {
        entry
    } else if base.ends_with(['/', '\\']) {
        format!("{base}{entry}")
    } else {
        format!("{base}{separator}{entry}")
    };
    if style_of(&joined).is_none() {
        // Only a playlist opened through a relative path itself. Tests and the command line do so.
        return check_names(&joined, cfg!(windows)).map(|()| PathBuf::from(joined));
    }
    clean(&joined)
}

fn uri_to_path(uri: &str) -> Result<String, LocationError> {
    let rest = &uri[5..];
    let (host, path) = match rest.strip_prefix("//") {
        Some(rest) => rest.split_at(rest.find('/').unwrap_or(rest.len())),
        None => ("", rest),
    };
    if path.is_empty() {
        return Err(LocationError::Unsupported);
    }
    let path = percent_decode(path)?;
    let text = if host.is_empty() || host.eq_ignore_ascii_case("localhost") {
        // `/C:/Music` is a drive path.
        match path.strip_prefix('/') {
            Some(drive) if has_drive_root(drive) => drive.to_owned(),
            _ => path,
        }
    } else if is_drive(host) {
        format!("{host}{path}")
    } else {
        format!("//{host}{path}")
    };
    Ok(match style_of(&text) {
        Some(Style::Windows) => {
            text.replace(['/', '\\'], WINDOWS_SEPARATOR.encode_utf8(&mut [0; 4]))
        }
        _ => text,
    })
}

fn percent_decode(text: &str) -> Result<String, LocationError> {
    let hex = |byte: Option<&u8>| char::from(*byte?).to_digit(16).map(|digit| digit as u8);
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let (Some(high), Some(low)) = (hex(bytes.get(index + 1)), hex(bytes.get(index + 2)))
        {
            decoded.push(high * 16 + low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).map_err(|_| LocationError::Unsupported)
}

/// Refuses names that are never music, and works out `.` and `..`, so that one file has one path.
fn clean(text: &str) -> Result<PathBuf, LocationError> {
    // `\\?\` only lifts the length limit. `\\.\` opens devices.
    let text = match text.strip_prefix(r"\\?\") {
        Some(rest) if has_drive_root(rest) => rest.to_owned(),
        Some(rest) => match rest.strip_prefix(r"UNC\") {
            Some(rest) => format!(r"\\{rest}"),
            None => return Err(LocationError::Unsupported),
        },
        None => text.to_owned(),
    };
    let style = style_of(&text).ok_or(LocationError::Unsupported)?;
    let windows = style == Style::Windows;
    check_names(&text, windows)?;
    let is_separator = |c: char| c == '/' || (windows && c == '\\');
    if !text
        .split(is_separator)
        .any(|part| matches!(part, "." | ".."))
    {
        return Ok(PathBuf::from(text));
    }
    let separator = if !windows || !text.contains('\\') {
        '/'
    } else {
        '\\'
    };
    // The part that `..` cannot leave: `C:\`, `\\server\share\` or `/`.
    let fixed = match style {
        Style::Posix => 0,
        Style::Windows if is_unc(&text) => 2,
        Style::Windows => 1,
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in text.split(is_separator) {
        match part {
            "" | "." => {}
            ".." => {
                if parts.len() > fixed {
                    parts.pop();
                }
            }
            part => parts.push(part),
        }
    }
    let body = parts.join(separator.encode_utf8(&mut [0; 4]));
    Ok(PathBuf::from(match style {
        Style::Windows if is_unc(&text) => format!("{separator}{separator}{body}"),
        Style::Windows => body,
        Style::Posix => format!("/{body}"),
    }))
}

fn check_names(text: &str, windows: bool) -> Result<(), LocationError> {
    if text.len() > MAX_PATH_CHARS || text.chars().any(char::is_control) {
        return Err(LocationError::Unsupported);
    }
    if windows {
        let after_drive = if has_drive_root(text) {
            &text[2..]
        } else {
            text
        };
        let device = network_host(Path::new(text)).is_some_and(|host| host == "." || host == "?");
        // A colon opens a hidden second stream of a file.
        if device || after_drive.contains(':') {
            return Err(LocationError::Unsupported);
        }
    }
    Ok(())
}

/// The computer that a network path names, in lower case. Opening such a path contacts it and can
/// send it the user's sign-in, so a file from elsewhere must not choose it freely.
pub fn network_host(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    if !is_unc(&text) {
        return None;
    }
    let host = text[2..].split(['/', '\\']).next().unwrap_or_default();
    Some(host.to_lowercase())
}

/// Writes a path as the `file://localhost/` address that Rekordbox uses. `None` when the path is
/// not absolute.
pub fn to_uri(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    let style = style_of(text)?;
    if text.chars().any(char::is_control) {
        return None;
    }
    let text = if style == Style::Windows {
        text.replace('\\', "/")
    } else {
        text.to_owned()
    };
    let (start, rest) = if has_drive_root(&text) {
        (format!("file://localhost/{}", &text[..2]), &text[2..])
    } else if style == Style::Windows {
        ("file://".to_owned(), text.trim_start_matches('/'))
    } else {
        ("file://localhost".to_owned(), text.as_str())
    };
    let mut uri = start;
    for byte in rest.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~') {
            uri.push(char::from(byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    Some(uri)
}

/// `path` as seen from the folder `base`, with `/`, which every player reads. `None` when they
/// share no drive or network share.
pub fn relative_to(path: &Path, base: &Path) -> Option<String> {
    let (path, base) = (path.to_str()?, base.to_str()?);
    let style = style_of(path)?;
    if style_of(base)? != style || is_unc(path) != is_unc(base) {
        return None;
    }
    let windows = style == Style::Windows;
    // The parts that must agree: a drive, or a computer and its share.
    let root = match style {
        Style::Posix => 0,
        Style::Windows if is_unc(path) => 2,
        Style::Windows => 1,
    };
    let split = |text: &str| -> Vec<String> {
        text.split(|c| c == '/' || (windows && c == '\\'))
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let (path, base) = (split(path), split(base));
    let same = |a: &str, b: &str| a == b || (windows && a.to_lowercase() == b.to_lowercase());
    let shared = path
        .iter()
        .zip(&base)
        .take_while(|(a, b)| same(a, b))
        .count();
    if shared < root || shared >= path.len() {
        return None;
    }
    let mut parts = vec!["..".to_owned(); base.len() - shared];
    parts.extend_from_slice(&path[shared..]);
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn location(text: &str) -> Result<String, LocationError> {
        // Compare with one separator, so that every system checks the paths of all three.
        parse_location(text).map(|path| path.to_string_lossy().replace('\\', "/"))
    }

    #[test]
    fn locations_of_all_systems_survive_a_round_trip() {
        for path in [
            r"C:\Music\Dub & Roots\a b#1 100% +.mp3",
            r"D:\Sets\Café ñandú 日本.flac",
            r"\\nas\music\King Tubby\x.wav",
            "/Users/dj/Music/a b.mp3",
            "/Volumes/USB STICK/Contents/x.aiff",
            "/home/dj/Música/tab;semi'quote.ogg",
        ] {
            let uri = to_uri(Path::new(path)).unwrap();
            assert!(uri.is_ascii() && uri.starts_with("file://"), "{uri}");
            assert_eq!(location(&uri).unwrap(), path.replace('\\', "/"), "{uri}");
        }
        assert_eq!(
            to_uri(Path::new(r"C:\Music\a b.mp3")).unwrap(),
            "file://localhost/C:/Music/a%20b.mp3"
        );
        assert_eq!(
            to_uri(Path::new("/Users/dj/a.mp3")).unwrap(),
            "file://localhost/Users/dj/a.mp3"
        );
        assert_eq!(to_uri(Path::new("a.mp3")), None);
        for uri in ["file:///C:/a.mp3", "file:/C:/a.mp3", "file://C:/a.mp3"] {
            assert_eq!(location(uri).unwrap(), "C:/a.mp3", "{uri}");
        }
    }

    #[test]
    fn hostile_locations_are_refused_and_dots_are_worked_out() {
        for text in [
            "",
            "   ",
            "file://",
            "file://localhost",
            "music.mp3",
            "C:music.mp3",
            r"\\.\PhysicalDrive0\a.mp3",
            r"\\?\GLOBALROOT\Device\a.mp3",
            "//./pipe/a.mp3",
            r"C:\Music\a.mp3:hidden.mp3",
            "smb://nas/a.mp3",
            "afp://nas/a.mp3",
            "file://localhost/C:/a%00.mp3",
            "/music/a\u{7}.mp3",
            "file:///C:/bad%FFutf8.mp3",
        ] {
            assert_eq!(location(text), Err(LocationError::Unsupported), "{text:?}");
        }
        assert_eq!(
            location(&format!("/{}", "a".repeat(40_000))),
            Err(LocationError::Unsupported)
        );
        for text in ["https://example.com/a.mp3", "soundcloud://1"] {
            assert_eq!(location(text), Err(LocationError::Stream), "{text}");
        }
        for (text, clean) in [
            (r"C:\Music\..\Sets\.\a.mp3", "C:/Sets/a.mp3"),
            (r"C:\..\..\..\a.mp3", "C:/a.mp3"),
            (r"\\nas\music\..\..\..\a.mp3", "//nas/music/a.mp3"),
            ("/../../etc/../a.mp3", "/a.mp3"),
            (r"\\?\C:\Music\a.mp3", "C:/Music/a.mp3"),
            (r"\\?\UNC\nas\music\a.mp3", "//nas/music/a.mp3"),
        ] {
            assert_eq!(location(text).unwrap(), clean, "{text}");
        }
        assert_eq!(
            network_host(Path::new(r"\\NAS\m\a.mp3")).as_deref(),
            Some("nas")
        );
        assert_eq!(network_host(Path::new("/nas/a.mp3")), None);
    }

    #[test]
    fn relative_paths_stay_on_one_drive() {
        let relative = |path: &str, base: &str| relative_to(Path::new(path), Path::new(base));
        assert_eq!(
            relative(r"C:\Music\Dub\a.mp3", r"c:\music\Lists").as_deref(),
            Some("../Dub/a.mp3")
        );
        assert_eq!(relative("/m/a.mp3", "/m").as_deref(), Some("a.mp3"));
        assert_eq!(relative("/m/a.mp3", "/M").as_deref(), Some("../m/a.mp3"));
        assert_eq!(relative(r"D:\a.mp3", r"C:\Lists"), None);
        assert_eq!(relative(r"\\nas\a\x.mp3", r"\\nas\b"), None);
        assert_eq!(
            relative(r"\\nas\a\x.mp3", r"\\nas\a\l").as_deref(),
            Some("../x.mp3")
        );
    }
}

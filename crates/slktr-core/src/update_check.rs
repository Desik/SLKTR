//! Background check for a newer SLKTR release.
//!
//! The check runs the operating system's `curl` on its own short-lived thread, so SLKTR needs no
//! HTTP or TLS dependency and neither the UI nor the audio thread ever waits for the network.
//! Every failure (offline, timeout, rate limit, missing `curl`, odd reply) is silent: the last
//! known result stays and the next launch tries again.

use crate::preset::save_json;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// How long one successful check stays valid.
pub const UPDATE_CACHE_TTL_SECS: u64 = 86_400;
pub const DEFAULT_UPDATE_URL: &str = "https://api.github.com/repos/desik/slktr/releases/latest";
/// Overrides [`DEFAULT_UPDATE_URL`]. It must be an `https://` address.
pub const UPDATE_URL_ENV: &str = "SLKTR_UPDATE_URL";

/// Tags end up in the header, so anything longer is treated as malformed.
const MAX_TAG_LEN: usize = 64;
const MAX_URL_LEN: usize = 512;

// ── Versions ────────────────────────────────────────────────────────────────

/// A semantic version. Build metadata (`+…`) is accepted and ignored, as it has no precedence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// Dot-separated pre-release identifiers. Empty for a stable release.
    pub pre: Vec<String>,
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self
                    .pre
                    .iter()
                    .zip(&other.pre)
                    .map(|(a, b)| compare_identifier(a, b))
                    .find(|order| order.is_ne())
                    .unwrap_or_else(|| self.pre.len().cmp(&other.pre.len())),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn is_numeric(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// Numbers compare by value and sort below words. Without leading zeros the longer number is
/// the larger one, so no identifier can overflow.
fn compare_identifier(a: &str, b: &str) -> Ordering {
    match (is_numeric(a), is_numeric(b)) {
        (true, true) => a.len().cmp(&b.len()).then_with(|| a.cmp(b)),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => a.cmp(b),
    }
}

/// Parses `major.minor.patch[-pre][+build]` with an optional leading `v`.
pub fn parse_semver(tag: &str) -> Option<SemVer> {
    if tag.len() > MAX_TAG_LEN {
        return None;
    }
    let text = tag.strip_prefix(['v', 'V']).unwrap_or(tag);
    let valid_identifier =
        |id: &str| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let no_leading_zero = |id: &str| id.len() == 1 || !id.starts_with('0');

    let text = match text.split_once('+') {
        Some((version, build)) if build.split('.').all(valid_identifier) => version,
        Some(_) => return None,
        None => text,
    };
    let (core, pre) = match text.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (text, None),
    };
    let mut numbers = core.split('.').map(|part| {
        (is_numeric(part) && no_leading_zero(part))
            .then(|| part.parse::<u64>().ok())
            .flatten()
    });
    let (major, minor, patch) = (numbers.next()??, numbers.next()??, numbers.next()??);
    if numbers.next().is_some() {
        return None;
    }
    let pre: Vec<String> = pre
        .map(|pre| pre.split('.').map(str::to_owned).collect())
        .unwrap_or_default();
    pre.iter()
        .all(|id| valid_identifier(id) && (!is_numeric(id) || no_leading_zero(id)))
        .then_some(SemVer {
            major,
            minor,
            patch,
            pre,
        })
}

/// True when `remote_tag` is a later version than `current`. Malformed input is never newer.
pub fn is_newer_version(remote_tag: &str, current: &str) -> bool {
    match (parse_semver(remote_tag), parse_semver(current)) {
        (Some(remote), Some(current)) => remote > current,
        _ => false,
    }
}

// ── Cache ───────────────────────────────────────────────────────────────────

/// The last successful check, stored as JSON beside the settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCache {
    pub last_checked_unix: u64,
    #[serde(default)]
    pub latest_version: Option<String>,
    #[serde(default)]
    pub release_url: Option<String>,
}

impl UpdateCache {
    /// A timestamp in the future (the clock was set back) counts as expired.
    pub fn is_fresh(&self, now_unix: u64) -> bool {
        now_unix
            .checked_sub(self.last_checked_unix)
            .is_some_and(|age| age < UPDATE_CACHE_TTL_SECS)
    }

    /// `None` when the file is missing, unreadable or holds a version or address SLKTR would
    /// not have written.
    pub fn load_cache(path: &Path) -> Option<Self> {
        let cache: Self = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        let version_ok = cache
            .latest_version
            .as_deref()
            .is_none_or(|tag| parse_semver(tag).is_some());
        let url_ok = cache.release_url.as_deref().is_none_or(is_safe_release_url);
        (version_ok && url_ok).then_some(cache)
    }

    /// Best effort: without a writable config folder the next launch simply checks again.
    pub fn save_cache(&self, path: &Path) {
        let _ = save_json(path, self);
    }
}

/// `update_check.json` in SLKTR's config folder.
pub fn update_cache_path() -> PathBuf {
    crate::preset::config_dir().join("update_check.json")
}

// ── Release data ────────────────────────────────────────────────────────────

/// Extracts `(tag_name, html_url)` from GitHub's "latest release" reply. `None` unless the tag
/// is a semantic version and the address passes [`is_safe_release_url`].
pub fn parse_github_release_json(body: &str) -> Option<(String, String)> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
        html_url: String,
    }
    let release: Release = serde_json::from_str(body).ok()?;
    (parse_semver(&release.tag_name).is_some() && is_safe_release_url(&release.html_url))
        .then_some((release.tag_name, release.html_url))
}

/// Accepts plain `https://` addresses only.
///
/// This is an allowlist because Windows opens the address through `cmd`, where `&`, `|`, `^` or
/// `%` in a hostile reply could run a command. `@` is out because it can disguise the host.
pub fn is_safe_release_url(url: &str) -> bool {
    url.len() <= MAX_URL_LEN
        && url
            .strip_prefix("https://")
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_alphanumeric()))
        && url
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~/:?#=+".contains(&b))
}

/// Opens a release page in the default browser. Returns false for an unsafe address or when no
/// browser could be started.
pub fn open_release_url(url: &str) -> bool {
    if !is_safe_release_url(url) {
        return false;
    }
    let mut command = if cfg!(windows) {
        let mut command = quiet_command("cmd");
        // `start` takes its first quoted argument as a window title.
        command.args(["/C", "start", "", url]);
        command
    } else {
        let mut command = quiet_command(if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        });
        command.arg(url);
        command
    };
    command.stdout(Stdio::null()).spawn().is_ok()
}

/// A command without input, error output or (on Windows) a flashing console window.
fn quiet_command(program: &str) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

// ── Checker ─────────────────────────────────────────────────────────────────

/// What the UI and the companion tools show.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateSnapshot {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_url: Option<String>,
    pub update_available: bool,
    pub checking: bool,
    /// Unix time of the last successful check.
    pub last_checked_unix: Option<u64>,
}

impl UpdateSnapshot {
    fn apply(&mut self, cache: UpdateCache) {
        self.update_available = cache.release_url.is_some()
            && cache
                .latest_version
                .as_deref()
                .is_some_and(|latest| is_newer_version(latest, &self.current_version));
        self.latest_version = cache.latest_version;
        self.release_url = cache.release_url;
        self.last_checked_unix = Some(cache.last_checked_unix);
    }
}

type Fetch = dyn Fn(&str) -> Option<String> + Send + Sync;

struct Shared {
    cache_path: PathBuf,
    url: String,
    fetch: Box<Fetch>,
    snapshot: Mutex<UpdateSnapshot>,
    revision: AtomicU64,
}

impl Shared {
    /// Only ever held to copy or replace the snapshot, never during file or network access.
    fn lock(&self) -> MutexGuard<'_, UpdateSnapshot> {
        self.snapshot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn bump(&self) {
        self.revision.fetch_add(1, AtomicOrdering::Release);
    }

    fn run(&self) {
        let found = (self.fetch)(&self.url)
            .as_deref()
            .and_then(parse_github_release_json)
            .map(|(tag, url)| UpdateCache {
                last_checked_unix: unix_now(),
                latest_version: Some(tag),
                release_url: Some(url),
            });
        if let Some(cache) = &found {
            cache.save_cache(&self.cache_path);
        }
        let mut snapshot = self.lock();
        if let Some(cache) = found {
            snapshot.apply(cache);
        }
        snapshot.checking = false;
        drop(snapshot);
        self.bump();
    }
}

/// Non-blocking handle to the update check. Clones share the same state.
#[derive(Clone)]
pub struct UpdateChecker {
    shared: Arc<Shared>,
}

impl UpdateChecker {
    /// Shows the cached result and, when `check_for_updates` is set and that result is missing
    /// or older than 24 hours, starts one background check. `url` of `None` uses
    /// [`UPDATE_URL_ENV`] or [`DEFAULT_UPDATE_URL`].
    pub fn new(
        current_version: &str,
        check_for_updates: bool,
        cache_path: PathBuf,
        url: Option<String>,
    ) -> Self {
        let url = url
            .or_else(|| std::env::var(UPDATE_URL_ENV).ok())
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| DEFAULT_UPDATE_URL.to_owned());
        let user_agent = format!("User-Agent: slktr/{current_version}");
        Self::with_fetcher(
            current_version,
            check_for_updates,
            cache_path,
            url,
            move |url| curl(url, &user_agent),
        )
    }

    /// [`Self::new`] with the download replaced, so tests stay offline.
    pub fn with_fetcher(
        current_version: &str,
        check_for_updates: bool,
        cache_path: PathBuf,
        url: String,
        fetch: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        let mut snapshot = UpdateSnapshot {
            current_version: current_version.to_owned(),
            ..UpdateSnapshot::default()
        };
        if let Some(cache) = UpdateCache::load_cache(&cache_path) {
            snapshot.apply(cache);
        }
        let checker = Self {
            shared: Arc::new(Shared {
                cache_path,
                url,
                fetch: Box::new(fetch),
                snapshot: Mutex::new(snapshot),
                revision: AtomicU64::new(0),
            }),
        };
        if check_for_updates {
            checker.check_if_due();
        }
        checker
    }

    /// Starts a check unless the last one is younger than 24 hours. Call it when the user turns
    /// the setting on.
    pub fn check_if_due(&self) -> bool {
        let last_checked_unix = self.shared.lock().last_checked_unix;
        let fresh = last_checked_unix.is_some_and(|last_checked_unix| {
            UpdateCache {
                last_checked_unix,
                ..UpdateCache::default()
            }
            .is_fresh(unix_now())
        });
        !fresh && self.check_now()
    }

    /// Starts a check regardless of the cache. Returns false when one is already running or the
    /// thread could not be started.
    pub fn check_now(&self) -> bool {
        if std::mem::replace(&mut self.shared.lock().checking, true) {
            return false;
        }
        self.shared.bump();
        let shared = Arc::clone(&self.shared);
        let started = std::thread::Builder::new()
            .name("slktr-update-check".into())
            .spawn(move || shared.run())
            .is_ok();
        if !started {
            self.shared.lock().checking = false;
            self.shared.bump();
        }
        started
    }

    pub fn snapshot(&self) -> UpdateSnapshot {
        self.shared.lock().clone()
    }

    /// Changes whenever the snapshot does, so a poll loop can skip copying it.
    pub fn revision(&self) -> u64 {
        self.shared.revision.load(AtomicOrdering::Acquire)
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Downloads `url` with the system's `curl`. `--proto` also keeps redirects on HTTPS.
fn curl(url: &str, user_agent: &str) -> Option<String> {
    if !url.starts_with("https://") {
        return None;
    }
    let output = quiet_command("curl")
        .args(["-fsSL", "--max-time", "4", "--proto", "=https"])
        .args(["--max-filesize", "1048576"])
        .args(["-H", "Accept: application/vnd.github+json"])
        .args(["-H", user_agent, url])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    const RELEASE: &str = r#"{"tag_name":"v0.3.0","draft":false,
        "html_url":"https://github.com/desik/slktr/releases/tag/v0.3.0"}"#;

    /// A cache path in its own folder, removed again when the test ends.
    struct TempCache(PathBuf);

    impl TempCache {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("slktr-update-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }

        fn path(&self) -> PathBuf {
            self.0.join("update_check.json")
        }
    }

    impl Drop for TempCache {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn wait_until_idle(checker: &UpdateChecker) -> UpdateSnapshot {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let snapshot = checker.snapshot();
            if !snapshot.checking {
                return snapshot;
            }
            assert!(Instant::now() < deadline, "update check never finished");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn versions_compare_by_semver_precedence() {
        for (newer, older) in [
            ("0.2.1", "0.2.0"),
            ("v0.10.0", "0.9.9"),
            ("1.0.0", "v0.99.99"),
            ("0.2.0", "0.2.0-rc.1"),
            ("0.2.1-alpha.1", "0.2.0"),
            ("0.2.0-beta.2", "0.2.0-beta.1"),
            ("0.2.0-beta.11", "0.2.0-beta.2"),
            ("0.2.0-beta", "0.2.0-alpha.9"),
            ("0.2.0-alpha.1", "0.2.0-alpha"),
            ("0.2.0-alpha", "0.2.0-1"),
        ] {
            assert!(is_newer_version(newer, older), "{newer} > {older}");
            assert!(!is_newer_version(older, newer), "{older} < {newer}");
        }
        assert!(!is_newer_version("v0.2.0", "0.2.0"));
        assert!(!is_newer_version("0.2.0+build.7", "0.2.0"));
    }

    #[test]
    fn malformed_versions_are_never_newer() {
        let long = format!("9.0.0-{}", "a".repeat(MAX_TAG_LEN));
        for tag in [
            "",
            "v",
            "latest",
            "9",
            "9.0",
            "9.0.0.0",
            "9.0.x",
            "9..0",
            "09.0.0",
            "9.0.0-",
            "9.0.0-a..b",
            "9.0.0-01",
            "9.0.0+",
            "vv9.0.0",
            " 9.0.0",
            "+9.0.0",
            "99999999999999999999999.0.0",
            &long,
        ] {
            assert_eq!(parse_semver(tag), None, "{tag:?}");
            assert!(!is_newer_version(tag, "0.2.0"), "{tag:?}");
        }
        assert!(!is_newer_version("9.0.0", "dev"));
    }

    #[test]
    fn cache_expires_after_24_hours_and_round_trips() {
        let temp = TempCache::new("cache");
        let cache = UpdateCache {
            last_checked_unix: 1_000_000,
            latest_version: Some("v0.3.0".into()),
            release_url: Some("https://github.com/desik/slktr/releases/tag/v0.3.0".into()),
        };
        assert!(cache.is_fresh(1_000_000));
        assert!(cache.is_fresh(1_000_000 + UPDATE_CACHE_TTL_SECS - 1));
        assert!(!cache.is_fresh(1_000_000 + UPDATE_CACHE_TTL_SECS));
        assert!(!cache.is_fresh(999_999), "the clock was set back");

        assert_eq!(UpdateCache::load_cache(&temp.path()), None);
        cache.save_cache(&temp.path());
        assert_eq!(UpdateCache::load_cache(&temp.path()), Some(cache));

        for bad in [
            "{",
            r#"{"last_checked_unix":1,"release_url":"https://x.y/&calc"}"#,
            r#"{"last_checked_unix":1,"latest_version":"soon"}"#,
        ] {
            std::fs::write(temp.path(), bad).unwrap();
            assert_eq!(UpdateCache::load_cache(&temp.path()), None, "{bad}");
        }
    }

    #[test]
    fn release_json_needs_a_version_and_a_safe_address() {
        assert_eq!(
            parse_github_release_json(RELEASE),
            Some((
                "v0.3.0".into(),
                "https://github.com/desik/slktr/releases/tag/v0.3.0".into()
            ))
        );
        for body in [
            "",
            "<html>",
            "[]",
            r#"{"message":"API rate limit exceeded"}"#,
            r#"{"tag_name":"v0.3.0"}"#,
            r#"{"html_url":"https://github.com/desik/slktr"}"#,
            r#"{"tag_name":null,"html_url":"https://github.com/desik/slktr"}"#,
            r#"{"tag_name":"nightly","html_url":"https://github.com/desik/slktr"}"#,
            r#"{"tag_name":"v0.3.0","html_url":"https://github.com/&calc"}"#,
        ] {
            assert_eq!(parse_github_release_json(body), None, "{body:?}");
        }
    }

    #[test]
    fn only_plain_https_addresses_are_safe_to_open() {
        assert!(is_safe_release_url(
            "https://github.com/desik/slktr/releases/tag/v0.3.0-rc.1"
        ));
        for url in [
            "",
            "https://",
            "https:///etc",
            "http://github.com/desik/slktr",
            "HTTPS://github.com/desik/slktr",
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            " https://github.com/",
            "https://github.com/a b",
            "https://github.com/a\nb",
            "https://github.com/a\0b",
            "https://github.com@evil.example/",
            "https://github.com/é",
        ] {
            assert!(!is_safe_release_url(url), "{url:?}");
        }
        for c in "&|<>^%\"'`$;(){}!*\\,".chars() {
            let url = format!("https://github.com/a{c}calc");
            assert!(!is_safe_release_url(&url), "{url:?}");
        }
    }

    #[test]
    fn checker_runs_one_check_at_a_time_and_survives_failures() {
        let temp = TempCache::new("checker");
        let (reply, replies) = mpsc::channel::<Option<String>>();
        let replies = Mutex::new(replies);
        let start = |enabled, fetch: Box<Fetch>| {
            UpdateChecker::with_fetcher("0.2.0", enabled, temp.path(), "test".into(), fetch)
        };

        // No cache: the start-up check runs, and a manual one does not add a second.
        let checker = start(
            true,
            Box::new(move |_| replies.lock().unwrap().recv().ok()?),
        );
        assert!(checker.snapshot().checking);
        assert!(!checker.check_now());
        let before = checker.revision();
        reply.send(Some(RELEASE.into())).unwrap();
        let found = wait_until_idle(&checker);
        assert!(found.update_available);
        assert_eq!(found.latest_version.as_deref(), Some("v0.3.0"));
        assert_ne!(checker.revision(), before);

        // Within 24 hours only a manual check runs. When it fails, the known result stays.
        assert!(!checker.check_if_due());
        assert!(checker.check_now());
        reply.send(None).unwrap();
        assert_eq!(wait_until_idle(&checker), found);

        // The next launch shows the cached result without asking again.
        let cached = start(true, Box::new(|_| panic!("the cache is fresh")));
        assert_eq!(cached.snapshot(), found);

        // An expired cache is only refreshed when the setting is on.
        UpdateCache::default().save_cache(&temp.path());
        assert!(!start(false, Box::new(|_| None)).snapshot().checking);
        assert!(start(true, Box::new(|_| None)).revision() > 0);
    }
}

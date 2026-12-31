//! Looks for the libraries of other programs in the places where those programs keep them.
//!
//! This only asks whether a file is there, how large it is and when it changed. It opens no
//! library, changes nothing, never searches a whole drive and never contacts another computer.
//! Links are followed one step at a time, because one can lead to the network.
//!
//! A drive that is asleep or broken can hold up a question for minutes. Each drive therefore has
//! its own thread, and [`detect`] and [`check_sources`] go on without the ones that do not answer
//! in time. Both wait, so call them from a worker, or use [`start`].

use super::location::network_host;
use super::model::{Blocked, ExchangeFormat};
use super::state::{RecordedSource, SourceStatus};
use crate::track_meta::{FileFingerprint, path_cache_key};
use std::collections::HashSet;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// Long enough for a sleeping hard disk to start.
pub const TIME_LIMIT: Duration = Duration::from_secs(8);
const MAX_LINKS: usize = 16;
/// Entries read in `Native Instruments`, the only folder whose names are not known.
const MAX_ENTRIES: usize = 500;
const MAX_DRIVES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Windows,
    Mac,
    Linux,
}

/// The folders and drives of a computer. Tests make one up.
#[derive(Clone, Debug)]
pub struct Places {
    pub system: System,
    pub home: PathBuf,
    pub documents: PathBuf,
    pub music: PathBuf,
    /// `AppData\Local`, `Library/Application Support` or `.local/share`.
    pub data: PathBuf,
    /// The roots of the local drives, also of USB drives.
    pub drives: Vec<PathBuf>,
    /// Drive letters and folders that stand for another computer. Nothing in them is touched.
    pub network: Vec<PathBuf>,
    /// False when the system did not say which drives there are. Then only the drive of the home
    /// folder is used on Windows, and nothing at all elsewhere.
    pub drives_known: bool,
}

/// A library that is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub format: ExchangeFormat,
    /// What [`super::read_source`] takes.
    pub path: PathBuf,
    pub modified_unix_ms: Option<u64>,
    /// At the root of a drive, not in the user's own folders.
    pub on_drive: bool,
    /// It is shown with this reason, but cannot be imported.
    pub blocked: Option<Blocked>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Detection {
    /// In the order of the formats, newest first.
    pub found: Vec<Found>,
    /// Folders and drives that did not answer in time.
    pub unanswered: Vec<PathBuf>,
    /// Drives were not looked at, because the system did not say which there are.
    pub drives_unknown: bool,
}

/// Looks on this computer from a thread of its own.
pub fn start() -> Receiver<Detection> {
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let found = detect(&Places::of_this_computer(), TIME_LIMIT, &|| false);
        let _ = send.send(found);
    });
    receive
}

/// Looks for libraries. Returns after `limit` at the latest, or soon after `cancelled`.
pub fn detect(places: &Places, limit: Duration, cancelled: &dyn Fn() -> bool) -> Detection {
    let shared = Arc::new(places.clone());
    let at_home = Arc::clone(&shared);
    let mut jobs = vec![Job::new(&places.home, move || home_libraries(&at_home))];
    if places.drives_known {
        for drive in places.drives.iter().take(MAX_DRIVES) {
            let (places, root) = (Arc::clone(&shared), drive.clone());
            jobs.push(Job::new(drive, move || drive_libraries(&places, &root)));
        }
    }
    let (answers, unanswered) = run(jobs, limit, cancelled);
    let mut found: Vec<Found> = answers.into_iter().flatten().collect();
    found.sort_by_key(|found| {
        let order = ExchangeFormat::SOURCES
            .iter()
            .position(|format| *format == found.format);
        (
            order,
            std::cmp::Reverse(found.modified_unix_ms),
            found.path.clone(),
        )
    });
    let mut seen = HashSet::new();
    found.retain(|found| seen.insert((found.format, path_cache_key(&found.path))));
    Detection {
        found,
        unanswered,
        drives_unknown: !places.drives_known,
    }
}

/// Tells for each source whether it changed since its import, in the same order.
///
/// A source on a network or on a drive that does not answer is [`SourceStatus::NotChecked`].
pub fn check_sources(
    places: &Places,
    sources: &[RecordedSource],
    limit: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Vec<SourceStatus> {
    let shared = Arc::new(places.clone());
    let mut by_root: Vec<(PathBuf, Vec<(usize, RecordedSource)>)> = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let root = places.root_of(&source.path);
        match by_root.iter_mut().find(|(known, _)| *known == root) {
            Some((_, sources)) => sources.push((index, source.clone())),
            None => by_root.push((root, vec![(index, source.clone())])),
        }
    }
    let jobs = by_root
        .into_iter()
        .map(|(root, sources)| {
            let places = Arc::clone(&shared);
            Job::new(&root, move || {
                sources
                    .into_iter()
                    .map(|(index, source)| (index, places.status(&source)))
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    let mut statuses = vec![SourceStatus::NotChecked; sources.len()];
    for (index, status) in run(jobs, limit, cancelled).0.into_iter().flatten() {
        statuses[index] = status;
    }
    statuses
}

// ── Where to look ─────────────────────────────────────────────────────────────────────────

fn home_libraries(places: &Places) -> Vec<Found> {
    use ExchangeFormat::*;
    let Places {
        home,
        documents,
        music,
        data,
        ..
    } = places;
    let mut candidates = vec![
        // The DJ chooses the place of this export. These are the usual ones.
        (Rekordbox, documents.join("rekordbox.xml")),
        (Rekordbox, documents.join("rekordbox/rekordbox.xml")),
        (Rekordbox, music.join("rekordbox.xml")),
        (Rekordbox, home.join("Desktop/rekordbox.xml")),
        (Serato, music.join("_Serato_")),
        (SeratoSqlite, data.join("Serato/Library/master.sqlite")),
        (EngineDj, music.join("Engine Library/Database2/m.db")),
        (VirtualDj, documents.join("VirtualDJ/database.xml")),
        (VirtualDj, data.join("VirtualDJ/database.xml")),
        // iTunes keeps the first two up to date. The others are exports.
        (AppleMusic, music.join("iTunes/iTunes Library.xml")),
        (AppleMusic, music.join("iTunes/iTunes Music Library.xml")),
        (AppleMusic, music.join("iTunes/Library.xml")),
        (AppleMusic, music.join("Music/Library.xml")),
        (AppleMusic, music.join("Library.xml")),
        (AppleMusic, documents.join("Library.xml")),
    ];
    if places.system == System::Mac {
        let pioneer = home.join("Library/Pioneer/rekordbox/rekordbox.xml");
        candidates.push((Rekordbox, pioneer));
    }
    let native = documents.join("Native Instruments");
    if let Look::At(real) = places.look(&native)
        && let Ok(entries) = fs::read_dir(real)
    {
        for entry in entries.take(MAX_ENTRIES).flatten() {
            // `Traktor 3.11.1`, one folder for each version.
            if entry.file_name().to_string_lossy().starts_with("Traktor") {
                let folder = native.join(entry.file_name());
                candidates.push((Traktor, folder.join("collection.nml")));
            }
        }
    }
    libraries(places, candidates, false)
}

/// The programs that keep a library on each drive with music.
fn drive_libraries(places: &Places, root: &Path) -> Vec<Found> {
    use ExchangeFormat::*;
    let candidates = vec![
        (Serato, root.join("_Serato_")),
        (EngineDj, root.join("Engine Library/Database2/m.db")),
        (VirtualDj, root.join("VirtualDJ/database.xml")),
    ];
    libraries(places, candidates, true)
}

fn libraries(
    places: &Places,
    candidates: Vec<(ExchangeFormat, PathBuf)>,
    on_drive: bool,
) -> Vec<Found> {
    let file = |path: &Path| {
        let Look::At(real) = places.look(path) else {
            return None;
        };
        let found = fs::symlink_metadata(real).ok()?;
        (found.is_file() && found.len() > 0).then(|| FileFingerprint::from_metadata(&found))
    };
    candidates
        .into_iter()
        .filter_map(|(format, path)| {
            // `/` in the names above is `\` on Windows.
            let path: PathBuf = path.components().collect();
            let main = if format == ExchangeFormat::Serato {
                file(&path.join("database V2"))?
            } else {
                file(&path)?
            };
            Some(Found {
                format,
                path,
                modified_unix_ms: main.modified_unix_ms,
                on_drive,
                blocked: None,
            })
        })
        .collect()
}

// ── Staying on this computer ──────────────────────────────────────────────────────────────

#[derive(Debug, PartialEq, Eq)]
enum Look {
    /// It is there, at this path without links.
    At(PathBuf),
    Missing,
    /// On another computer, or not certain to be on this one. Not touched.
    Network,
}

/// `\\?\C:\` is `C:\`.
fn plain(path: &Path) -> PathBuf {
    match path.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path.to_owned(),
    }
}

fn is_inside(key: &str, folder: &Path) -> bool {
    let folder = path_cache_key(folder);
    key.strip_prefix(folder.as_str())
        .is_some_and(|rest| rest.is_empty() || folder.ends_with('/') || rest.starts_with('/'))
}

impl Places {
    pub(super) fn is_network(&self, path: &Path) -> bool {
        // On Unix, `//` at the start is only an odd way to write `/`.
        if self.system == System::Windows && network_host(path).is_some() {
            return true;
        }
        let key = path_cache_key(path);
        if self.network.iter().any(|folder| is_inside(&key, folder)) {
            return true;
        }
        if !self.drives_known && self.system != System::Windows {
            // Any folder can be one of another computer, and no path shows it.
            return true;
        }
        // A drive letter that nobody explained can be a network drive.
        let letter = |path: &Path| match path.components().next() {
            Some(Component::Prefix(prefix)) => Some(prefix.as_os_str().to_ascii_lowercase()),
            _ => None,
        };
        !self.drives_known && letter(path) != letter(&self.home)
    }

    /// Follows a path to its end without leaving this computer.
    fn look(&self, path: &Path) -> Look {
        fn parts(path: &Path) -> impl DoubleEndedIterator<Item = PathBuf> + '_ {
            path.components()
                .map(|part| PathBuf::from(part.as_os_str()))
        }
        let path = plain(path);
        if self.is_network(&path) {
            return Look::Network;
        }
        let mut left: Vec<PathBuf> = parts(&path).rev().collect();
        let mut done = PathBuf::new();
        let mut links = 0;
        while let Some(part) = left.pop() {
            match part.components().next() {
                Some(Component::Normal(_)) => {}
                Some(Component::ParentDir) => {
                    done.pop();
                    continue;
                }
                // A root or a drive, which replaces what is there.
                _ => {
                    done.push(part);
                    continue;
                }
            }
            let next = done.join(part);
            if self.is_network(&next) {
                return Look::Network;
            }
            // This does not follow a link.
            let Ok(found) = fs::symlink_metadata(&next) else {
                return Look::Missing;
            };
            if !found.is_symlink() {
                done = next;
                continue;
            }
            links += 1;
            let Some(target) = fs::read_link(&next).ok().filter(|_| links <= MAX_LINKS) else {
                return Look::Missing;
            };
            let target = plain(&target);
            if target.is_absolute() && self.is_network(&target)
                || self.system == System::Windows && network_host(&target).is_some()
            {
                return Look::Network;
            }
            left.extend(parts(&target).rev());
        }
        Look::At(done)
    }

    fn status(&self, source: &RecordedSource) -> SourceStatus {
        match self.look(&source.path) {
            Look::Network => SourceStatus::NotChecked,
            Look::Missing => SourceStatus::NotFound,
            Look::At(_) => source.status(&|part| self.look(part) != Look::Network),
        }
    }

    /// What a path shares its waiting time with: its drive, or everything else.
    fn root_of(&self, path: &Path) -> PathBuf {
        let key = path_cache_key(path);
        self.drives
            .iter()
            .filter(|drive| is_inside(&key, drive))
            .max_by_key(|drive| drive.as_os_str().len())
            .unwrap_or(&self.home)
            .clone()
    }
}

// ── Time limits ───────────────────────────────────────────────────────────────────────────

pub(super) struct Job<T> {
    root: PathBuf,
    work: Box<dyn FnOnce() -> T + Send>,
}

impl<T> Job<T> {
    pub(super) fn new(root: &Path, work: impl FnOnce() -> T + Send + 'static) -> Self {
        Self {
            root: root.to_owned(),
            work: Box::new(work),
        }
    }
}

/// Roots that a thread is looking at. Nothing can stop one that waits for a drive, so there is
/// never a second one for the same root. The next job for it waits its turn.
static WAITING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn waiting() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
    WAITING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs each job on its own thread. Returns the answers in time and the roots without one.
pub(super) fn run<T: Send + 'static>(
    jobs: Vec<Job<T>>,
    limit: Duration,
    cancelled: &dyn Fn() -> bool,
) -> (Vec<T>, Vec<PathBuf>) {
    struct Done(PathBuf);
    impl Drop for Done {
        fn drop(&mut self) {
            waiting().retain(|root| *root != self.0);
        }
    }
    let until = Instant::now() + limit;
    let (send, receive) = mpsc::channel();
    let mut open: Vec<PathBuf> = Vec::new();
    for job in &jobs {
        open.push(job.root.clone());
    }
    let mut left_to_start = jobs;
    let mut answers = Vec::new();
    while !open.is_empty() && !cancelled() {
        for job in std::mem::take(&mut left_to_start) {
            {
                let mut waiting = waiting();
                if waiting.contains(&job.root) {
                    left_to_start.push(job);
                    continue;
                }
                waiting.push(job.root.clone());
            }
            let send = send.clone();
            thread::spawn(move || {
                let done = Done(job.root.clone());
                let answer = (job.work)();
                drop(done);
                let _ = send.send((job.root, answer));
            });
        }
        let left = until.saturating_duration_since(Instant::now());
        match receive.recv_timeout(left.min(Duration::from_millis(50))) {
            Ok((root, answer)) => {
                if let Some(at) = open.iter().position(|known| *known == root) {
                    open.remove(at);
                }
                answers.push(answer);
            }
            Err(mpsc::RecvTimeoutError::Timeout) if !left.is_zero() => {}
            Err(_) => break,
        }
    }
    (answers, open)
}

// ── This computer ─────────────────────────────────────────────────────────────────────────

/// Asks Windows for its folders and the kind of each drive. None of this touches a drive:
/// `DoNotVerify` keeps it from looking whether a folder is there. A restricted PowerShell can refuse
/// to list the drives. It then has to stop before `end`, or network drives would pass for local.
const ASK_WINDOWS: &str = "[Console]::OutputEncoding = [Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'
foreach ($name in 'MyDocuments', 'MyMusic', 'LocalApplicationData') {
    'folder|' + $name + '|' + [Environment]::GetFolderPath($name, 'DoNotVerify')
}
foreach ($drive in [IO.DriveInfo]::GetDrives()) {
    'drive|' + [int]$drive.DriveType + '|' + $drive.Name
}
'end||'";

impl Places {
    /// Asks the system, for some seconds at most. Contacts no drive.
    pub fn of_this_computer() -> Self {
        let home = std::env::home_dir().unwrap_or_default();
        let wait = Duration::from_secs(10);
        if cfg!(windows) {
            let program = std::env::var_os("SystemRoot").map(|root| {
                Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
            });
            let arguments = ["-NoProfile", "-NonInteractive", "-Command", ASK_WINDOWS];
            let answer = program.and_then(|program| output(&program, &arguments, wait));
            Self::windows(home, answer.as_deref().unwrap_or_default())
        } else if cfg!(target_os = "macos") {
            // This lists what is mounted, from memory.
            let answer = output(Path::new("/sbin/mount"), &[], wait);
            Self::mac(home, answer.as_deref())
        } else {
            Self::linux(
                home,
                fs::read_to_string("/proc/self/mounts").ok().as_deref(),
            )
        }
    }

    fn new(system: System, home: PathBuf, data: &str) -> Self {
        Self {
            system,
            documents: home.join("Documents"),
            music: home.join("Music"),
            data: home.join(data),
            home,
            drives: Vec::new(),
            network: Vec::new(),
            drives_known: false,
        }
    }

    pub(super) fn windows(home: PathBuf, answer: &str) -> Self {
        let mut places = Self::new(System::Windows, home, r"AppData\Local");
        for line in answer.lines() {
            let mut parts = line.trim_end().splitn(3, '|');
            let (Some(what), Some(name), Some(path)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let folder = PathBuf::from(path);
            match (what, name) {
                ("end", _) => places.drives_known = true,
                _ if path.is_empty() => {}
                ("folder", "MyDocuments") => places.documents = folder,
                ("folder", "MyMusic") => places.music = folder,
                ("folder", "LocalApplicationData") => places.data = folder,
                // Removable, fixed and in memory.
                ("drive", "2" | "3" | "6") => places.drives.push(folder),
                // A disc holds no library that a program works with.
                ("drive", "5") => {}
                // A network drive, or one that Windows cannot tell.
                ("drive", _) => places.network.push(folder),
                _ => {}
            }
        }
        places
    }

    /// Lines such as `/dev/disk4s1 on /Volumes/USB STICK (exfat, local, nodev)`.
    pub(super) fn mac(home: PathBuf, answer: Option<&str>) -> Self {
        let mut places = Self::new(System::Mac, home, "Library/Application Support");
        places.drives_known = answer.is_some();
        for line in answer.unwrap_or_default().lines() {
            let Some((rest, kind)) = line.rsplit_once(" (") else {
                continue;
            };
            let Some((_, folder)) = rest.split_once(" on ") else {
                continue;
            };
            let words: Vec<&str> = kind.trim_end_matches(')').split(", ").collect();
            // macOS itself says which ones are local.
            places.mounted(
                PathBuf::from(folder),
                words.contains(&"local"),
                &["/Volumes"],
            );
        }
        places
    }

    /// Lines such as `/dev/sdb1 /media/dj/USB\040STICK exfat rw,nosuid 0 0`.
    pub(super) fn linux(home: PathBuf, mounts: Option<&str>) -> Self {
        const LOCAL: [&str; 25] = [
            "ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs", "zfs", "bcachefs", "vfat", "msdos",
            "exfat", "ntfs", "ntfs3", "fuseblk", "hfs", "hfsplus", "apfs", "overlay", "tmpfs",
            "squashfs", "jfs", "reiserfs", "nilfs2", "ecryptfs", "udf",
        ];
        let mut places = Self::new(System::Linux, home, ".local/share");
        places.drives_known = mounts.is_some();
        for line in mounts.unwrap_or_default().lines() {
            let mut fields = line.split(' ');
            let (Some(_), Some(folder), Some(kind)) = (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let folder = folder
                .replace(r"\040", " ")
                .replace(r"\011", "\t")
                .replace(r"\012", "\n")
                .replace(r"\134", r"\");
            let roots = ["/media", "/run/media", "/mnt"];
            places.mounted(PathBuf::from(folder), LOCAL.contains(&kind), &roots);
        }
        places
    }

    fn mounted(&mut self, folder: PathBuf, local: bool, roots: &[&str]) {
        // A later drive on the same folder hides the one before.
        self.network.retain(|known| *known != folder);
        self.drives.retain(|known| *known != folder);
        if !local {
            // Also a kind of drive that is not known. If that is the root, nothing is looked at.
            self.network.push(folder);
        } else if roots
            .iter()
            .any(|root| folder.starts_with(root) && folder != Path::new(root))
        {
            self.drives.push(folder);
        }
    }
}

/// What a program of the system writes, or `None` when it fails or takes too long.
fn output(program: &Path, arguments: &[&str], limit: Duration) -> Option<String> {
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read: io::Result<usize> = stdout.take(1_000_000).read_to_end(&mut bytes);
        let _ = send.send(read.map(|_| bytes));
    });
    let bytes = receive.recv_timeout(limit).ok().and_then(Result::ok);
    if bytes.is_none() {
        let _ = child.kill();
    }
    let status = child.wait().ok()?;
    let text = String::from_utf8(bytes?).ok()?;
    status.success().then_some(text)
}

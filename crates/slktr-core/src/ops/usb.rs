//! `usb export`: crates with their music on a USB drive.
//!
//! The library is only read. A plan is never written to the drive; only [`UsbExportArgs::apply`]
//! writes. What SLKTR did not make on the drive stays as it is, unless [`UsbExportArgs::replace_lists`]
//! or [`UsbExportArgs::replace_tracks`] say otherwise. The engine is in [`crate::usb_export`].

use super::transfer::{self, Session};
use super::{OpError, OpResult};
use crate::exchange::{LibraryExchange, export_library};
use crate::i18n::TextKey;
use crate::tooltips::Locale;
use crate::usb_export::{
    Action, FileSystem, LeftOut, Missing, UsbDrive, UsbList, UsbOptions, UsbPlan, UsbProgress,
    UsbReport, UsbStep, UsbStop,
};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// The kinds of list beside M3U8, as named in the command line and MCP.
pub const USB_LISTS: [(&str, UsbList); 3] = [
    ("rekordbox", UsbList::Rekordbox),
    ("serato", UsbList::Serato),
    ("engine_dj", UsbList::EngineDj),
];

/// The drive as the report shows it.
#[derive(Clone, Debug, Serialize)]
pub struct DriveInfo {
    pub root: String,
    /// The name that its owner gave it. Can be empty.
    pub label: String,
    /// The system's own name for the format, to show.
    pub format: String,
    pub free: u64,
    pub size: u64,
    pub removable: bool,
    /// `fat32`, `exfat` or `other`.
    pub file_system: &'static str,
}

impl From<&UsbDrive> for DriveInfo {
    fn from(drive: &UsbDrive) -> Self {
        Self {
            root: drive.root.display().to_string(),
            label: drive.label.clone(),
            format: drive.format.clone(),
            free: drive.free,
            size: drive.size,
            removable: drive.removable,
            file_system: match drive.file_system() {
                FileSystem::Fat32 => "fat32",
                FileSystem::ExFat => "exfat",
                FileSystem::Other => "other",
            },
        }
    }
}

#[derive(Debug, Serialize)]
pub struct DrivesReport {
    pub drives: Vec<DriveInfo>,
}

/// What the plan would do with the tracks.
#[derive(Clone, Debug, Default, Serialize)]
pub struct UsbCounts {
    /// Tracks that are new on the drive.
    pub new: usize,
    /// Copies whose original changed since SLKTR copied them.
    pub update: usize,
    pub unchanged: usize,
    /// Copies on the drive that another program changed. They stay unless `replace_tracks`.
    pub changed_on_drive: usize,
    /// Tracks whose file is not on the computer.
    pub skipped_missing: usize,
    /// Tracks too large for the file system of the drive.
    pub skipped_too_large: usize,
    /// Tracks whose file name on the drive differs from the file on the computer.
    pub renamed: usize,
}

/// A kind of list that is not written, and why.
#[derive(Clone, Debug, Serialize)]
pub struct LeftOutList {
    /// `rekordbox`, `serato` or `engine_dj`.
    pub list: &'static str,
    /// `other_library`, `in_use` or `unreadable`.
    pub reason: &'static str,
}

/// A track that could not be copied.
#[derive(Clone, Debug, Serialize)]
pub struct FailedTrack {
    pub title: String,
    pub reason: String,
}

/// Why a run did not finish.
#[derive(Clone, Debug, Serialize)]
pub struct StopReport {
    /// `cancelled`, `removed`, `other_drive`, `full`, `not_writable` or `failed`.
    pub kind: &'static str,
    pub message: String,
}

impl StopReport {
    fn new(stop: &UsbStop) -> Self {
        let kind = match stop {
            UsbStop::Cancelled => "cancelled",
            UsbStop::Removed => "removed",
            UsbStop::OtherDrive => "other_drive",
            UsbStop::Full => "full",
            UsbStop::NotWritable => "not_writable",
            UsbStop::Failed(_) => "failed",
        };
        Self {
            kind,
            message: stop.text(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct UsbExportReport {
    /// False for a dry run: nothing was written to the drive.
    pub applied: bool,
    /// True for a dry run.
    pub dry_run: bool,
    pub drive: DriveInfo,
    pub counts: UsbCounts,
    /// Lists that exist with contents SLKTR did not write. They stay unless `replace_lists`.
    pub changed_lists: Vec<String>,
    pub left_out: Vec<LeftOutList>,
    /// The drive has a Rekordbox USB library. It is not touched.
    pub has_pioneer: bool,
    /// Tracks from earlier exports that are not in this one. They stay.
    pub earlier: usize,
    /// Bytes that the drive needs for this export.
    pub needed: u64,
    /// Whether the drive has enough free space.
    pub fits: bool,
    pub warnings: Vec<String>,
    /// Tracks copied, from the run. Zero for a dry run.
    pub copied: usize,
    /// Tracks already right on the drive, from the run. Zero for a dry run.
    pub unchanged: usize,
    /// Tracks that another program changed on the drive. They stay. Zero for a dry run.
    pub kept: usize,
    /// Tracks that could not be copied, with the reason. Empty for a dry run.
    pub failed: Vec<FailedTrack>,
    /// Tracks that a stopped run did not reach. Zero for a dry run.
    pub remaining: usize,
    /// Lists written or already right. Zero for a dry run.
    pub lists: usize,
    /// Lists that were replaced on the drive, by their place. Each was copied first.
    pub replaced_lists: Vec<String>,
    /// Lists that stay as another program left them, or that could not be written.
    pub kept_lists: Vec<String>,
    /// Where the replaced lists are on the computer.
    pub copies: Option<String>,
    /// The run did not finish. The drive can be used, and another run goes on from here.
    pub stopped: Option<StopReport>,
}

#[derive(Clone, Debug, Default)]
pub struct UsbExportArgs {
    /// Root of the drive, such as `E:\`, or a folder on it.
    pub drive: PathBuf,
    /// Names of crates and imported libraries. Empty for everything.
    pub crates: Vec<String>,
    /// Lists beside M3U8, which are always written.
    pub lists: Vec<UsbList>,
    /// Really write to the drive. Without this nothing is written.
    pub apply: bool,
    /// Replace the lists in [`UsbExportReport::changed_lists`]. They are copied to the computer first.
    pub replace_lists: bool,
    /// Replace copies on the drive that another program changed.
    pub replace_tracks: bool,
}

/// What the USB export operation asks of the export engine.
///
/// [`export`] uses [`RealEngine`]. Tests pass another one to [`export_with`] to put a made-up
/// drive and its identity in place of the system's.
pub trait UsbEngine {
    fn drives(&self) -> Result<Vec<UsbDrive>, String>;
    fn plan(
        &self,
        exchange: LibraryExchange,
        chosen: &[String],
        drive: &UsbDrive,
        options: &UsbOptions,
        progress: &mut dyn FnMut(UsbProgress),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<UsbPlan, UsbStop>;
    fn run(
        &self,
        plan: &UsbPlan,
        backups: &Path,
        progress: &mut dyn FnMut(UsbProgress),
        cancelled: &dyn Fn() -> bool,
    ) -> UsbReport;
}

/// The engine on the real drives, with the IDs that the system gives them.
pub struct RealEngine;

impl UsbEngine for RealEngine {
    fn drives(&self) -> Result<Vec<UsbDrive>, String> {
        crate::usb_export::drives()
    }

    fn plan(
        &self,
        exchange: LibraryExchange,
        chosen: &[String],
        drive: &UsbDrive,
        options: &UsbOptions,
        progress: &mut dyn FnMut(UsbProgress),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<UsbPlan, UsbStop> {
        crate::usb_export::plan(exchange, chosen, drive, options, progress, cancelled)
    }

    fn run(
        &self,
        plan: &UsbPlan,
        backups: &Path,
        progress: &mut dyn FnMut(UsbProgress),
        cancelled: &dyn Fn() -> bool,
    ) -> UsbReport {
        crate::usb_export::run(plan, backups, progress, cancelled)
    }
}

/// The USB drives that music can go to, without the drive that holds the system.
pub fn drives() -> OpResult<DrivesReport> {
    let found = crate::usb_export::drives().map_err(OpError::Failed)?;
    Ok(DrivesReport {
        drives: found.iter().map(DriveInfo::from).collect(),
    })
}

/// Works out a USB export, and only writes to the drive with [`UsbExportArgs::apply`].
pub fn export(db: &Path, args: &UsbExportArgs, session: Session) -> OpResult<UsbExportReport> {
    export_with(db, args, session, &RealEngine)
}

/// [`export`] with the drive list and the engine given by the caller.
pub fn export_with(
    db: &Path,
    args: &UsbExportArgs,
    session: Session,
    engine: &dyn UsbEngine,
) -> OpResult<UsbExportReport> {
    let Session {
        cancelled, note, ..
    } = session;
    let (library, config) = transfer::open(db)?;
    let selection = transfer::selection(&library, &args.crates)?;
    let exchange = export_library(&library, "SLKTR", &selection, cancelled)?;
    drop(library);

    let listed = engine.drives().map_err(OpError::Failed)?;
    let drive = find_drive(&listed, &args.drive)?;
    let options = UsbOptions {
        lists: args.lists.clone(),
        replace_lists: args.replace_lists,
        replace_tracks: args.replace_tracks,
    };
    let mut notes = Notes::new(note);
    let plan = engine
        .plan(
            exchange,
            &args.crates,
            &drive,
            &options,
            &mut |progress| notes.progress(&progress),
            cancelled,
        )
        .map_err(|stop| OpError::Failed(stop.text()))?;
    let mut report = UsbExportReport::planned(&plan);
    if args.apply {
        let backups = config.join("backups");
        let done = engine.run(
            &plan,
            &backups,
            &mut |progress| notes.progress(&progress),
            cancelled,
        );
        report.finish(&done);
    }
    if args.lists.contains(&UsbList::EngineDj) {
        report.warnings.insert(
            0,
            TextKey::TransferUsbEngineTrial.text(Locale::En).to_owned(),
        );
    }
    Ok(report)
}

impl UsbExportReport {
    fn planned(plan: &UsbPlan) -> Self {
        let count = |wanted: &dyn Fn(&Action) -> bool| {
            plan.tracks
                .iter()
                .filter(|track| wanted(&track.action))
                .count()
        };
        Self {
            applied: false,
            dry_run: true,
            drive: DriveInfo::from(&plan.drive),
            counts: UsbCounts {
                new: count(&|action| *action == Action::Copy),
                update: count(&|action| *action == Action::Update),
                unchanged: count(&|action| *action == Action::Unchanged),
                changed_on_drive: count(&|action| *action == Action::Changed),
                skipped_missing: count(&|action| matches!(action, Action::Skip(Missing::NotFound))),
                skipped_too_large: count(&|action| {
                    matches!(action, Action::Skip(Missing::TooLarge))
                }),
                renamed: plan.tracks.iter().filter(|track| track.renamed).count(),
            },
            changed_lists: plan.changed_lists.clone(),
            left_out: plan
                .left_out
                .iter()
                .map(|(list, reason)| LeftOutList {
                    list: list_name(*list),
                    reason: left_out_reason(*reason),
                })
                .collect(),
            has_pioneer: plan.has_pioneer,
            earlier: plan.earlier,
            needed: plan.needed,
            fits: plan.fits(),
            warnings: transfer::texts(&plan.warnings),
            copied: 0,
            unchanged: 0,
            kept: 0,
            failed: Vec::new(),
            remaining: 0,
            lists: 0,
            replaced_lists: Vec::new(),
            kept_lists: Vec::new(),
            copies: None,
            stopped: None,
        }
    }

    fn finish(&mut self, done: &UsbReport) {
        self.applied = true;
        self.dry_run = false;
        self.copied = done.copied;
        self.unchanged = done.unchanged;
        self.kept = done.kept;
        self.failed = done
            .failed
            .iter()
            .map(|(title, reason)| FailedTrack {
                title: title.clone(),
                reason: reason.clone(),
            })
            .collect();
        self.remaining = done.remaining;
        self.lists = done.lists;
        self.replaced_lists.clone_from(&done.replaced_lists);
        self.kept_lists.clone_from(&done.kept_lists);
        self.copies = done.copies.as_ref().map(|path| path.display().to_string());
        self.warnings = transfer::texts(&done.warnings);
        self.stopped = done.stopped.as_ref().map(StopReport::new);
    }
}

fn list_name(list: UsbList) -> &'static str {
    match list {
        UsbList::Rekordbox => "rekordbox",
        UsbList::Serato => "serato",
        UsbList::EngineDj => "engine_dj",
    }
}

fn left_out_reason(reason: LeftOut) -> &'static str {
    match reason {
        LeftOut::OtherLibrary => "other_library",
        LeftOut::InUse => "in_use",
        LeftOut::Unreadable => "unreadable",
    }
}

/// Lower case with `/`, without a trailing `/`. `E:\` and `e:` are the same drive.
fn root_text(path: &Path) -> String {
    let text = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    let trimmed = text.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Whether `wanted` is the drive at `root` or a folder on it.
fn holds(root: &str, wanted: &str) -> bool {
    root == "/"
        || wanted == root
        || wanted
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// The listed drive that `wanted` names. The longest match wins, for drives mounted in folders.
fn find_drive(listed: &[UsbDrive], wanted: &Path) -> OpResult<UsbDrive> {
    let wanted_text = root_text(wanted);
    let found = listed
        .iter()
        .filter(|drive| holds(&root_text(&drive.root), &wanted_text))
        .max_by_key(|drive| root_text(&drive.root).len())
        .cloned();
    found.ok_or_else(|| {
        let names: Vec<String> = listed
            .iter()
            .map(|drive| {
                let name = if drive.label.is_empty() {
                    "no label"
                } else {
                    &drive.label
                };
                format!("{} ({name})", drive.root.display())
            })
            .collect();
        let found = if names.is_empty() {
            "no USB drives were found".to_owned()
        } else {
            format!("USB drives found: {}", names.join(", "))
        };
        OpError::Failed(format!("no USB drive at \"{}\"; {found}", wanted.display()))
    })
}

/// Progress on the stderr of the command line, at most every few percent of the music.
struct Notes<'a> {
    note: &'a mut dyn FnMut(&str),
    last: Option<(UsbStep, usize, String)>,
}

impl<'a> Notes<'a> {
    fn new(note: &'a mut dyn FnMut(&str)) -> Self {
        Self { note, last: None }
    }

    fn progress(&mut self, progress: &UsbProgress) {
        let percent = progress
            .bytes
            .saturating_mul(100)
            .checked_div(progress.all_bytes)
            .unwrap_or(0);
        let (step, count, line) = match progress.step {
            UsbStep::Checking => {
                let at = progress.done.saturating_add(1).min(progress.total);
                (
                    progress.step,
                    progress.done,
                    format!("checking {at} of {}: {}", progress.total, progress.name),
                )
            }
            UsbStep::Music => (
                progress.step,
                usize::try_from(percent / 5).unwrap_or(0),
                format!("copying {percent}%: {}", progress.name),
            ),
            UsbStep::Lists => {
                let at = progress.done.saturating_add(1).min(progress.total);
                (
                    progress.step,
                    progress.done,
                    format!(
                        "writing lists, {at} of {}: {}",
                        progress.total, progress.name
                    ),
                )
            }
        };
        let key = (step, count, progress.name.clone());
        if self.last.as_ref() != Some(&key) {
            self.last = Some(key);
            (self.note)(&line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::LibraryDb;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A temporary library with two tracks in the crate `Set`, and a made-up drive folder.
    struct Fixture {
        root: PathBuf,
        library: PathBuf,
        db: PathBuf,
        drive_root: PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "slktr-usb-ops-{}-{}",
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
            crate::ops::scan::run(&db, std::slice::from_ref(&music), &mut |_| {}).unwrap();
            let mut handle = LibraryDb::open(&db).unwrap();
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

        fn drive(&self) -> UsbDrive {
            UsbDrive {
                root: self.drive_root.clone(),
                id: String::new(),
                label: "TEST".into(),
                format: "exFAT".into(),
                free: 100_000_000,
                size: 200_000_000,
                removable: true,
            }
        }

        fn args(&self) -> UsbExportArgs {
            UsbExportArgs {
                drive: self.drive_root.clone(),
                crates: vec!["Set".into()],
                ..UsbExportArgs::default()
            }
        }
    }

    /// The real engine with a made-up drive and identity, never the system's drives.
    struct TestEngine {
        drive: UsbDrive,
    }

    impl TestEngine {
        fn new(drive: &UsbDrive) -> Self {
            Self {
                drive: drive.clone(),
            }
        }

        fn identity(&self) -> impl Fn(&Path) -> Option<String> {
            let id = format!("made-up-{}", self.drive.label);
            move |_| Some(id.clone())
        }
    }

    impl UsbEngine for TestEngine {
        fn drives(&self) -> Result<Vec<UsbDrive>, String> {
            Ok(vec![self.drive.clone()])
        }

        fn plan(
            &self,
            exchange: LibraryExchange,
            chosen: &[String],
            drive: &UsbDrive,
            options: &UsbOptions,
            progress: &mut dyn FnMut(UsbProgress),
            cancelled: &dyn Fn() -> bool,
        ) -> Result<UsbPlan, UsbStop> {
            let identity = self.identity();
            crate::usb_export::plan_with(
                exchange, chosen, drive, options, progress, cancelled, &identity,
            )
        }

        fn run(
            &self,
            plan: &UsbPlan,
            backups: &Path,
            progress: &mut dyn FnMut(UsbProgress),
            cancelled: &dyn Fn() -> bool,
        ) -> UsbReport {
            let identity = self.identity();
            crate::usb_export::run_with(plan, backups, progress, cancelled, &identity)
        }
    }

    fn export(fixture: &Fixture, args: &UsbExportArgs) -> OpResult<UsbExportReport> {
        let engine = TestEngine::new(&fixture.drive());
        export_with(
            &fixture.db,
            args,
            Session {
                cancelled: &|| false,
                app_open: false,
                note: &mut |_| {},
            },
            &engine,
        )
    }

    fn files_in(folder: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let Ok(entries) = std::fs::read_dir(folder) else {
            return found;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                found.extend(files_in(&path));
            } else {
                found.push(path);
            }
        }
        found
    }

    fn drive_entries(root: &Path) -> Vec<PathBuf> {
        files_in(root)
    }

    #[test]
    fn usb_export_dry_run_writes_nothing_and_apply_copies_music_and_m3u8() {
        let fixture = Fixture::new();
        let mut args = fixture.args();

        // A folder that is not one of the listed drives is refused.
        let nowhere = UsbExportArgs {
            drive: fixture.root.join("not-a-drive"),
            ..fixture.args()
        };
        let error = export(&fixture, &nowhere).unwrap_err();
        assert!(error.message().contains("no USB drive at"), "{error:?}");
        assert!(drive_entries(&fixture.drive_root).is_empty());

        let dry = export(&fixture, &args).unwrap();
        assert!(!dry.applied);
        assert_eq!((dry.counts.new, dry.counts.unchanged), (2, 0));
        assert_eq!((dry.copied, dry.lists), (0, 0));
        assert!(dry.changed_lists.is_empty());
        assert!(drive_entries(&fixture.drive_root).is_empty());

        args.apply = true;
        let done = export(&fixture, &args).unwrap();
        assert!(done.applied);
        assert_eq!((done.counts.new, done.copied, done.kept), (2, 2, 0));
        assert!(done.failed.is_empty(), "{:?}", done.failed);
        assert!(done.stopped.is_none(), "{:?}", done.stopped);
        assert!(done.fits);
        assert_eq!(done.drive.root, fixture.drive_root.display().to_string());
        assert_eq!(done.drive.file_system, "exfat");

        let music: Vec<PathBuf> = files_in(&fixture.drive_root.join("SLKTR/Music"));
        assert_eq!(music.len(), 2, "{music:?}");
        let mut copied: Vec<Vec<u8>> = music
            .iter()
            .map(|path| std::fs::read(path).unwrap())
            .collect();
        copied.sort();
        assert_eq!(copied, vec![b"aaaa".to_vec(), b"bbbb".to_vec()]);

        let playlists: Vec<PathBuf> = files_in(&fixture.drive_root.join("SLKTR/Playlists"));
        assert_eq!(playlists.len(), 1, "{playlists:?}");
        assert_eq!(playlists[0].extension().unwrap().to_string_lossy(), "m3u8");
        let text = std::fs::read_to_string(&playlists[0]).unwrap();
        assert!(text.contains("../Music/"), "{text}");
        assert!(text.contains("a.mp3") && text.contains("b.mp3"), "{text}");

        // Everything is right already on the second run.
        let again = export(&fixture, &args).unwrap();
        assert!(again.applied);
        assert_eq!((again.counts.new, again.counts.unchanged), (0, 2));
        assert_eq!(again.copied, 0);
    }

    #[test]
    fn usb_export_keeps_changed_lists_and_only_replaces_them_with_flag_after_a_copy() {
        let fixture = Fixture::new();
        let mut args = fixture.args();
        args.apply = true;
        export(&fixture, &args).unwrap();
        let list = files_in(&fixture.drive_root.join("SLKTR/Playlists"))
            .pop()
            .expect("a playlist");
        let changed = "not written by SLKTR";
        std::fs::write(&list, changed).unwrap();
        let name = list.file_name().unwrap().to_string_lossy().into_owned();

        // A dry run reports the list but changes nothing.
        args.apply = false;
        let dry = export(&fixture, &args).unwrap();
        assert_eq!(dry.changed_lists.len(), 1, "{:?}", dry.changed_lists);
        assert!(
            dry.changed_lists[0].ends_with(&name),
            "{:?}",
            dry.changed_lists
        );

        // Apply without the flag keeps the list as the other program left it.
        args.apply = true;
        let kept = export(&fixture, &args).unwrap();
        assert!(kept.applied);
        assert_eq!(kept.changed_lists, dry.changed_lists);
        assert!(
            kept.kept_lists.iter().any(|path| path.ends_with(&name)),
            "{:?}",
            kept.kept_lists
        );
        assert!(kept.copies.is_none());
        assert_eq!(std::fs::read_to_string(&list).unwrap(), changed);

        // With the flag it is replaced, and a copy of what was there is on the computer.
        args.replace_lists = true;
        let replaced = export(&fixture, &args).unwrap();
        assert!(replaced.applied);
        assert_eq!(replaced.changed_lists, dry.changed_lists);
        assert!(
            !replaced.kept_lists.iter().any(|path| path.ends_with(&name)),
            "{:?}",
            replaced.kept_lists
        );
        assert_ne!(std::fs::read_to_string(&list).unwrap(), changed);
        let copies = PathBuf::from(replaced.copies.expect("copies folder"));
        assert!(
            copies.starts_with(fixture.library.join("backups")),
            "{}",
            copies.display()
        );
        let saved: Vec<PathBuf> = files_in(&copies)
            .into_iter()
            .filter(|path| {
                path.file_name()
                    .is_some_and(|file| file.to_string_lossy() == name)
            })
            .collect();
        assert_eq!(saved.len(), 1, "{:?}", files_in(&copies));
        assert_eq!(std::fs::read_to_string(&saved[0]).unwrap(), changed);
    }

    #[test]
    fn usb_export_keeps_changed_copies_and_only_replaces_them_with_flag() {
        let fixture = Fixture::new();
        let mut args = fixture.args();
        args.apply = true;
        export(&fixture, &args).unwrap();
        let copy = files_in(&fixture.drive_root.join("SLKTR/Music"))
            .into_iter()
            .find(|path| std::fs::read(path).unwrap() == b"aaaa")
            .expect("copy of a");
        let changed = b"changed by another program";
        std::fs::write(&copy, changed).unwrap();

        args.apply = false;
        let dry = export(&fixture, &args).unwrap();
        assert_eq!(
            (
                dry.counts.changed_on_drive,
                dry.counts.unchanged,
                dry.counts.new
            ),
            (1, 1, 0)
        );
        assert_eq!(dry.kept, 0, "run fields stay zero on a dry run");

        args.apply = true;
        let kept = export(&fixture, &args).unwrap();
        assert_eq!((kept.kept, kept.copied, kept.unchanged), (1, 0, 1));
        assert_eq!(std::fs::read(&copy).unwrap(), changed);

        args.replace_tracks = true;
        let replaced = export(&fixture, &args).unwrap();
        assert_eq!(
            (replaced.counts.update, replaced.counts.changed_on_drive),
            (1, 0)
        );
        assert_eq!(
            (replaced.copied, replaced.kept, replaced.unchanged),
            (1, 0, 1)
        );
        assert_eq!(std::fs::read(&copy).unwrap(), b"aaaa");
    }
    #[test]
    fn usb_export_reports_replaced_lists_and_a_stopped_run_truthfully() {
        let fixture = Fixture::new();
        let mut args = fixture.args();
        args.apply = true;
        let first = export(&fixture, &args).unwrap();
        assert!(first.replaced_lists.is_empty());
        let list = files_in(&fixture.drive_root.join("SLKTR/Playlists"))
            .pop()
            .expect("a playlist");
        std::fs::write(&list, "not written by SLKTR").unwrap();

        // The backup folder is a file, so the run stops before the list is replaced.
        let backups = fixture.library.join("backups");
        std::fs::write(&backups, b"not a folder").unwrap();
        args.replace_lists = true;
        let stopped = export(&fixture, &args).unwrap();
        assert!(stopped.applied);
        assert_eq!(
            stopped.stopped.as_ref().map(|stop| stop.kind),
            Some("failed")
        );
        assert!(
            stopped.replaced_lists.is_empty(),
            "{:?}",
            stopped.replaced_lists
        );
        assert!(stopped.copies.is_none());
        assert!(
            stopped.kept_lists.is_empty(),
            "nothing was kept: nothing was reached"
        );
        assert_eq!(
            std::fs::read_to_string(&list).unwrap(),
            "not written by SLKTR"
        );

        // With a folder for the backups the list is replaced and counted.
        std::fs::remove_file(&backups).unwrap();
        let replaced = export(&fixture, &args).unwrap();
        assert!(replaced.stopped.is_none(), "{:?}", replaced.stopped);
        assert_eq!(
            replaced.replaced_lists.len(),
            1,
            "{:?}",
            replaced.replaced_lists
        );
        assert!(replaced.replaced_lists[0].ends_with(".m3u8"));
        assert!(replaced.copies.is_some());
        assert_ne!(
            std::fs::read_to_string(&list).unwrap(),
            "not written by SLKTR"
        );
    }
}
